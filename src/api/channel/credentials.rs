//! Discord settings embedded in the main RON configuration.
// Do not derive Debug or include credentials in validation errors.
use super::Channel;
use crate::error::MyError;
use std::num::NonZeroU64;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscordConfig {
    token: String,
    #[serde(default, deserialize_with = "read_user_id")]
    user_id: Option<String>,
}

// Keep the existing RON string syntax. Only an omitted field selects the owner.
fn read_user_id<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<String>, D::Error> {
    <String as serde::Deserialize>::deserialize(de).map(Some)
}

impl Channel {
    /// Like other Chatsong options, an explicit CLI value replaces the file setting.
    pub fn from_sources(
        cli: Option<&str>,
        discord: Option<DiscordConfig>,
    ) -> Result<Vec<Self>, MyError> {
        if let Some(value) = cli {
            return value.split("::").map(Self::new_from_str).collect();
        }
        let Some(DiscordConfig { token, user_id }) = discord else {
            return Ok(Vec::new());
        };
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(MyError::ParaError {
                para: "discord.token 为空或含无效字符".into(),
            });
        }
        let user_id = user_id
            .as_deref()
            .map(str::parse::<NonZeroU64>)
            .transpose()
            .map_err(|_| MyError::ParaError {
                para: "discord.user_id 必须是非零的 Discord 个人用户数字 ID".into(),
            })?;
        Ok(vec![Self::DiscordFile { token, user_id }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Config {
        #[serde(default)]
        discord: Option<DiscordConfig>,
    }

    fn read_config(s: &str) -> Option<DiscordConfig> {
        ron::from_str::<Config>(s).unwrap().discord
    }

    #[test]
    fn main_config_and_cli_precedence() {
        for empty in ["()", "(discord: None,)"] {
            assert!(
                Channel::from_sources(None, read_config(empty))
                    .unwrap()
                    .is_empty()
            );
        }
        let config = r#"(discord: Some((token: "test-only", user_id: "123456789012345678")),)"#;
        let channels = Channel::from_sources(None, read_config(config)).unwrap();
        assert!(
            matches!(&channels[..], [Channel::DiscordFile { token, user_id: Some(user_id) }]
            if token == "test-only" && user_id.get() == 123456789012345678)
        );
        let cli = Some("discord:first:1::discord:second:2");
        let channels = Channel::from_sources(cli, read_config(config)).unwrap();
        assert!(matches!(
            &channels[..],
            [
                Channel::Discord { guild_id: 1, .. },
                Channel::Discord { guild_id: 2, .. }
            ]
        ));
        assert!(Channel::from_sources(Some("invalid"), read_config(config)).is_err());
    }

    #[test]
    fn token_alone_selects_application_owner() {
        let cfg = read_config(r#"(discord: Some((token: "test-only",)),)"#);
        let channels = Channel::from_sources(None, cfg).unwrap();
        assert!(
            matches!(&channels[..], [Channel::DiscordFile { token, user_id: None }]
            if token == "test-only")
        );
    }

    #[test]
    fn invalid_config_never_falls_back_to_another_owner() {
        for text in [
            r#"(discord: Some((token: "secret", user_id: "")))"#,
            r#"(discord: Some((token: "secret", user_id: "0")))"#,
            r#"(discord: Some((token: "secret", user_id: "invalid")))"#,
            r#"(discord: Some((token: "secret token", user_id: "1")))"#,
            r#"(discord: Some((token: "", user_id: "1")))"#,
        ] {
            let Err(err) = Channel::from_sources(None, read_config(text)) else {
                panic!("invalid credentials accepted");
            };
            assert!(!err.to_string().contains("secret"));
        }
        assert!(
            ron::from_str::<Config>(r#"(discord: Some((token: "secret", user_id: 42)))"#).is_err()
        );
        assert!(
            ron::from_str::<Config>(r#"(discord: Some((token: "secret", user_ide: "42")))"#)
                .is_err()
        );
    }
}
