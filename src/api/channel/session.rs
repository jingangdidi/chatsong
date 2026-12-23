//! No HTTP listener, second history store or browser cookie is needed.
use super::{MOBILE, settings::Settings, text::final_text};
use crate::{
    api::handlers::{
        chat::{chat, get_qa_msg_p},
        goal::running_goal,
    },
    graph::get_all_related_uuid,
    info::{self, DATA, DataType},
    openai::for_chat::not_use_stream,
    parse_paras::PARAS,
    tools::run_tools,
};
use axum::{
    extract::{ConnectInfo, OriginalUri, Query},
    http::Uri,
};
use axum_extra::extract::cookie::CookieJar;
use chrono::Local;
use openai_dive::v1::{
    api::Client,
    resources::chat::{
        ChatCompletionParametersBuilder, ChatCompletionResponseFormat, ChatMessage,
        ChatMessageContent,
    },
};
use std::{collections::HashMap, net::SocketAddr};
use tokio::sync::mpsc;
use uuid::Uuid;

const UNAVAILABLE: &str = "会话不可用或已进入无痕模式，请重新绑定";
const FAILED: &str = "本轮未取得最终文本，请查看电脑端记录";

pub(super) struct Session {
    pub id: String,
    pub settings: Settings,
}

impl Session {
    pub fn bind(input: &str) -> Result<Self, String> {
        let id = Uuid::parse_str(input)
            .map_err(|_| "请使用网页显示的完整 UUID")?
            .to_string();
        if !info::contain_uuid(&id) || info::is_incognito(&id) {
            return Err(UNAVAILABLE.into());
        }
        Ok(Self {
            id,
            settings: Settings::default(),
        })
    }

    pub async fn new(settings: Settings, prompt: usize) -> Result<Self, String> {
        // Use Chatsong's own prompt.txt + Info initialization. Passing no old
        // cookie avoids pop_message_before_end on the desktop's current UUID.
        let params = HashMap::from([
            ("q".into(), "1".into()),
            ("prompt".into(), prompt.to_string()),
            ("model".into(), settings.model.to_string()),
            ("num".into(), settings.num.clone()),
            ("chatname".into(), String::new()),
        ]);
        let (jar, _response) = Box::pin(chat(
            Query(params),
            OriginalUri(Uri::from_static("/v1/chat")),
            ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 0))),
            CookieJar::new(),
            String::new(),
        ))
        .await
        .map_err(|_| "无法新建会话")?;
        let id = jar
            .get("srx-tzn")
            .ok_or("创建会话未返回 UUID")?
            .value()
            .to_owned();
        // With no prompt, the normal Web response creates Info lazily. Only
        // materialize a fresh UUID here, never restore hidden messages on bind.
        if !info::contain_uuid(&id) {
            let _ = info::get_log_for_display(&id, false);
        }
        let _ = get_all_related_uuid(&id, true);
        Ok(Self { id, settings })
    }

    pub fn latest(&self) -> Result<Option<String>, String> {
        answer_after(&self.id, 0, Delivery::Requested)
    }

    pub fn current(&self) -> String {
        format!(
            "{}\n{}\nPrompt · {}\n{}",
            self.id,
            info::get_chat_name(&self.id),
            info::get_prompt_name(&self.id),
            self.settings.summary()
        )
    }

    pub async fn ask(&mut self, question: &str) -> Result<String, String> {
        let id = &self.id;
        if question.trim().is_empty() {
            return Err("请输入问题".into());
        }
        if running_goal(id) {
            return Err("请先在网页结束当前目标任务".into());
        }
        let s = &self.settings;
        let (tools, skills) = s.selection()?;
        let (key, endpoint, model, reasoning) = PARAS
            .api
            .get_model_by_usize(s.model)
            .map_err(|_| "模型不可用")?;
        let mut client = Client::new(key);
        client.set_base_url(&endpoint);
        let mut builder = ChatCompletionParametersBuilder::default();
        builder
            .model(model.clone())
            .response_format(ChatCompletionResponseFormat::Text);
        if reasoning {
            builder.reasoning_effort(s.reasoning()?);
        }
        if let Some(t) = s.temp {
            builder.temperature(t);
        }
        if let Some(p) = s.top_p {
            builder.top_p(p);
        }
        let window = get_qa_msg_p(Some(&s.num), false).map_err(|_| "上下文设置无效")?;
        {
            let data = DATA.lock().map_err(|_| UNAVAILABLE)?;
            let info = data
                .get(id)
                .filter(|i| !i.is_incognito)
                .ok_or(UNAVAILABLE)?;
            let just_prompt = info.prompt.is_some() && info.messages.len() == 1;
            if (info.pop > 0 && !just_prompt)
                || info
                    .messages
                    .last()
                    .is_some_and(|m| matches!(m.data, DataType::CallTool(_)))
            {
                return Err("该会话有待处理的输入或工具任务，请先在网页完成这一轮".into());
            }
        }
        info::insert_message(
            id,
            ChatMessage::User {
                content: ChatMessageContent::Text(question.to_owned()),
                name: None,
            },
            None,
            Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            false,
            DataType::Normal,
            window,
            &model,
            None,
            false,
        );
        let start = info::get_messages_num(id);
        let result = if tools.is_some() || skills.is_some() {
            let (tx, mut rx) = mpsc::channel(16);
            // Keep large tool futures off the Discord worker's Windows stack.
            let mut run = Box::pin(run_tools(
                tools,
                skills,
                id.clone(),
                tx.clone(),
                client,
                builder,
                &model,
                None,
                false,
            ));
            // Only this future is authorized. Do not forward progress, tool
            // outputs or approval text into Discord, even on an error.
            MOBILE.scope((id.clone(),tx),async {
                loop {
                    tokio::select! {
                        r=&mut run => break r.map_err(|_|FAILED),
                        Some(frame)=rx.recv() => {
                            if is_approval(&frame) {
                                break Err("此工具需要审批，手机调用已停止。请按 channel/README.md 接入独立审批");
                            }
                        }
                    }
                }
            }).await
        } else {
            builder.messages(info::get_messages(id));
            match builder.build() {
                Ok(params) => Box::pin(not_use_stream(id.clone(), client, params, &model, true))
                    .await
                    .map(|_| ())
                    .map_err(|_| FAILED),
                Err(_) => Err(FAILED),
            }
        };
        if let Err(reason) = result {
            // Finish our own pending user row on failure, without including
            // backend errors, credentials, or partial tool output.
            let pending = DATA.lock().ok().is_some_and(|data| {
                data.get(id).is_some_and(|i| {
                    !i.is_incognito
                        && (i.messages.len() == start
                            || i.messages
                                .last()
                                .is_some_and(|m| matches!(m.data, DataType::CallTool(_))))
                })
            });
            if pending {
                info::insert_message(
                    id,
                    ChatMessage::Assistant {
                        content: Some(ChatMessageContent::Text(reason.into())),
                        reasoning: None,
                        reasoning_content: None,
                        refusal: None,
                        name: None,
                        audio: None,
                        tool_calls: None,
                    },
                    None,
                    Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
                    false,
                    DataType::Normal,
                    None,
                    &model,
                    None,
                    false,
                );
            }
            return Err(reason.into());
        }
        answer_after(id, start, Delivery::Requested)?.ok_or_else(|| FAILED.to_owned())
    }
}

pub(super) enum Delivery {
    Requested,
    DesktopPush,
}

/// Read only the completed row, never a tool display row or a stale answer.
pub(super) fn answer_after(
    id: &str,
    after: usize,
    delivery: Delivery,
) -> Result<Option<String>, String> {
    if running_goal(id) {
        return Ok(None);
    }
    let (row, header) = {
        let data = DATA.lock().map_err(|_| UNAVAILABLE)?;
        let info = data
            .get(id)
            .filter(|s| !s.is_incognito)
            .ok_or(UNAVAILABLE)?;
        let len = info.messages.len();
        if len <= after || info.pop > 0 {
            return Ok(None);
        }
        let Some(row) = info
            .messages
            .last()
            .filter(|r| matches!(r.data, DataType::Normal))
        else {
            return Ok(None);
        };
        // Tools enabled on the request do not mean the model used one.
        // Check this turn only, under the same lock as the final row.
        let header = match delivery {
            Delivery::Requested => None,
            Delivery::DesktopPush => {
                if !info.messages[after..len - 1]
                    .iter()
                    .any(|m| matches!(m.data, DataType::CallTool(_)))
                {
                    return Ok(None);
                }
                Some((info.chat_name.clone(), info.num_q.1))
            }
        };
        (row.clone(), header)
    };
    // ChatData.message is private. Use the existing log serialization
    // contract instead of invoking get_log_for_display on live sessions.
    let json = serde_json::to_value(row).map_err(|_| FAILED)?;
    Ok(final_text(&json).map(|text| match header {
        Some((name, round)) => super::text::desktop_answer(&name, id, round, &text),
        None => text,
    }))
}

fn is_approval(frame: &[u8]) -> bool {
    let Some(body) = frame.strip_prefix(b"event: maindata\ndata: ") else {
        return false;
    };
    #[derive(serde::Deserialize)]
    struct Event {
        approval: Option<serde::de::IgnoredAny>,
    }
    serde_json::from_slice::<Event>(body).is_ok_and(|v| v.approval.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_only_sends_a_final_answer_after_a_tool_in_this_turn() {
        use serde_json::json;
        let id = Uuid::new_v4().to_string();
        let row = |n, kind, body| {
            json!({
                "id":n, "data":kind, "idx_qa":1, "idx_m":n,
                "message":{"role":"assistant","content":body}
            })
        };
        let info: info::Info = serde_json::from_value(json!({
            "uuid":id,"chat_name":"test","num_q":[1,1],
            "messages":[
                row(0,json!({"CallTool":[]}),"internal"),
                row(1,json!("Normal"),"answer")
            ]
        }))
        .unwrap();
        DATA.lock().unwrap().insert(id.clone(), info);
        let desktop = answer_after(&id, 0, Delivery::DesktopPush)
            .unwrap()
            .unwrap();
        assert!(desktop.ends_with("answer") && !desktop.contains("internal"));
        // Starting after the tool means the new turn never used it.
        assert!(
            answer_after(&id, 1, Delivery::DesktopPush)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            answer_after(&id, 1, Delivery::Requested)
                .unwrap()
                .as_deref(),
            Some("answer")
        );
        assert!(
            answer_after(&id, 2, Delivery::DesktopPush)
                .unwrap()
                .is_none()
        );
        DATA.lock().unwrap().remove(&id);
    }

    #[test]
    fn detects_only_approval_frames() {
        use crate::api::handlers::chat::MainData;
        for a in [None, Some("private".to_owned())] {
            let frame = MainData::prepare_sse(
                "test",
                0,
                "approval".into(),
                true,
                false,
                false,
                false,
                false,
                None,
                Some(0),
                a.clone(),
                false,
            )
            .unwrap();
            assert_eq!(is_approval(&frame), a.is_some());
        }
    }
}
