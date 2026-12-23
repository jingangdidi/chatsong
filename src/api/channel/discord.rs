use super::{
    Channel,
    desktop::{self, Event},
    session::Session,
    settings::{Settings, catalog},
    text::chunks,
};
use serenity::{
    all::{
        ChannelId, Client, Context, CreateAllowedMentions, CreateMessage, EventHandler,
        GatewayIntents, Http, Message, Ready, UserId,
    },
    async_trait,
};
use std::{collections::VecDeque, sync::Arc};
use tokio::sync::{broadcast, mpsc};

const HELP: &str = "Chatsong 私信 · 普通文字直接追问\n\
!list  查看本次已绑定或新建的会话\n\
!auto  跟随电脑（默认）   !pin  固定当前会话\n\
!bind 完整UUID  临时切换并显示上次回答\n\
!last  查看最新回答    !current  查看当前会话\n\
!new  新建空白对话，或用 !new prompt=1 tools=group:codebase -- 你的问题\n\
!config model=1 tools=none skill=none effort=low num=unlimit\n\
!models · !prompts · !tools · !skills  查看选项\n\
!notify on/off  开关推送    !unbind  解除绑定\n\
!ask 内容  原样发送以命令符开头的问题\n\
手机运行参数独立。工具可能自动放行，Skill 可带入命令执行工具。";

struct Handler {
    owner: u64,
    tx: mpsc::Sender<Message>,
}

#[async_trait]
impl EventHandler for Handler {
    async fn ready(&self, _ctx: Context, _data: Ready) {
        tracing::info!("Chatsong Discord 已连接，仅接收授权用户的私信");
    }
    async fn message(&self, ctx: Context, msg: Message) {
        if msg.guild_id.is_some()
            || msg.author.bot
            || msg.webhook_id.is_some()
            || msg.author.id.get() != self.owner
        {
            return;
        }
        let channel = msg.channel_id;
        if self.tx.try_send(msg).is_err() {
            let _ = send(&ctx.http, channel, "手机请求队列已满，请稍后重试").await;
        }
    }
}

async fn send(http: &Http, channel: ChannelId, body: &str) -> Result<(), serenity::Error> {
    for text in chunks(body) {
        let mentions = CreateAllowedMentions::new()
            .everyone(false)
            .all_roles(false)
            .all_users(false)
            .replied_user(false);
        channel
            .send_message(
                http,
                CreateMessage::new()
                    .allowed_mentions(mentions)
                    .content(text),
            )
            .await?;
    }
    Ok(())
}

// Only the legacy -C entry point accepts an environment override.
fn cli_owner() -> Result<Option<std::num::NonZeroU64>, &'static str> {
    match std::env::var("CHATSONG_DISCORD_USER_ID") {
        Ok(id) => id.parse().map(Some).map_err(|_| "授权用户 ID 无效"),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(_) => Err("授权用户 ID 无效"),
    }
}

async fn application_owner(http: &Http) -> Result<u64, &'static str> {
    let info = http
        .get_current_application_info()
        .await
        .map_err(|_| "无法查询 Bot 所有者")?;
    let owner = info
        .team
        .map(|t| t.owner_user_id)
        .or_else(|| info.owner.map(|u| u.id))
        .ok_or("未找到 Bot 所有者")?;
    Ok(owner.get())
}

pub(super) async fn run(channel: &Channel) -> Result<(), &'static str> {
    // Subscribe before awaiting Discord so initial Web turns queue up.
    let events = desktop::subscribe();
    let (token, configured_owner) = match channel {
        Channel::Discord { token, .. } => (token, cli_owner()?),
        Channel::DiscordFile { token, user_id } => (token, *user_id),
    };
    let token = token.as_str();
    let http = Arc::new(Http::new(token));
    let owner = match configured_owner {
        Some(id) => id.get(),
        None => application_owner(&http).await?,
    };
    let (tx, rx) = mpsc::channel(12);
    let mut client = Client::builder(token, GatewayIntents::DIRECT_MESSAGES)
        .event_handler(Handler { owner, tx })
        .await
        .map_err(|_| "无法初始化 Discord 客户端")?;
    tracing::info!("Discord 私信模式，不注册或覆盖服务器命令");
    tokio::select! {
        result=client.start()=>result.map_err(|_|"连接结束，请检查 Bot 配置和网络"),
        _=Box::pin(worker(http,UserId::new(owner),rx,events))=>Err("Discord 消息处理已结束"),
    }
}

struct State {
    session: Option<Session>,
    notify: bool,
    follow: bool,
    desktop_id: Option<String>,
    known: VecDeque<String>,
}

fn split_new(args: &str) -> (&str, &str) {
    if let Some(q) = args.strip_prefix("-- ") {
        return ("", q.trim());
    }
    if let Some((opts, q)) = args.split_once(" -- ") {
        return (opts.trim(), q.trim());
    }
    if args
        .split_whitespace()
        .next()
        .is_some_and(|w| w.contains('='))
    {
        (args, "")
    } else {
        ("", args)
    }
}

impl State {
    fn bind(&mut self, session: Session) {
        self.known.retain(|id| *id != session.id);
        self.known.push_front(session.id.clone());
        self.known.truncate(15);
        self.session = Some(session);
    }

    fn follow_desktop(&mut self, id: &str) -> Result<(), String> {
        if !desktop::visible(id) {
            return Err("当前网页会话不可用".into());
        }
        if self.session.as_ref().is_none_or(|s| s.id != id) {
            self.bind(Session::bind(id)?);
            tracing::info!("Discord 已跟随电脑会话");
        }
        Ok(())
    }

    fn event(&mut self, event: Event) -> Option<Arc<str>> {
        match event {
            Event::Selected(id) => {
                if self.follow && self.follow_desktop(&id).is_err() {
                    self.session = None;
                }
                self.desktop_id = Some(id);
                None
            }
            Event::Answer { id, text } => {
                // A completion must never change which turn a mobile reply targets.
                if self.notify
                    && self.session.as_ref().is_some_and(|s| s.id == id)
                    && desktop::visible(&id)
                {
                    Some(text)
                } else {
                    None
                }
            }
        }
    }

    async fn handle(&mut self, input: &str) -> Result<String, String> {
        let text = input.trim();
        let (cmd, args) = match text.strip_prefix('!').or_else(|| text.strip_prefix('/')) {
            Some(s) => s
                .split_once(char::is_whitespace)
                .map(|(c, a)| (c, a.trim()))
                .unwrap_or((s, "")),
            None => ("ask", text),
        };
        match cmd {
            "help" => return Ok(HELP.into()),
            "tools" | "models" | "skills" | "prompts" => return Ok(catalog(cmd)),
            "list" => {
                let list = self
                    .known
                    .iter()
                    .filter(|id| !crate::info::is_incognito(id))
                    .map(|id| {
                        format!(
                            "{}\n{id}",
                            crate::info::get_chat_name(id)
                                .chars()
                                .take(64)
                                .collect::<String>()
                        )
                    })
                    .collect::<Vec<_>>();
                return Ok(if list.is_empty() {
                    "暂无手机会话，请使用 !bind 完整UUID 或 !new".into()
                } else {
                    list.join("\n\n")
                });
            }
            "auto" => {
                self.follow = true;
                if let Some(id) = self.desktop_id.clone() {
                    self.follow_desktop(&id)?;
                    return Ok(format!("已跟随电脑会话 {id}，用 !last 查看最新回答"));
                }
                return Ok("已开启自动跟随，等待电脑刷新、切换或提问".into());
            }
            "pin" => {
                if self.session.is_none() {
                    return Err("当前尚无会话可固定".into());
                }
                self.follow = false;
                return Ok("已固定当前会话，发送 !auto 恢复自动跟随".into());
            }
            "unbind" => {
                self.follow = false;
                self.session = None;
                return Ok("已解除绑定，发送 !auto 恢复自动跟随".into());
            }
            "bind" | "switch" => {
                let s = Session::bind(args)?;
                let mut reply = format!("已绑定 {}\n{}", s.id, s.settings.summary());
                if let Some(answer) = s.latest()? {
                    reply.push_str("\n\n");
                    reply.push_str(&answer);
                }
                self.bind(s);
                return Ok(reply);
            }
            "new" => {
                let (opts, question) = split_new(args);
                let (settings, prompt) = Settings::default().change(opts, true)?;
                let mut s = Session::new(settings, prompt).await?;
                let reply = if question.is_empty() {
                    format!("新对话\n{}", s.current())
                } else {
                    let answer = Box::pin(s.ask(question)).await.unwrap_or_else(|e| e);
                    format!("新对话 {}\n{answer}", s.id)
                };
                self.bind(s);
                return Ok(reply);
            }
            "notify" => {
                self.notify = match args {
                    "on" => true,
                    "off" => false,
                    _ => return Err("用法 !notify on/off".into()),
                };
                return Ok(if self.notify {
                    "已开启推送".into()
                } else {
                    "已关闭推送".into()
                });
            }
            _ => {}
        }
        let s = self
            .session
            .as_mut()
            .ok_or("尚未绑定。请在电脑端提问或刷新，或发送 !auto / !new。用 !help 查看命令")?;
        if crate::info::is_incognito(&s.id) {
            return Err("不支持无痕对话".into());
        }
        match cmd {
            "current" => Ok(format!(
                "{} · {}\n{}",
                if self.follow {
                    "自动跟随"
                } else {
                    "固定会话"
                },
                if self.notify {
                    "推送开启"
                } else {
                    "推送关闭"
                },
                s.current()
            )),
            "last" => s.latest()?.ok_or_else(|| "当前轮尚无最终文本".into()),
            "config" => {
                if !args.is_empty() {
                    s.settings = s.settings.change(args, false)?.0;
                }
                Ok(s.settings.summary())
            }
            "ask" => Box::pin(s.ask(args)).await,
            _ => Err("未知命令，请用 !help 查看。要发送原文请加 !ask".into()),
        }
    }
}

async fn worker(
    http: Arc<Http>,
    owner: UserId,
    mut rx: mpsc::Receiver<Message>,
    mut events: broadcast::Receiver<Event>,
) {
    let mut state = State {
        session: None,
        notify: true,
        follow: true,
        desktop_id: None,
        known: VecDeque::new(),
    };
    let mut dm = None;
    let mut recent = VecDeque::new();
    loop {
        tokio::select! {
            // Apply pending desktop switches before interpreting a follow-up.
            biased;
            next=events.recv()=>{
                let event=match next {
                    Ok(event)=>event,
                    Err(broadcast::error::RecvError::Lagged(n))=>{
                        if state.follow {state.session=None;}
                        state.desktop_id=None;
                        tracing::warn!(missed=n,"Discord 桌面事件积压，可能漏推。请刷新电脑页面");
                        continue;
                    }
                    Err(broadcast::error::RecvError::Closed)=>break,
                };
                let Some(answer)=state.event(event) else {continue};
                let channel=match dm {
                    Some(id)=>id,
                    None=>match owner.create_dm_channel(&http).await {
                        Ok(private)=>{dm=Some(private.id);private.id}
                        Err(e)=>{
                            tracing::warn!("Discord 无法打开授权用户的私信，请检查用户 ID 和私信权限: {}",e);
                            continue;
                        }
                    }
                };
                if let Err(e)=send(&http,channel,&answer).await {
                    dm=None;
                    tracing::warn!("Discord 推送失败，可用 !last 重查: {}",e);
                }else {
                    tracing::info!("Discord 已推送电脑端最终回答");
                }
            }
            msg=rx.recv()=>{
                let Some(msg)=msg else {break};
                if recent.contains(&msg.id){continue;}
                if recent.len()==128 {recent.pop_front();}
                recent.push_back(msg.id);
                dm=Some(msg.channel_id);
                let reply=Box::pin(state.handle(msg.content.trim())).await.unwrap_or_else(|e|e);
                if let Err(e)=send(&http,msg.channel_id,&reply).await {
                    tracing::warn!("Discord 发送失败，可用 !last 重查: {}",e);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_question_preserves_equals_and_spaces() {
        assert_eq!(
            split_new("tools=a,b skill=x -- a = b -- c"),
            ("tools=a,b skill=x", "a = b -- c")
        );
        assert_eq!(split_new("你好"), ("", "你好"));
        assert_eq!(split_new("prompt=1"), ("prompt=1", ""));
        assert_eq!(split_new("-- a=b"), ("", "a=b"));
    }
}
