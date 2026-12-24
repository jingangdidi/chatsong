use axum::{
    async_trait,
    extract::{FromRequestParts, Query},
    http::{request::Parts, StatusCode, Uri},
};
use serde::Deserialize;
use uuid::Uuid;

pub struct ChatUuid(pub String);

#[derive(Deserialize)]
struct IdQuery {
    current_uuid: Option<String>,
    uuid: Option<String>,
}

fn canonical(s: &str) -> Result<String, StatusCode> {
    let id = Uuid::parse_str(s).map_err(|_| StatusCode::BAD_REQUEST)?;
    let normalized = id.to_string();
    if normalized != s {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(normalized)
}

// 首页允许缺少 current_uuid，已传但为空或无效时仍然拒绝
pub(super) fn read_current(uri: &Uri) -> Result<Option<String>, StatusCode> {
    let Query(q) = Query::<IdQuery>::try_from_uri(uri).map_err(|_| StatusCode::BAD_REQUEST)?;
    if let Some(target) = q.uuid.as_deref().filter(|s| !s.is_empty()) {
        canonical(target)?;
    }
    q.current_uuid.as_deref().map(canonical).transpose()
}

#[async_trait]
impl<S: Send + Sync> FromRequestParts<S> for ChatUuid {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let id = read_current(&parts.uri)?.ok_or(StatusCode::BAD_REQUEST)?;
        Ok(Self(id))
    }
}
