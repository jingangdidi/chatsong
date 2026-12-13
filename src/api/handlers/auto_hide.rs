use std::collections::HashMap;
use std::sync::Mutex;

use axum::extract::{Query, OriginalUri};
use axum_extra::extract::cookie::CookieJar;
use once_cell::sync::Lazy;
use tracing::{event, Level};

static AUTO_HIDE: Lazy<Mutex<HashMap<String, bool>>> = Lazy::new(|| Mutex::new(HashMap::new()));

/// Handler for `/嵌套的前缀/auto-hide` GET
pub async fn auto_hide(Query(params): Query<HashMap<String, String>>, uri: OriginalUri, jar: CookieJar) {
    // 获取uuid
    if let Some(c) = jar.get("srx-tzn") { // 获取cookie
        let uuid = c.value().to_string();
        let set_auto_hide = params.get("autohide").unwrap() == "true";
        let mut data = AUTO_HIDE.lock().unwrap();
        *data.entry(uuid).or_insert(set_auto_hide) = set_auto_hide;
        event!(Level::INFO, "GET {}, set auto hide mode to {}", uri.path(), set_auto_hide); // 注意：`axum::http::Uri`只能捕获到`/hello`，不包含嵌套的`/嵌套的前缀`前缀，使用`OriginalUri`可以
    } else {
        event!(Level::INFO, "GET {}, set auto hide failed, no cookie", uri.path()); // 注意：`axum::http::Uri`只能捕获到`/hello`，不包含嵌套的`/嵌套的前缀`前缀，使用`OriginalUri`可以
    }
}

/// 判断是否启用自动隐藏无关消息
pub fn allow_auto_hide(uuid: &str) -> bool {
    let data = AUTO_HIDE.lock().unwrap();
    data.get(uuid).copied().unwrap_or(false)
}
