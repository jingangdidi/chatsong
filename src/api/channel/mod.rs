//! Discord 私信入口。配置、用法及可选的审批接入见 README.md。
mod credentials;
pub use credentials::DiscordConfig;
mod desktop;
mod discord;
pub use desktop::{DesktopTurn, desktop_selected};
mod session;
mod settings;
mod text;

use crate::error::MyError;
use tokio::sync::mpsc::Sender;

pub enum Channel {
    Discord {
        token: String,
        guild_id: u64,
    },
    DiscordFile {
        token: String,
        user_id: Option<std::num::NonZeroU64>,
    },
}

impl Channel {
    pub fn new_from_str(value: &str) -> Result<Self, MyError> {
        let invalid = || MyError::ParaError {
            para: "expected discord:<bot-token or @env>:<guild-id>".into(),
        };
        let (kind, config) = value.split_once(':').ok_or_else(invalid)?;
        if !kind.eq_ignore_ascii_case("discord") {
            return Err(invalid());
        }
        let mut parts = config.split(':');
        let token = parts.next().ok_or_else(invalid)?.trim();
        let guild_id = parts
            .next()
            .and_then(|s| s.parse().ok())
            .filter(|&n| n != 0)
            .ok_or_else(invalid)?;
        if token.is_empty() || parts.next().is_some() {
            return Err(invalid());
        }
        let token = if token == "@env" {
            std::env::var("CHATSONG_DISCORD_TOKEN")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| MyError::ParaError {
                    para: "missing CHATSONG_DISCORD_TOKEN".into(),
                })?
        } else {
            token.to_owned()
        };
        Ok(Self::Discord { token, guild_id })
    }

    pub async fn start_bot(&self) {
        if let Err(reason) = discord::run(self).await {
            tracing::error!("Discord: {}", reason);
        }
    }
}

// The core's normal approval state is shared by UUID, including with the browser.
// Never toggle it to authorize a mobile request. A task-local binding is dropped
// on cancellation and is NOT inherited by independently spawned Web tasks.
tokio::task_local! {
    static MOBILE: (String, Sender<Vec<u8>>);
}

/// Only the exact authorized DM turn can skip a tool prompt. See README.md.
pub fn mobile_approval(uuid: &str, sender: &Sender<Vec<u8>>) -> bool {
    MOBILE
        .try_with(|(id, tx)| id == uuid && tx.same_channel(sender))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_config_and_redaction() {
        assert!(matches!(
            Channel::new_from_str("Discord:token:42"),
            Ok(Channel::Discord { guild_id: 42, .. })
        ));
        for input in [
            "discord::23",
            "discord:hidden:0",
            "discord:hidden:x",
            "discord:hidden:1:2",
            "other:hidden:1",
        ] {
            let Err(e) = Channel::new_from_str(input) else {
                panic!("invalid input accepted")
            };
            assert!(!e.to_string().contains("hidden"));
        }
    }

    #[tokio::test]
    async fn approval_belongs_to_one_turn() {
        let (a, _rx) = tokio::sync::mpsc::channel(1);
        let (b, _rx2) = tokio::sync::mpsc::channel(1);
        MOBILE
            .scope(("one".into(), a.clone()), async {
                assert!(mobile_approval("one", &a));
                assert!(!mobile_approval("two", &a));
                assert!(!mobile_approval("one", &b));
                let web = a.clone();
                assert!(
                    !tokio::spawn(async move { mobile_approval("one", &web) })
                        .await
                        .unwrap()
                );
            })
            .await;
        assert!(!mobile_approval("one", &a));
    }
}
