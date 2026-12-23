//! Events are emitted by the Web entry points only. No timer, HTTP callback
//! or Discord request runs in the Web handler.
use crate::info::{self, DATA};
use std::{
    net::{IpAddr, SocketAddr},
    sync::{Arc, LazyLock},
};
use tokio::sync::broadcast;

#[derive(Clone, Debug)]
pub(super) enum Event {
    Selected(String),
    Answer { id: String, text: Arc<str> },
}

static EVENTS: LazyLock<broadcast::Sender<Event>> = LazyLock::new(|| broadcast::channel(128).0);

pub(super) fn subscribe() -> broadcast::Receiver<Event> {
    EVENTS.subscribe()
}

// The Web UI counts every private LAN address as local. Do not forward
// another LAN user's conversation. Port zero is Session::new's internal call.
fn trusted(peer: SocketAddr, extra: Option<IpAddr>) -> bool {
    peer.port() != 0 && (peer.ip().is_loopback() || Some(peer.ip()) == extra)
}

static EXTRA_IP: LazyLock<Option<IpAddr>> = LazyLock::new(|| {
    let value = std::env::var("CHATSONG_DESKTOP_IP").ok()?;
    match value.trim().parse() {
        Ok(ip) => Some(ip),
        Err(_) => {
            tracing::warn!("CHATSONG_DESKTOP_IP 不是有效的 IP，仅跟随回环地址");
            None
        }
    }
});

fn eligible(peer: SocketAddr, id: &str) -> bool {
    if EVENTS.receiver_count() == 0 || id.is_empty() {
        return false;
    }
    if !trusted(peer, *EXTRA_IP) {
        if peer.port() != 0 {
            tracing::debug!(ip=%peer.ip(), "跳过非桌面来源，可配置 CHATSONG_DESKTOP_IP");
        }
        return false;
    }
    uuid::Uuid::parse_str(id).is_ok() && !info::is_incognito(id)
}

/// Desktop navigation never replays an old answer.
pub fn desktop_selected(peer: SocketAddr, id: &str) {
    if eligible(peer, id) {
        let _ = EVENTS.send(Event::Selected(id.to_owned()));
    }
}

/// A one-shot completion token. Dropping it on failure publishes nothing.
/// The selection is emitted at START so a slow older tab cannot take over.
pub struct DesktopTurn(Option<(String, usize)>);

impl DesktopTurn {
    pub fn begin(peer: SocketAddr, id: &str) -> Self {
        if !eligible(peer, id) {
            return Self(None);
        }
        let start = info::get_messages_num(id);
        let _ = EVENTS.send(Event::Selected(id.to_owned()));
        Self(Some((id.to_owned(), start)))
    }

    pub fn finish(self) {
        let Some((id, start)) = self.0 else { return };
        // Snapshot before returning to the web task: another question could
        // arrive while Discord is establishing the owner's first DM.
        if let Ok(Some(text)) =
            super::session::answer_after(&id, start, super::session::Delivery::DesktopPush)
        {
            let _ = EVENTS.send(Event::Answer {
                id,
                text: Arc::from(text),
            });
        }
    }
}

/// Recheck at dispatch in case privacy mode changed while the Bot was busy.
pub(super) fn visible(id: &str) -> bool {
    DATA.lock()
        .is_ok_and(|data| data.get(id).is_some_and(|s| !s.is_incognito))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_is_not_the_entire_lan_or_a_synthetic_call() {
        let host = SocketAddr::from(([192, 168, 1, 2], 1234));
        assert!(!trusted(host, None));
        assert!(trusted(host, Some(host.ip())));
        assert!(!trusted(SocketAddr::from(([127, 0, 0, 1], 0)), None));
        assert!(trusted(SocketAddr::from(([127, 0, 0, 1], 4040)), None));
        assert!(trusted("[::1]:4321".parse().unwrap(), None));
    }

    #[test]
    fn navigation_and_empty_completion_do_not_publish_answers() {
        let mut rx = subscribe();
        let id = uuid::Uuid::new_v4().to_string();
        let addr = SocketAddr::from(([127, 0, 0, 1], 8081));
        desktop_selected(addr, &id);
        DesktopTurn::begin(addr, &id).finish();
        for _ in 0..2 {
            assert!(matches!(rx.try_recv(),Ok(Event::Selected(current)) if current==id));
        }
        assert!(rx.try_recv().is_err());
    }
}
