use axum::extract::OriginalUri;
use super::chat_uuid::ChatUuid;
use tracing::{event, Level};

use crate::{
    parse_paras::PARAS,
    system_one::select_tools::get_relevant_tools,
    api::handlers::systemone_toggle::is_systemone,
};

/// Handler for `/嵌套的前缀/systemone` GET
pub async fn systemone(uri: OriginalUri, ChatUuid(uuid): ChatUuid, body: String) -> String {
    let mut result = String::new();
    event!(Level::INFO, "{} POST {}", uuid, uri.path());
    if is_systemone(&uuid) {
        if let Some(url) = PARAS.systemone.as_ref() {
            match get_relevant_tools(url, &body).await {
                Ok(tools) => {
                    let t = tools.iter().map(|t| format!("{}({})", t.1, t.2)).collect::<Vec<_>>();
                    if t.is_empty() {
                        event!(Level::INFO, "{} relevant tools: None", uuid);
                    } else {
                        event!(Level::INFO, "{} relevant tools: {}", uuid, t.join(", "));
                    }
                    result = tools.into_iter().map(|t| t.0).collect::<Vec<_>>().join(",");
                },
                Err(e) => event!(Level::ERROR, "{} system one decision error: {}", uuid, e),
            }
        }
    }
    result
}
