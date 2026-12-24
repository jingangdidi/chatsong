use std::collections::HashMap;

use axum::extract::Query;
use super::chat_uuid::ChatUuid;

/// info: 记录所有用户的信息
use crate::info::update_approval;

/// Handler for `/嵌套的前缀/approval` GET
pub async fn approval(Query(params): Query<HashMap<String, String>>, ChatUuid(uuid): ChatUuid) {
    let approval = params.get("approval").cloned().unwrap_or_else(|| "false".to_owned());
    update_approval(&uuid, Some(approval));
}
