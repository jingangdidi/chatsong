use tracing::{event, Level};

use super::select::{Criteria, Item, evaluate_decisions};
use crate::{
    error::MyError,
    info::{
        get_previous_qa_pair,
        hide_messages_by_idx,
        restore_all_hidden_msgs,
    },
};

fn build_history_items(
    previous_qa_pair: &[(Vec<usize>, Vec<String>, Vec<String>)],
    indices: impl IntoIterator<Item = usize>,
    with_neighbors: bool,
) -> Vec<Item> {
    fn first_chars(text: &str, count: usize) -> &str {
        text.char_indices()
            .nth(count)
            .map_or(text, |(index, _)| &text[..index])
    }

    fn last_chars(text: &str, count: usize) -> &str {
        text.char_indices()
            .rev()
            .nth(count)
            .map_or(text, |(index, ch)| &text[index + ch.len_utf8()..])
    }

    fn neighbor_excerpt(questions: &[String], answers: &[String]) -> String {
        let questions = questions.join("\n");
        let answers = answers.join("\n");

        let question_head = first_chars(&questions, 320);
        let answer_head = first_chars(&answers, 280);
        let answer_excerpt = answer_head.split_once("```").map_or(answer_head, |(before, _)| before);

        format!("User: {question_head}\nAssistant（摘录）: {answer_excerpt}")
    }

    fn target_text(questions: &[String], answers: &[String]) -> String {
        let questions = questions.iter().map(|question| format!("User: {question}\n\n"));

        let answers = answers.iter().map(|answer| {
            if first_chars(answer, 1_800).len() == answer.len() {
                format!("Assistant: {answer}\n\n")
            } else {
                let head = first_chars(answer, 1_200);
                let tail = last_chars(answer, 400);
                format!("Assistant: {head}\n【中间省略】\n{tail}\n\n")
            }
        });

        questions.chain(answers).collect::<Vec<_>>().join("\n")
    }

    let excerpts: Vec<_> = if with_neighbors {
        previous_qa_pair
            .iter()
            .map(|(_, questions, answers)| neighbor_excerpt(questions, answers))
            .collect()
    } else {
        Vec::new()
    };

    indices
        .into_iter()
        .map(|index| {
            let (_, questions, answers) = &previous_qa_pair[index];
            let mut sections = Vec::with_capacity(3);

            if let Some(previous) = index.checked_sub(1).and_then(|i| excerpts.get(i)) {
                sections.push(format!("【前一对】\n{previous}"));
            }

            let target = target_text(questions, answers);
            sections.push(format!("【目标问答】\n{target}"));

            if let Some(next) = excerpts.get(index + 1) {
                sections.push(format!("【后一对】\n{next}"));
            }

            Item::new(index.to_string(), String::new(), sections.join("\n\n"))
        })
        .collect()
}

/// 隐藏与 `question` 无关的问答对
pub async fn hide_unrelevant_msg(uuid: &str, url: &str, question: &str) -> Result<Option<Vec<String>>, MyError> {
    restore_all_hidden_msgs(uuid);
    let previous_qa_pair = get_previous_qa_pair(uuid);

    let context_criteria = Criteria::new(
        "判断 description 中【目标问答】在 question 当前任务中的作用。相邻区块可缺省，仅用于理解目标问答。依据已有文本识别指代、方案引用、操作对象和约束。有可用的事实、限制、步骤、代码、尝试或结果，选 relevant。目标问答定义了当前任务沿用的方案或对象，即使执行记录在相邻问答中，也选 relevant。有具体联系但指代、适用性或用途未确认，选 possibly_relevant。只有共同主题或术语，找不到具体用途或联系，选 not_relevant。".to_string(),
        &[
            ("relevant", "目标问答提供当前任务可用的信息，或定义当前任务明确沿用的方案、对象或约束。"),
            ("possibly_relevant", "存在具体的潜在用途或引用，但依据现有文本无法确认。"),
            ("not_relevant", "目标问答对当前任务没有可用信息，也无具体的潜在联系。"),
        ],
        &["not_relevant"],
    );

    let target_criteria = Criteria {
        instructions: "判断目标问答能否作为当前问题的输入。能补全当前对象、提供设计、实现、输入、限制、选择、操作结果或后续处理依据，判 relevant。用户继续、修改、对比、扩展或排查同一任务时，原来的方案和实现依然有用。能看到具体联系但无法确认，判 possibly_relevant。独立的其他任务或仅表面同类的话题判 not_relevant。".to_string(),
        ..context_criteria.clone()
    };

    // 第一轮只传目标问答
    let items = build_history_items(&previous_qa_pair, 0..previous_qa_pair.len(), false);
    let decisions = evaluate_decisions(url, question, &target_criteria, &items).await?;

    let mut hide_scores = vec![None; items.len()];
    let mut recheck = Vec::new();

    for (index, decision) in decisions.into_iter().enumerate() {
        let Some(answer) = decision.filter(|answer| answer.choice == "not_relevant") else {
            continue;
        };
        let Some(&probability) = answer.probabilities.get("not_relevant") else {
            continue;
        };

        if probability < 0.60 {
            recheck.push((index, probability));
        } else {
            hide_scores[index] = Some(probability);
        }
    }

    // 第二轮只给低分的隐藏候选补前后摘录
    let recheck_count = recheck.len();
    if recheck_count > 0 {
        let context_items = build_history_items(
            &previous_qa_pair,
            recheck.iter().map(|&(index, _)| index),
            true,
        );
        let decisions = evaluate_decisions(url, question, &context_criteria, &context_items).await?;

        for ((index, first_probability), decision) in recheck.into_iter().zip(decisions) {
            let Some(answer) = decision else {
                continue;
            };
            let (Some(&relevant), Some(&not_relevant)) = (
                answer.probabilities.get("relevant"),
                answer.probabilities.get("not_relevant"),
            ) else {
                continue;
            };

            let rescue = answer.choice == "relevant" && relevant >= 0.55 && not_relevant <= 0.20;

            if !rescue {
                hide_scores[index] = Some(first_probability);
            }
        }
    }

    //event!(Level::INFO, "{} QA filter: candidates={}, rechecked={}, hidden={}", uuid, items.len(), recheck_count, hide_scores.iter().flatten().count());

    let mut hide_ids = Vec::new();
    for (index, score) in hide_scores.into_iter().enumerate() {
        let Some(probability) = score else {
            continue;
        };
        let indices = &previous_qa_pair[index].0;

        event!(Level::INFO, "{} hide not relevant Q&A {} (first_p_not_relevant={:.4})", uuid, index, probability);

        hide_messages_by_idx(uuid, indices);
        hide_ids.extend(indices.iter().map(|id| id.to_string()));
    }

    Ok((!hide_ids.is_empty()).then_some(hide_ids))
}
