use std::net::SocketAddr;

use axum::{
    http::StatusCode,
    extract::{
        OriginalUri,
        ConnectInfo,
    },
    response::{Html, IntoResponse, Redirect, Response},
};

use tracing::{event, Level};
use uuid::Uuid;

/// html_page: 生成主页面html字符串
use crate::{
    info::{
        contain_uuid, // 判断指定uuid是否已存在于DATA中，不存在则尝试从服务端存储路径下读取
        check_incognito, // 如果设置了无痕，则把当前uuid的问答信息都清空，返回true
        get_latest_log_file, // 获取指定输出路径下最近的chat记录文件路径，例如：`2024-04-04_12-49-50.log`
    },
    //html_page::{create_main_page_ch, create_main_page_en},
    html_page::create_main_page,
    api::handlers::chat::is_local_request,
};

/// Handler for `/嵌套的前缀` GET
/// 访问chat界面
pub async fn index(uri: OriginalUri, ConnectInfo(addr): ConnectInfo<SocketAddr>) -> Result<Response, StatusCode> {
    event!(Level::INFO, "GET {}", uri.path());
    let Some(uuid) = super::chat_uuid::read_current(&uri.0)? else {
        let target = format!("{}?current_uuid={}", uri.path(), Uuid::new_v4());
        let mut response = Redirect::temporary(&target).into_response();
        response.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-store"),
        );
        return Ok(response);
    };

    if !(check_incognito(&uuid) && get_latest_log_file(&uuid).is_empty()) {
        let _ = contain_uuid(&uuid);
    }
    let is_local = is_local_request(&addr.ip());
    let html = create_main_page(&uuid, uri.path().to_string(), is_local);
    #[cfg(feature = "bot")]
    crate::channel::desktop_selected(addr, &uuid);

    Ok((
        [("cache-control", "no-store"), ("referrer-policy", "no-referrer")],
        Html(html),
    ).into_response())
}
