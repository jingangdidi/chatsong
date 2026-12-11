use axum::{
    extract::OriginalUri,
    http::StatusCode,
    Json,
};
use axum_extra::extract::cookie::CookieJar;
use tracing::{event, Level};

/// info: 记录所有用户的信息
use crate::info::{
    hide_msg_by_id, // 从服务端指定uuid中隐藏/恢复指定id的信息，这里id格式是“h”+序号索引，比如“h0”表示第一条信息，成功则返回true，失败返回false
    hide_all_tool_msgs,
};

/// Handler for `/嵌套的前缀/hidemsg/:id` GET
/// url指定要隐藏/恢复的信息id
pub async fn hide_msg(axum::extract::Path(id): axum::extract::Path<String>, uri: OriginalUri, jar: CookieJar) -> StatusCode {
    // 返回的状态码
    let mut status_code = StatusCode::OK;
    // 获取uuid
    if let Some(c) = jar.get("srx-tzn") { // 获取cookie
        let uuid = c.value().to_string();
        // 从服务端该uuid中隐藏/恢复指定id的信息，这里id格式是“h”+序号索引，比如“h0”表示第一条信息，成功则返回true，失败返回false
        match hide_msg_by_id(&uuid, &id) {
            (true, None) => event!(Level::INFO, "{} GET {}, hide/restore message {} success", uuid, uri.path(), id), // 注意：`axum::http::Uri`只能捕获到`/hello`，不包含嵌套的`/嵌套的前缀`前缀，使用`OriginalUri`可以
            (false, Some(e)) => {
                event!(Level::INFO, "{} GET {}, hide/restore message {} failed: {}", uuid, uri.path(), id, e); // 注意：`axum::http::Uri`只能捕获到`/hello`，不包含嵌套的`/嵌套的前缀`前缀，使用`OriginalUri`可以
                status_code = StatusCode::BAD_REQUEST;
            },
            _ => unreachable!(),
        }
    } else {
        event!(Level::WARN, "GET {}, hide/restore message failed, no cookie", uri.path()); // 注意：`axum::http::Uri`只能捕获到`/hello`，不包含嵌套的`/嵌套的前缀`前缀，使用`OriginalUri`可以
    }
    // 返回状态码
    status_code
}

/// Handler for `/嵌套的前缀/hide-all-tool` GET
/// 返回被批量隐藏调用工具的信息 id 列表，例如 ["h3","h7"]
pub async fn hide_all_tool_msg(uri: OriginalUri, jar: CookieJar) -> Json<Vec<String>> {
    let ids = match jar.get("srx-tzn") {
        Some(c) => {
            let uuid = c.value();
            event!(Level::INFO, "{} GET {}, hide all tool messages", uuid, uri.path());
            hide_all_tool_msgs(uuid)
        },
        None => {
            event!(Level::WARN, "GET {}, hide all tool messages failed", uri.path());
            vec![]
        },
    };
    Json(ids)
}
