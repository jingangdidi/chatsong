/// Only a completed assistant text is eligible. Tool rows can themselves
/// contain assistant-shaped display text, so DataType is checked separately.
pub(super) fn final_text(row: &serde_json::Value) -> Option<String> {
    let msg = row.get("message")?;
    if row["data"] != "Normal" || msg["role"] != "assistant" || !msg["tool_calls"].is_null() {
        return None;
    }
    let mut text = msg["content"].as_str()?.trim();
    loop {
        let mut stripped = false;
        for tag in ["think", "thinking", "thought", "reasoning"] {
            if text.starts_with(&format!("<{tag}>")) {
                text = text.split_once(&format!("</{tag}>"))?.1.trim();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    (!text.is_empty()).then(|| text.to_owned())
}

/// Discord visually groups consecutive messages from one bot. Add a single
/// heading before splitting, so continuation chunks never look like new turns.
pub(super) fn desktop_answer(name: &str, id: &str, round: usize, body: &str) -> String {
    let title: String = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(36)
        .map(|ch| if ch == '`' { 'ˋ' } else { ch })
        .collect();
    let title = if title.is_empty() {
        "未命名对话"
    } else {
        &title
    };
    let short = id.split('-').next().unwrap_or(id);
    format!("━━━━━━━━━━━━━━━━\n**第 {round} 轮**  ·  `{title}`  ·  `{short}`\n\n{body}")
}

/// Keep UTF-16 limits even for emoji. Prefer complete lines and re-open
/// fenced code when an answer spans multiple Discord messages.
pub(super) fn chunks(mut input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut fence: Option<String> = None;
    let mut line_start = true;
    while !input.is_empty() {
        let mut piece = fence.as_ref().map(|s| format!("{s}\n")).unwrap_or_default();
        let mut budget = 1900 - piece.encode_utf16().count();
        let mut end = 0;
        let mut newline = None;
        for (i, ch) in input.char_indices() {
            if budget < ch.len_utf16() {
                break;
            }
            budget -= ch.len_utf16();
            end = i + ch.len_utf8();
            if ch == '\n' && end > 400 {
                newline = Some(end);
            }
        }
        if end < input.len() {
            end = newline.unwrap_or(end);
        }
        let (head, tail) = input.split_at(end);
        for line in head.split_inclusive('\n') {
            if line_start
                && line.trim_start().starts_with("```")
                && !line.trim_start()[3..].contains("```")
            {
                fence = if fence.is_some() {
                    None
                } else if line.len() < 100 {
                    Some(line.trim().to_owned())
                } else {
                    Some("```".into())
                };
            }
            line_start = line.ends_with('\n');
        }
        piece.push_str(head);
        if fence.is_some() {
            piece.push_str("\n```");
        }
        if !piece.trim().is_empty() {
            out.push(piece);
        }
        input = tail;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn filter_before_sending() {
        let mut row = json!({"data":"Normal","message":{"role":"assistant","content":"<think>hidden</think> 完成","reasoning":"secret"}});
        assert_eq!(final_text(&row).as_deref(), Some("完成"));
        for kind in [
            json!({"CallTool":[]}),
            json!({"Hide":[3,null,true]}),
            json!("Voice"),
        ] {
            row["data"] = kind;
            assert_eq!(final_text(&row), None);
        }
        row["data"] = json!("Normal");
        row["message"]["tool_calls"] = json!([{}]);
        assert_eq!(final_text(&row), None);
        row["message"]["tool_calls"] = json!(null);
        row["message"]["content"] = json!("<think>private");
        assert_eq!(final_text(&row), None);
        row["message"]["content"] = json!("secret");
        for role in ["tool", "user", "system", "developer"] {
            row["message"]["role"] = json!(role);
            assert_eq!(final_text(&row), None);
        }
    }
    #[test]
    fn desktop_heading_distinguishes_sessions_without_repeating_on_chunks() {
        let body = "正文".repeat(3000);
        let a = desktop_answer("同名\n会话", "12345678-abcdef", 2, &body);
        let b = desktop_answer("同名 会话", "87654321-abcdef", 1, "答案");
        assert!(a.contains("第 2 轮") && a.contains("12345678") && a.contains("同名 会话"));
        assert!(b.contains("第 1 轮") && b.contains("87654321"));
        let pages = chunks(&a);
        assert!(pages.len() > 1);
        assert_eq!(pages.concat(), a);
        assert_eq!(pages.iter().filter(|s| s.contains('━')).count(), 1);
        assert!(!desktop_answer("a```b", "uuid", 1, "Q").contains("```"));
    }

    #[test]
    fn split_emoji_and_code() {
        let s = "中文😀".repeat(3000);
        assert_eq!(chunks(&s).concat(), s);
        let pages = chunks(&format!("```rs\n{s}\n```"));
        assert!(pages.len() > 2);
        assert!(pages.iter().all(|p| p.encode_utf16().count() <= 2000
            && p.starts_with("```rs\n")
            && p.ends_with("```")));
    }
}
