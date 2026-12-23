use std::collections::HashMap;
use std::env::{current_dir, current_exe};
use std::fs::{write, read_to_string, create_dir_all, remove_dir_all}; // remove_dir只删除空文件夹
use std::net::IpAddr; // 判断字符串 ip 地址是否有效
use std::path::{Path, PathBuf};
use std::ops::Deref;

use argh::FromArgs;
use chrono::{Local, NaiveDateTime};
use once_cell::sync::OnceCell;
use ron::de::from_str;
use serde::Deserialize;
use time::Duration;

/// token: 编码类型，返回CoreBPE对象
/// prompt: 内置的prompt
/// error: 定义的错误类型，用于错误传递
use crate::{
    prompt::create_prompt,
    error::MyError,
    tools::{
        Tools,
        built_in_tools::filesystem::utils::{
            check_path,
            normalize_path,
        },
        external_tools::{
            SingleExternalTool,
            ExternalTools,
        },
    },
    mcp::{
        McpServers,
        stdio::{
            StdIoServer,
            StdIoServers,
        },
        http::{
            HttpServer,
            HttpServers,
        },
    },
    skills::{Skills, SkillManager},
};

#[cfg(feature = "bot")]
use crate::channel::Channel;

pub struct GlobalParas(OnceCell<ParsedParas>);

impl GlobalParas {
    pub const fn new() -> Self {
        Self(OnceCell::new())
    }

    pub fn set(&self, value: ParsedParas) -> Result<(), ParsedParas> {
        self.0.set(value)
    }
}

impl Deref for GlobalParas {
    type Target = ParsedParas;

    fn deref(&self) -> &Self::Target {
        self.0
            .get()
            .expect("PARAS has not been initialized")
    }
}

/// 全局变量，可以修改，存储解析的命令行参数，在解析命令行参数时初始化
pub static PARAS: GlobalParas = GlobalParas::new();

#[derive(FromArgs)]
#[argh(help_triggers("-h", "--help"))] // https://github.com/google/argh/pull/106
/// server for LLM api
struct Paras {
    /// config file, contain api_key, endpoint, model name
    #[argh(option, short = 'c')]
    config: Option<String>,

    /// ip address, default: 127.0.0.1
    #[argh(option, short = 'a')]
    addr: Option<String>,

    /// port, default: 8080
    #[argh(option, short = 'p')]
    port: Option<u16>,

    /// search engine key, used for google search
    #[argh(option, short = 'e')]
    engine_key: Option<String>,

    /// search api key, used for google search
    #[argh(option, short = 's')]
    search_key: Option<String>,

    /// channel, multiple channels separated by `::`, currently only supports discord: `-C discord:token:guild_id`
    #[cfg(feature = "bot")]
    #[argh(option, short = 'C')]
    channels: Option<String>,

    /// allowed path, used for call tools, multiple paths separated by commas, default: ./
    #[argh(option, short = 'w')]
    allowed_path: Option<String>,

    /// allowed ip, default no limit
    #[argh(option, short = 'i')]
    allowed_ip: Vec<String>,

    /// graph file, default: search for the latest *.graph file in the output path
    #[argh(option, short = 'g')]
    graph: Option<String>,

    /// cookie max age, default: 1DAY, support: SECOND, MINUTE, HOUR, DAY, WEEK
    #[argh(option, short = 'm')]
    maxage: Option<String>,

    /// allow sharing of all chat logs
    #[argh(switch, short = 'r')]
    share: bool,

    /// chat page show english
    #[argh(switch, short = 'l')]
    english: bool,

    /// approval to call all tools without pop-up prompts
    #[argh(switch, short = 'A')]
    approval_all: bool,

    /// enable shortcut key code complete, can be used in any editor, support 4 modes: 1. press the Left Ctrl/command 3 times (code completion), 2. press the Right Ctrl/command 3 times (write code), 3. press Left Shift 4 times (debug), 4. press Right Shift 4 times (shell command)
    #[cfg(feature = "code-completion")]
    #[argh(switch, short = 'k')]
    shortcut_key: bool,

    /// qwen3-ASR model dir (config.json, merges.txt, model.safetensors, tokenizer_config.json, vocab.json)
    #[cfg(any(feature = "asr", feature = "asr-cuda", feature = "asr-metal"))]
    #[argh(option, short = 'd')]
    asr_dir: String,

    /// omni voice TTS model dir (config.json, tokenizer_config.json, model.safetensors, audio_tokenizer/config.json, audio_tokenizer/model.safetensors)
    #[cfg(any(feature = "tts", feature = "tts-cuda", feature = "tts-metal"))]
    #[argh(option, short = 'D')]
    tts_dir: String,

    /// reference audio for omni voice clone
    #[cfg(any(feature = "tts", feature = "tts-cuda", feature = "tts-metal"))]
    #[argh(option, short = 'R')]
    ref_audio: Option<String>,

    /// prompt role for asr and tts
    #[cfg(any(feature = "tts", feature = "tts-cuda", feature = "tts-metal", feature = "asr", feature = "asr-cuda", feature = "asr-metal"))]
    #[argh(option, short = 'E')]
    role: Option<String>,

    /// wake words, multiple words separated by commas, default: 你好,hello
    #[cfg(any(feature = "asr", feature = "asr-cuda", feature = "asr-metal"))]
    #[argh(option, short = 'W')]
    wake_words: Option<String>,

    /// stop words, multiple words separated by commas, default: 结束,stop
    #[cfg(any(feature = "asr", feature = "asr-cuda", feature = "asr-metal"))]
    #[argh(option, short = 'P')]
    stop_words: Option<String>,

    /// bark url or device key, used for sending push notifications to iPhone/iPad via the Bark app, e.g. `-B https://api.day.app/xxxxxxx` or `-B xxxxxxx`
    #[cfg(feature = "bark")]
    #[argh(option, short = 'B')]
    bark: Option<String>,

    /// skills path, default: ./skills
    #[argh(option, short = 'S')]
    skills: Option<String>,

    /// background color, support specify hex color or built-in colors: 1(#E6E6E6), 2(#F5F5DC), 3(#FFFFE0), 4(#E6E6FA), default: 1
    #[argh(option, short = 'b')]
    bgc: Option<String>,

    /// memory dir of memory.json, default: -o
    #[argh(option, short = 'M')]
    memory_dir: Option<String>,

    /// system one decision model url
    #[argh(option, short = 'O')]
    systemone: Option<String>,

    /// system one probability threshold, default: 0.5
    #[argh(option, short = 't')]
    threshold: Option<f64>,

    /// output path, default: ./chat-log
    #[argh(option, short = 'o')]
    outpath: Option<String>,
}

/// 存储解析后的命令行参数
///#[derive(Debug, Default)]
pub struct ParsedParas {
    pub api:          Api,                         // 各api的信息
    pub addr:         [u8; 4],                     // 要监听的地址，默认127.0.0.1，解析为[127, 0, 0, 1]
    pub addr_str:     String,                      // 要监听的地址，默认127.0.0.1
    pub port:         u16,                         // 要监听的端口，默认8080
    pub engine_key:   String,                      // 搜索引擎的key，去google开启并免费获取，使用google api进行搜索时要用，可以输入密码使用srx的search engine key
    pub search_key:   String,                      // 搜索api的key，去google开启并免费获取，每天免费100次搜索，使用google api进行搜索时要用，可以输入密码使用srx的search engine key
    #[cfg(feature = "bot")]
    pub channels:     Vec<Channel>,                // 要连接的机器人，当前只支持discord，需要bot的token和guild-id，多个channel`::`间隔，示例：`-C discord:token:guild_id`
    pub allowed_path: Vec<(PathBuf, PathBuf)>,     // allowed path (absolute path (may be not exist), normalized path) for tools, multiple paths separated by commas, default: ./
    pub allowed_ip:   Option<Vec<String>>,         // allowed ip, 默认 None 表示不限制，可指定自己电脑的ip，只允许自己使用
    pub prompt:       HashMap<usize, [String; 2]>, // 存储prompt
    pub graph:        String,                      // 图文件，默认在指定输出路径下搜索最新的“时间戳.graph”，指定的文件不存在或没有搜索到则创建空图结构，每次使用`ctrl-c`停止服务时程序会自动保存图文件
    pub maxage:       Duration,                    // cookie过期时间，默认1DAY，支持的单位：SECOND、MINUTE、HOUR、DAY、WEEK
    pub share:        bool,                        // 用户A将自己的uuid-a分享给用户B，用户B将自己的uuid-b与uuid-a建立间接关系（用户B在uuid-b页面左侧“uuid”中输入uuid-a），如果使用该参数，此时用户A可以看到用户B的uuid-b，如果不使用该参数，则用户A看不到用户B的uuid-b，即使用该参数则间接关系是双向的（互相可以看到建立间接关系的uuid-a和uuid-b），不使用该参数则间接关系是单向的（用户B可以看到uuid-a但用户A看不到uuid-b）
    pub english:      bool,                        // 是否展示英文界面，不指定则展示中文界面
    pub approval_all: bool,                        // approval to call all tools without pop-up prompts
    #[cfg(feature = "code-completion")]
    pub shortcut_key: bool,                        // 开启快捷键代码自动补全，可在任意编辑器调用，支持3种模式：1. 连按3次`Ctrl`键（Windows和Linux）或`Command`键（macOS），补全选中的代码，2. 连按4次左侧`Shift`键，修复选中的代码，3. 连按4次右侧`Shift`键，补全选中的shell命令或写出描述内容对应的shell命令
    #[cfg(any(feature = "asr", feature = "asr-cuda", feature = "asr-metal"))]
    pub asr_dir:      String,                      // Qwen3-ASR model dir: config.json, merges.txt, model.safetensors, tokenizer_config.json, vocab.json
    #[cfg(any(feature = "tts", feature = "tts-cuda", feature = "tts-metal"))]
    pub tts_dir:      String,                      // Omni voice TTS model dir: config.json, tokenizer_config.json, model.safetensors, audio_tokenizer/config.json, audio_tokenizer/model.safetensors
    #[cfg(any(feature = "tts", feature = "tts-cuda", feature = "tts-metal"))]
    pub ref_audio:    Option<PathBuf>,             // omni tts语音克隆所需的参考音频文件
    #[cfg(any(feature = "tts", feature = "tts-cuda", feature = "tts-metal", feature = "asr", feature = "asr-cuda", feature = "asr-metal"))]
    pub role:         String,                      // asr和tts语音提问llm时prompt的身份，默认是`日常聊天助手`，可自定义身份，比如`李世民`
    #[cfg(any(feature = "asr", feature = "asr-cuda", feature = "asr-metal"))]
    pub wake_words:       Vec<String>,                 // 语音asr唤醒词
    #[cfg(any(feature = "asr", feature = "asr-cuda", feature = "asr-metal"))]
    pub stop_words:       Vec<String>,                 // 语音asr结束词
    pub outpath:      String,                      // 输出结果路径，不存在则创建，已存在则删除其中的空uuid文件夹，默认./chat-log，不需要加上`/`或`\`后缀（加上了会自动去除），保存chat记录、生成的图片、音频等
    pub tools:        Tools,                       // all tools
    pub mcp_servers:  McpServers,                  // mcp servers
    pub bgc:          String,                      // 页面背景色
    pub skills:       Skills,                      // skills
    pub memory_dir:   String,                      // memory.json 存储路径，默认存储在-o指定的输出路径下
    pub systemone:    Option<String>,              // system one 决策模型的 url
    pub threshold:    f64,                         // system one 阈值，默认0.5，最大概率的选项小于该阈值则舍弃
    pub time:         NaiveDateTime,               // 开启服务时的时间戳，多个电脑同时开启服务，最后保存 graph 时会丢失其他电脑问答的节点，所以每次关闭服务保存 graph 文件时，还要检查下是否有比这个时间戳晚的 graph 文件，有则需要读取这些 graph 文件，将其中的 local 的 uuid 合并到当前 graph 再保存
    pub deepseek_search_api_key: String,           // 用于 search 和 fetch
    pub gpt_image_api_key: Option<(String, String, String)>, // 用于绘图和改图, (api key, base url, model name)
    #[cfg(feature = "bark")]
    pub bark_url:     String,                      // bark 的 url（含 device key），用于 bark 工具向手机发送通知；为空表示未配置
}

/// 解析参数
pub async fn parse_para() -> Result<ParsedParas, MyError> {
    let para: Paras = argh::from_env();
    let (api, other_para) = Api::new(para.config).await?;
    let english = if para.english { // 是否展示英文界面，不指定则展示中文界面
        true
    } else {
        if other_para.show_english {
            true
        } else {
            false
        }
    };
    let outpath = match para.outpath {
        Some(o) => get_outpath(&o),
        None => {
            if other_para.outpath.is_empty() {
                "./chat-log".to_string()
            } else {
                get_outpath(&other_para.outpath)
            }
        },
    };
    let allowed_ip = if !para.allowed_ip.is_empty() { Some(para.allowed_ip) } else { other_para.allowed_ip };
    let deepseek_search_api_key = api.get_deepseek_api_key();
    let gpt_image_api_key = api.get_gpt_image_api_key();
    let out: ParsedParas = ParsedParas{
        api: api,
        addr: match &para.addr { // 要监听的地址，默认127.0.0.1，解析为[127, 0, 0, 1]
            Some(a) => get_addr(a)?,
            None => {
                if other_para.ip_address.is_empty() {
                    [127, 0, 0, 1]
                } else {
                    get_addr(&other_para.ip_address)?
                }
            },
        },
        addr_str: match para.addr { // 要监听的地址，默认127.0.0.1
            Some(a) => a,
            None => {
                if other_para.ip_address.is_empty() {
                    "127.0.0.1".to_string()
                } else {
                    other_para.ip_address
                }
            },
        },
        port: match para.port { // 要监听的端口，默认8080
            Some(p) => p,
            None => {
                if other_para.port > 0 {
                    other_para.port
                } else {
                    8080
                }
            },
        },
        engine_key: match para.engine_key { // 搜索引擎的key，去google开启并免费获取，使用google api进行搜索时要用，可以输入密码使用srx的search engine key
            Some(e) => e,
            None => other_para.google_engine_key,
        },
        search_key: match para.search_key { // 搜索api的key，去google开启并免费获取，每天免费100次搜索，使用google api进行搜索时要用，可以输入密码使用srx的search engine key
            Some(s) => s,
            None => other_para.google_search_key,
        },
        #[cfg(feature = "bot")]
        channels: Channel::from_sources(para.channels.as_deref(), other_para.discord)?, // 要连接的机器人，当前只支持discord，需要bot的token和guild-id，多个channel`::`间隔，示例：`-C discord:bot-token:guild-id`
        allowed_path: match para.allowed_path { // allowed path (absolute path (may be not exist), normalized path) for tools, multiple paths separated by commas, default: ./
            Some(w) => get_allowed_path(&w)?,
            None => {
                if other_para.allowed_path.is_empty() {
                    let tmp_path = PathBuf::from("./");
                    let absolute_path = match current_dir() {
                        Ok(c) => c.join(tmp_path),
                        Err(e) => return Err(MyError::OtherError{info: format!("get current dir: {}", e)}),
                    };
                    let normalized_path = absolute_path.canonicalize().unwrap();
                    vec![(absolute_path, normalized_path)]
                } else {
                    get_allowed_path(&other_para.allowed_path)?
                }
            },
        },
        allowed_ip: match allowed_ip { // allowed ip, 默认 None 表示不限制，可指定自己电脑的ip，只允许自己使用
            Some(ips) => {
                let mut valid_ips = Vec::new();
                for ip in ips {
                    if ip.trim().parse::<IpAddr>().is_ok() {
                        valid_ips.push(ip);
                    } else{

                    }
                }
                Some(valid_ips)
            },
            None => None,
        },
        prompt: if other_para.prompt.len() == 0 {
            create_prompt() // 参数文件没指定prompt，则使用默认prompt，使用索引获取
        } else {
            other_para.prompt
        },
        graph: match para.graph { // 图文件，默认在指定输出路径下搜索最新的“时间戳.graph”，指定的文件不存在或没有搜索到则创建空图结构，每次使用`ctrl-c`停止服务时程序会自动保存图文件
            Some(g) => g,
            None => "".to_string(),
        },
        maxage: match para.maxage { // cookie过期时间，默认1DAY，支持的单位：SECOND、MINUTE、HOUR、DAY、WEEK，不区分大小写
            Some(m) => get_maxage(&m)?,
            None => {
                if !other_para.maxage.is_empty() {
                    get_maxage(&other_para.maxage)?
                } else {
                    Duration::DAY
                }
            },
        },
        share: para.share, // 用户A将自己的uuid-a分享给用户B，用户B将自己的uuid-b与uuid-a建立间接关系（用户B在uuid-b页面左侧“uuid”中输入uuid-a），如果使用该参数，此时用户A可以看到用户B的uuid-b，如果不使用该参数，则用户A看不到用户B的uuid-b，即使用该参数则间接关系是双向的（互相可以看到建立间接关系的uuid-a和uuid-b），不使用该参数则间接关系是单向的（用户B可以看到uuid-a但用户A看不到uuid-b）
        english, // 是否展示英文界面，不指定则展示中文界面
        approval_all: para.approval_all, // approval to call all tools without pop-up prompts
        #[cfg(feature = "code-completion")]
        shortcut_key: para.shortcut_key, // 开启快捷键代码自动补全，可在任意编辑器调用，支持3种模式：1. 连按3次`Ctrl`键（Windows和Linux）或`Command`键（macOS），补全选中的代码，2. 连按4次左侧`Shift`键，修复选中的代码，3. 连按4次右侧`Shift`键，补全选中的shell命令或写出描述内容对应的shell命令
        #[cfg(any(feature = "asr", feature = "asr-cuda", feature = "asr-metal"))]
        asr_dir: { // Qwen3-ASR model dir: config.json, merges.txt, model.safetensors, tokenizer_config.json, vocab.json
            let tmp_path = Path::new(&para.asr_dir);
            if !(tmp_path.exists() && tmp_path.is_dir()) {
                return Err(MyError::DirNotExistError{dir: para.asr_dir})
            }
            para.asr_dir.replace("\\", "/").trim_end_matches('/').to_string() + "/"
        },
        #[cfg(any(feature = "tts", feature = "tts-cuda", feature = "tts-metal"))]
        tts_dir: { // Omni voice TTS model dir: config.json, tokenizer_config.json, model.safetensors, audio_tokenizer/config.json, audio_tokenizer/model.safetensors
            let tmp_path = Path::new(&para.tts_dir);
            if !(tmp_path.exists() && tmp_path.is_dir()) {
                return Err(MyError::DirNotExistError{dir: para.tts_dir})
            }
            para.tts_dir.replace("\\", "/").trim_end_matches('/').to_string()
        },
        #[cfg(any(feature = "tts", feature = "tts-cuda", feature = "tts-metal"))]
        ref_audio: match para.ref_audio { // omni tts语音克隆所需的参考音频文件
            Some(r) => {
                let tmp_path = PathBuf::from(&r);
                if !(tmp_path.exists() && tmp_path.is_file()) {
                    let safetensors_path = tmp_path.with_extension("safetensors");
                    let json_path = tmp_path.with_extension("json");
                    if !(safetensors_path.exists() && json_path.exists()) {
                        return Err(MyError::FileNotExistError{file: r})
                    }
                }
                Some(tmp_path)
            },
            None => None,
        },
        #[cfg(any(feature = "tts", feature = "tts-cuda", feature = "tts-metal", feature = "asr", feature = "asr-cuda", feature = "asr-metal"))]
        role: match para.role {
            Some(r) => r,
            None => "日常聊天助手".to_string(),
        },
        #[cfg(any(feature = "asr", feature = "asr-cuda", feature = "asr-metal"))]
        wake_words: match para.wake_words { // 语音asr唤醒词
            Some(w) => w.split(",").map(|s| s.to_string()).collect(),
            None => vec!["你好".to_string(), "嘿".to_string(), "hello".to_string()],
        },
        #[cfg(any(feature = "asr", feature = "asr-cuda", feature = "asr-metal"))]
        stop_words: match para.stop_words { // 语音asr结束词
            Some(w) => w.split(",").map(|s| s.to_string()).collect(),
            None => vec!["结束".to_string(), "停".to_string(), "stop".to_string()],
        },
        outpath: outpath.clone(), // 输出结果路径，不存在则创建，已存在则删除其中的空uuid文件夹，默认./chat-log，不需要加上`/`或`\`后缀（加上了会自动去除），保存chat记录、生成的图片、音频等
        tools: Tools::new(other_para.external_tools, english)?, // all tools
        mcp_servers: McpServers::new(other_para.mcp_stdio_servers, other_para.mcp_http_servers, english), // mcp servers
        skills: {
            let skills_path = match para.skills {
                Some(s) => Some(PathBuf::from(&s)),
                None => if let Some(s) = other_para.skills_path {
                    Some(PathBuf::from(&s))
                } else {
                    None
                },
            };
            if let Some(p) = skills_path {
                let skill_manager = SkillManager::from_skills_dir(p.clone());
                let (available, unavailable, html) = if p.exists() && p.is_dir() {
                    let (available, unavailable) = skill_manager.discover_skills();
                    let html = skill_manager.html_dropdown(&available, &unavailable, english);
                    (available, unavailable, html)
                } else {
                    (Vec::new(), Vec::new(), String::new())
                };
                Skills{skill_manager, available, unavailable, html}
            } else {
                Skills{
                    skill_manager: SkillManager::from_skills_dir(PathBuf::from("./skills")),
                    available: Vec::new(),
                    unavailable: Vec::new(),
                    html: String::new(),
                }
            }
        },
        bgc: match para.bgc { // 页面背景色
            Some(b) => get_bg_color(&b),
            None => if other_para.bgc.is_empty() {
                get_bg_color("1")
            } else {
                get_bg_color(&other_para.bgc)
            },
        },
        memory_dir: match para.memory_dir { // memory.json 存储路径，默认存储在-o指定的输出路径下
            Some(m) => get_outpath(&m),
            None => if let Some(m) = other_para.memory_path {
                get_outpath(&m)
            } else {
                outpath
            },
        },
        systemone: if para.systemone.is_none() {
            other_para.systemone
        } else {
            para.systemone
        },
        threshold: match para.threshold {
            Some(t) => t,
            None => match other_para.threshold {
                Some(t) => t,
                None => 0.5,
            }
        },
        time: Local::now().naive_local(),
        deepseek_search_api_key,
        gpt_image_api_key,
        #[cfg(feature = "bark")]
        bark_url: normalize_bark_url(para.bark.or(other_para.bark))?,
    };
    // 输出路径不存在则创建，已存在则删除其中的空uuid文件夹
    let tmp_outpath = Path::new(&out.outpath);
    if !(tmp_outpath.exists() && tmp_outpath.is_dir()) { // 指定输出路径不存在则创建
        if let Err(err) = create_dir_all(&tmp_outpath) {
            return Err(MyError::CreateDirAllError{dir_name: out.outpath, error: err})
        }
    } else { // 遍历指定输出路径下每个文件夹，如果是空，或仅含有`prompt.txt`一个文件，则删除
        remove_no_log_folder(tmp_outpath, &out.outpath);
    }
    Ok(out)
}

/// 解析开启服务的ip地址
fn get_addr(addr: &str) -> Result<[u8;4], MyError> {
    let tmp_addr_vec: Vec<&str> = addr.split(".").collect();
    if tmp_addr_vec.len() == 4 { // 必须是“.”间隔的4位数，格式为`x.x.x.x`，例如：127.0.0.1
        let mut tmp_addr: [u8; 4] = [0; 4];
        for (i, num) in tmp_addr_vec.iter().enumerate() { // 遍历每位数，转为u8
            match num.parse::<u8>() {
                Ok(n) => tmp_addr[i] = n,
                Err(e) => return Err(MyError::ParseStringError{from: num.to_string(), to: "u8".to_string(), error: e}),
            }
        }
        Ok(tmp_addr)
    } else {
        return Err(MyError::ParaError{para: format!("-a ip address must be x.x.x.x format, not {}", addr)})
    }
}

/// 解析uuid过期时间
fn get_maxage(m: &str) -> Result<Duration, MyError> {
    match m.to_lowercase() {
        s if s.ends_with("second") => {
            let n = s.strip_suffix("second").unwrap();
            if n.is_empty() {
                Ok(Duration::SECOND)
            } else {
                match n.parse::<i64>() {
                    Ok(num) => Ok(Duration::seconds(num)),
                    Err(e) => return Err(MyError::ParaError{para: format!("-m {}: {:?}", m, e)}),
                }
            }
        },
        s if s.ends_with("minute") => {
            let n = s.strip_suffix("minute").unwrap();
            if n.is_empty() {
                Ok(Duration::MINUTE)
            } else {
                match n.parse::<i64>() {
                    Ok(num) => Ok(Duration::minutes(num)),
                    Err(e) => return Err(MyError::ParaError{para: format!("-m {}: {:?}", m, e)}),
                }
            }
        },
        s if s.ends_with("hour") => {
            let n = s.strip_suffix("hour").unwrap();
            if n.is_empty() {
                Ok(Duration::HOUR)
            } else {
                match n.parse::<i64>() {
                    Ok(num) => Ok(Duration::hours(num)),
                    Err(e) => return Err(MyError::ParaError{para: format!("-m {}: {:?}", m, e)}),
                }
            }
        },
        s if s.ends_with("day") => {
            let n = s.strip_suffix("day").unwrap();
            if n.is_empty() {
                Ok(Duration::DAY)
            } else {
                match n.parse::<i64>() {
                    Ok(num) => Ok(Duration::days(num)),
                    Err(e) => return Err(MyError::ParaError{para: format!("-m {}: {:?}", m, e)}),
                }
            }
        },
        s if s.ends_with("week") => {
            let n = s.strip_suffix("week").unwrap();
            if n.is_empty() {
                Ok(Duration::WEEK)
            } else {
                match n.parse::<i64>() {
                    Ok(num) => Ok(Duration::weeks(num)),
                    Err(e) => return Err(MyError::ParaError{para: format!("-m {}: {:?}", m, e)}),
                }
            }
        },
        _ => return Err(MyError::ParaError{para: format!("-m only support SECOND, MINUTE, HOUR, DAY, WEEK, not {}", m)}),
    }
}

/// 归一化 bark url
/// 支持2种写法：
/// 1. 完整 url，例如 `https://api.day.app/xxxxxxxx`，缺少结尾的 `/` 会自动补上
/// 2. 仅 device key，例如 `xxxxxxxx` → `https://api.day.app/xxxxxxxx/`
/// 未指定（或为空）返回空字符串，此时调用 bark 工具会提示未配置
#[cfg(feature = "bark")]
fn normalize_bark_url(raw: Option<String>) -> Result<String, MyError> {
    let raw = match raw {
        Some(r) => r.trim().to_string(),
        None => return Ok(String::new()),
    };
    if raw.is_empty() {
        return Ok(String::new())
    }
    if raw.chars().any(|c| c.is_whitespace()) {
        return Err(MyError::ParaError{para: "-B/--bark must not contain whitespace".to_string()})
    }
    let mut url = if raw.starts_with("http://") || raw.starts_with("https://") {
        raw
    } else {
        format!("https://api.day.app/{}/", raw)
    };
    if !url.ends_with('/') {
        url.push('/');
    }
    url::Url::parse(&url).map_err(|e| MyError::UrlParseError{error: e})?;
    Ok(url)
}

/// get allowed path
pub fn get_allowed_path(p: &str) -> Result<Vec<(PathBuf, PathBuf)>, MyError> {
    let mut allowed_path: Vec<(PathBuf, PathBuf)> = Vec::new();
    for i in p.split(",") {
        let tmp_path = Path::new(&i);
        let absolute_path = check_path(tmp_path, true)?;
        let normalized_path = normalize_path(&absolute_path);
        allowed_path.push((absolute_path, normalized_path));
    }
    Ok(allowed_path)
}

/// 检查指定字符串是否是hex颜色，例如：#F5F5DC、#fff、#000
fn is_valid_hex_color(color: &str) -> bool {
    // 必须不为空，且以`#`开头
    if color.is_empty() || !color.starts_with('#') {
        return false
    }

    // 获取`#`之后的部分
    let hex_part = &color[1..];
    let len = hex_part.len();

    // 支持 3、6、8 位十六进制
    if len != 3 && len != 6 && len != 8 {
        return false
    }

    // 验证每个字符是否为十六进制字符
    hex_part.chars().all(|c| c.is_ascii_hexdigit())
}

/// 获取页面背景色
fn get_bg_color(c: &str) -> String {
    match c.as_ref() {
        "2" => "--background-color: #F5F5DC;".to_string(),
        "3" => "--background-color: #FFFFE0;".to_string(),
        "4" => "--background-color: #E6E6FA;".to_string(),
        _ => if is_valid_hex_color(c) {
            format!("--background-color: {};", c)
        } else {
            "".to_string() // 默认是`style.css`中当前的颜色，不需要替换
        },
    }
}

/// 去除输出路径的后缀“/”或“\”
fn get_outpath(o: &str) -> String {
    if o.ends_with("/") {
        o.strip_suffix("/").unwrap().to_string()
    } else if o.ends_with("\\") {
        o.strip_suffix("\\").unwrap().to_string()
    } else {
        o.to_string()
    }
}

/// 删除输出路径下不含有chat记录的uuid文件夹
fn remove_no_log_folder(p: &Path, outpath: &str) {
    let mut rm_it: bool;
    match p.read_dir() { // 读取指定输出路径
        Ok(uuid_dirs) => {
            for i in uuid_dirs { // 遍历指定输出路径下每项
                if let Ok(entry) = i {
                    let uuid_path = entry.path();
                    if uuid_path.is_dir() && !uuid_path.file_name().unwrap().to_str().unwrap().starts_with("audio_") { // 判断是否是文件夹
                        if let Ok(j) = uuid_path.read_dir() { // 读取该文件夹
                            /*
                            if j.next().is_none() { // 如果是空文件夹则删除
                                if let Err(e) = remove_dir(&uuid_path) {
                                    println!("{}", MyError::RemoveDirError{dir: uuid_path.to_str().unwrap().to_string(), error: e}); // 这里不要用`{:?}`，会打印结构体而不是打印指定的错误信息
                                }
                            }
                            */
                            /*
                            let rm_it = match j.next() {
                                Some(f) => {
                                    if let Ok(ff) = f {
                                        if let Some(ff_str) = ff.path().file_name().unwrap().to_str() {
                                            if ff_str == "prompt.txt" { // 该uuid路径下第一项是`prompt.txt`，说明没有chat记录
                                                true
                                            } else {
                                                false
                                            }
                                        } else {
                                            false
                                        }
                                    } else {
                                        false
                                    }
                                },
                                None => true, // 空文件夹
                            };
                            */
                            rm_it = true;
                            for file in j {
                                if let Ok(ff) = file {
                                    if let Some(ff_str) = ff.path().file_name().unwrap().to_str() {
                                        if file_name_timestamp_txt_html(ff_str) { // 是否是chat记录文件，例如：`2025-01-19_15-21-56.html`或`2025-01-19_15-21-56.log`
                                            rm_it = false;
                                            break
                                        }
                                    }
                                }
                            }
                            if rm_it { // 删除该uuid文件夹
                                if let Err(e) = remove_dir_all(&uuid_path) {
                                    println!("{}", MyError::RemoveDirError{dir: uuid_path.to_str().unwrap().to_string(), error: e}); // 这里不要用`{:?}`，会打印结构体而不是打印指定的错误信息
                                }
                            }
                        }
                    }
                }
            }
        },
        Err(e) => {
            println!("{}", MyError::ReadDirError{dir: outpath.to_string(), error: e}); // 这里不要用`{:?}`，会打印结构体而不是打印指定的错误信息
        },
    }
}

/// 检查文件名是否是`年-月-日_时-分-秒`时间戳，且是txt或html格式
/// 例如：`2025-01-19_15-21-56.html`或`2025-01-19_15-21-56.log`
fn file_name_timestamp_txt_html(name: &str) -> bool {
    let time_str: Vec<&str> = name.split('.').collect(); // 获取文件名以“.”分隔的切片
    if time_str.len() == 2 {
        match NaiveDateTime::parse_from_str(&time_str[0], "%Y-%m-%d_%H-%M-%S") {
            Ok(_) => true,
            Err(_) => false,
        }
    } else {
        false
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Model {
    pub name:        String, // 模型名称，例如："deepseek"
    pub pricing:     String, // 价格，例如："(in: 0.002/k, out: 0.008/k)"
    pub discription: String, // 模型描述信息，例如："全面升级为 DeepSeek-V3"
    pub group:       String, // 模型分组，例如："DeepSeek"，将相同组的模型相邻放置，下拉时会按照组分开
    pub is_default:  bool,   // 是否将该模型作为默认模型
    pub is_cot:      bool,   // 是否是思维链模型
}

#[derive(Clone, Debug, Deserialize)]
pub struct Config {
    pub provider: String,     // 模型提供者，例如："deepseek"、"cluade"、"openai"、"gemini"、"myself"
    pub api_key:  String,     // api-key，例如："sk-xxx"
    pub endpoint: String,     // html地址，例如："https://api.deepseek.com/v1"
    pub models:   Vec<Model>, // 所有模型
}

#[derive(Debug, Deserialize)]
struct Prompt {
    name:    String, // prompt名称
    content: String, // prompt内容
}

#[derive(Deserialize)]
struct Para {
    ip_address:        String,                  // 要监听的地址，默认127.0.0.1
    port:              u16,                     // 要监听的端口，默认8080
    #[cfg(feature = "bot")]
    #[serde(default)]
    discord: Option<crate::channel::DiscordConfig>,
    #[cfg(feature = "bark")]
    #[serde(default)]
    bark: Option<String>,
    google_engine_key: String,                  // 搜索引擎的key，去google开启并免费获取，使用google api进行搜索时要用，可以输入密码使用srx的search engine key
    google_search_key: String,                  // 搜索api的key，去google开启并免费获取，每天免费100次搜索，使用google api进行搜索时要用，可以输入密码使用srx的search engine key
    allowed_path:      String,                  // allowed path for tools, multiple paths separated by commas, default: ./
    #[serde(default, skip_serializing_if = "Option::is_none")]
    allowed_ip:        Option<Vec<String>>,     // allowed ip, 默认 None 表示不限制，可指定自己电脑的ip，只允许自己使用
    maxage:            String,                  // cookie过期时间，默认1DAY，支持的单位：SECOND、MINUTE、HOUR、DAY、WEEK
    show_english:      bool,                    // true展示英文界面，false展示中文界面
    #[serde(default, skip_serializing_if = "Option::is_none")]
    skills_path:       Option<String>,          // skills路径
    #[serde(default, skip_serializing_if = "Option::is_none")]
    memory_path:       Option<String>,          // memory路径
    #[serde(default, skip_serializing_if = "Option::is_none")]
    systemone:         Option<String>,          // system one url
    #[serde(default, skip_serializing_if = "Option::is_none")]
    threshold:         Option<f64>,             // system one 阈值，默认0.5，最大概率的选项小于该阈值则舍弃
    bgc:               String,                  // 页面背景色
    outpath:           String,                  // 问答结果输出路径
    model_config:      Vec<Config>,             // 模型参数
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    prompts:           Vec<Prompt>,             // prompt
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    external_tools:    Vec<SingleExternalTool>, // external tools
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    mcp_stdio_servers: Vec<StdIoServer>,        // mcp stdio servers
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    mcp_http_servers:  Vec<HttpServer>,         // mcp http servers
}

//#[derive(Deserialize)]
struct OtherPara {
    ip_address:        String,                      // 要监听的地址，默认127.0.0.1
    port:              u16,                         // 要监听的端口，默认8080
    #[cfg(feature = "bot")]
    discord: Option<crate::channel::DiscordConfig>,
    #[cfg(feature = "bark")]
    bark: Option<String>,
    google_engine_key: String,                      // 搜索引擎的key，去google开启并免费获取，使用google api进行搜索时要用，可以输入密码使用srx的search engine key
    google_search_key: String,                      // 搜索api的key，去google开启并免费获取，每天免费100次搜索，使用google api进行搜索时要用，可以输入密码使用srx的search engine key
    allowed_path:      String,                      // allowed path for tools, multiple paths separated by commas, default: ./
    allowed_ip:        Option<Vec<String>>,         // allowed ip, 默认 None 表示不限制，可指定自己电脑的ip，只允许自己使用
    maxage:            String,                      // cookie过期时间，默认1DAY，支持的单位：SECOND、MINUTE、HOUR、DAY、WEEK
    show_english:      bool,                        // true展示英文界面，false展示中文界面
    skills_path:       Option<String>,              // skills路径
    memory_path:       Option<String>,              // memory路径
    systemone:         Option<String>,              // system one url
    threshold:         Option<f64>,                 // system one 阈值，默认0.5，最大概率的选项小于该阈值则舍弃
    bgc:               String,                      // 页面背景色
    outpath:           String,                      // 问答结果输出路径
    prompt:            HashMap<usize, [String; 2]>, // key: 序号，value: [prompt名称, prompt内容]
    external_tools:    ExternalTools,               // external tools
    mcp_stdio_servers: StdIoServers,                // mcp stdio servers
    mcp_http_servers:  HttpServers,                 // mcp http servers
}

/// 支持的所有api
#[derive(Clone, Debug)]
pub struct Api {
    pub config:          HashMap<String, Config>,                // key: 模型提供者，value: 参数文件中该模型提供者的所有模型
    pub models:          HashMap<usize, (String, String, bool)>, // key: 模型序号，value: (模型提供者, 模型名称, 是否支持深度思考)
    pub default:         usize,                                  // 默认模型的序号，序号与参数文件模型顺序一致
    pub pulldown_prompt: String,                                 // 给html使用的prompt下拉选项字符串，用于创建页面
    pub pulldown_model:  String,                                 // 给html使用的模型下拉选项字符串，用于创建页面
}

/// 实现Api的方法
impl Api {
    /// 初始化模型参数
    async fn new(config_file: Option<String>) -> Result<(Self, OtherPara), MyError> {
        // 获取参数文件，先在当前路径下检查是否有config.txt，如果没有，再去程序所在路径下检查是否有config.txt，还没有则在当前路径下生成一个模板config.txt，供用户修改
        let config_file = match config_file {
            Some(c) => PathBuf::from(c),
            None => { // 没有指定参数文件
                let tmp_config = Path::new("config.txt");
                if !(tmp_config.exists() && tmp_config.is_file()) { // 当前路径下没有config.txt
                    let cfg = match current_exe() { // 检查程序所在路径下是否有config.txt
                        Ok(exe_path) => {
                            let cfg_path = exe_path.with_file_name("config.txt"); // 将路径的程序名替换为config.txt
                            if cfg_path.exists() && cfg_path.is_file() {
                                Some(cfg_path)
                            } else {
                                None
                            }
                        }
                        Err(_) => None,
                    };
                    match cfg {
                        Some(c) => c,
                        None => { // 在当前路径下生成一个示例模板，用户基于此进行修改
                            if let Err(e) = write("config.txt", include_str!("../../config_template.txt")) {
                                return Err(MyError::WriteFileError{file: "./config.txt".to_string(), error: e})
                            }
                            return Err(MyError::ParaError{para: "The config.txt is missing, please revise the generated config.txt".to_string()})
                        },
                    }
                } else { // 当前路径下有config.txt，则使用该参数文件
                    PathBuf::from("config.txt")
                }
            },
        };
        let all_para: Para = match from_str(&read_to_string(config_file)?) {
            Ok(p) => p,
            Err(e) => return Err(MyError::ParaError{para: format!("parse config file error, {:?}", e)}),
        };
        let mut config: HashMap<String, Config> = HashMap::new();
        let mut models: HashMap<usize, (String, String, bool)> = HashMap::new();
        let mut pulldown_model: String = "".to_string(); // 给html使用的模型下拉选项字符串，用于创建页面
        let mut pulldown_model_group = "".to_string(); // 模型的分组
        let mut default: usize = 0; // 默认模型的序号，第1个模型序号是1，不是0，如果参数文件中没有指定默认模型，则将第1个模型作为默认模型
        let mut default_name = "".to_string(); // 默认模型的名称，指定了多个默认模型时打印报错用
        let mut idx: usize = 0; // 模型索引序号
        for c in all_para.model_config {
            if config.contains_key(&c.provider) {
                return Err(MyError::ParaError{para: format!("The config file must not contain duplicate providers: {}", c.provider)})
            }
            config.insert(c.provider.clone(), c.clone());
            for m in c.models {
                idx += 1;
                models.insert(idx, (c.provider.clone(), m.name.clone(), m.is_cot));
                if m.group != pulldown_model_group {
                    //pulldown_model += &format!("                <option disabled>---{} {}---</option>\n", c.provider, m.group); // 显示`---模型提供者 分组---`
                    pulldown_model += &format!("                <optgroup label='{} {}'>\n", c.provider, m.group); // 显示`---模型提供者 分组---`
                    pulldown_model_group = m.group.clone();
                }
                pulldown_model += &format!(
                    "                    <option value='{}'{}{}>{}{}</option>\n",
                    idx,
                    if m.is_default {
                        " selected"
                    } else {
                        ""
                    },
                    match m.discription.is_empty() {
                        true => "".to_string(),
                        false => format!(" title='{}'", m.discription),
                    },
                    m.name,
                    match m.pricing.is_empty() {
                        true => "".to_string(),
                        false => format!(" {}", m.pricing),
                    },
                );
                if m.is_default {
                    if default == 0 {
                        default = idx;
                        default_name = m.name.clone();
                    } else {
                        return Err(MyError::ParaError{para: format!("The default model permits only one, however, both {} and {} were detected.", default_name, m.name)})
                    }
                }
            }
        }
        pulldown_model += "                </optgroup>\n";
        if default == 0 { // 参数文件没有指定默认模型
            default = 1; // 使用参数文件中第一个模型作为默认模型
        }
        // 这里i要加1，即参数文件第一个prompt是1，因为内置“保持当前对话”是-1，“无prompt”是0
        let pulldown_prompt = all_para.prompts.iter().enumerate().fold("".to_string(), |acc, (i, p)| format!("{}                <option value='{}'>{}</option>\n", acc, i+1, p.name));
        let prompt: HashMap<usize, [String; 2]> = all_para.prompts.into_iter().enumerate().map(|(i, p)| (i+1, [p.name, p.content])).collect();
        // get mcp servers
        /*
        let mcp_stdio_servers = {
            let handle = thread::spawn(|| {
                let rt = tokio::runtime::Runtime::new().unwrap();
                rt.block_on(async {
                    StdIoServers::new(all_para.mcp_stdio_servers).await
                })
            });
            handle.join().unwrap()
        }?;
        */
        let mcp_stdio_servers = StdIoServers::new(all_para.mcp_stdio_servers).await?;
        let mcp_http_servers = HttpServers::new(all_para.mcp_http_servers).await?;
        Ok(
            (
                Api {
                    config,          // key: 模型提供者，value: 参数文件中该模型提供者的所有模型
                    models,          // key: 模型序号，value: (模型提供者, 模型名称, 是否支持深度思考)
                    default,         // 默认模型的序号，序号与参数文件模型顺序一致
                    pulldown_prompt, // 给html使用的prompt下拉选项字符串，用于创建页面
                    pulldown_model,  // 给html使用的模型下拉选项字符串，用于创建页面
                },
                OtherPara {
                    ip_address:        all_para.ip_address,                         // 要监听的地址，默认127.0.0.1
                    port:              all_para.port,                               // 要监听的端口，默认8080
                    #[cfg(feature = "bot")]
                    discord: all_para.discord,
                    #[cfg(feature = "bark")]
                    bark: all_para.bark,
                    google_engine_key: all_para.google_engine_key,                  // 搜索引擎的key，去google开启并免费获取，使用google api进行搜索时要用，可以输入密码使用srx的search engine key
                    google_search_key: all_para.google_search_key,                  // 搜索api的key，去google开启并免费获取，每天免费100次搜索，使用google api进行搜索时要用，可以输入密码使用srx的search engine key
                    allowed_path:      all_para.allowed_path,                       // allowed path for tools, multiple paths separated by commas, default: ./
                    allowed_ip:        all_para.allowed_ip,                         // allowed ip, 默认 None 表示不限制，可指定自己电脑的ip，只允许自己使用
                    skills_path:       all_para.skills_path,                        // skills路径
                    memory_path:       all_para.memory_path,                        // memory路径
                    systemone:         all_para.systemone,                          // system one url
                    threshold:         all_para.threshold,                          // system one 阈值，默认0.7，最大概率的选项小于该阈值则舍弃
                    bgc:               all_para.bgc,                                // 页面背景色
                    outpath:           all_para.outpath,                            // 问答结果输出路径
                    maxage:            all_para.maxage,                             // cookie过期时间，默认1DAY，支持的单位：SECOND、MINUTE、HOUR、DAY、WEEK
                    show_english:      all_para.show_english,                       // true展示英文界面，false展示中文界面
                    prompt,                                                         // key: 序号，value: (prompt名称, prompt内容)
                    external_tools:    ExternalTools::new(all_para.external_tools), // external tools
                    mcp_stdio_servers,                                              // mcp stdio servers
                    mcp_http_servers,                                               // mcp http servers
                },
            )
        )
    }

    /// 根据模型usize序号获取模型，返回(api_key, endpoint, 模型名称, 是否支持深度思考)
    pub fn get_model_by_usize(&self, num: usize) -> Result<(String, String, String, bool), MyError> {
        match self.models.get(&num) {
            Some(value) => {
                let tmp_config = self.config.get(&value.0).unwrap();
                Ok((tmp_config.api_key.clone(), tmp_config.endpoint.clone(), value.1.clone(), value.2))
            },
            None => Err(MyError::ParaError{para: format!("no such model: {}", num)}),
        }
    }

    /// 根据指定模型字符串序号，获取模型，返回(api_key, endpoint, 模型名称, 是否支持深度思考)
    pub fn get_model_by_str(&self, n: &str) -> Result<(String, String, String, bool), MyError> {
        let num = n.parse::<usize>().map_err(|e| MyError::ParseStringError{from: n.to_string(), to: "usize".to_string(), error: e})?;
        self.get_model_by_usize(num)
    }

    /// 获取默认模型，返回(api_key, endpoint, 模型名称, 是否支持深度思考)
    pub fn get_default_model(&self) -> Result<(String, String, String, bool), MyError> {
        self.get_model_by_usize(self.default)
    }

    /// 根据指定模型名称字符串，获取模型，返回(api_key, endpoint, 模型名称, 是否支持深度思考)
    pub fn get_model_by_name(&self, name: &str) -> Result<(String, String, String, bool), MyError> {
        if let Some(n) = self.models.iter().find(|(_, v)| v.1 == name).map(|(k, _)| *k) {
            self.get_model_by_usize(n)
        } else {
            self.get_default_model()
        }
    }

    /// 获取 embedding 模型
    pub fn get_embedding_modle(&self, modle_name: Option<String>) -> Option<(String, String, String)> {
        let name = modle_name.unwrap_or("embedding".to_string());
        if let Some(n) = self.models.iter().find(|(_, v)| if name == "embedding" {v.1.to_lowercase().contains("embedding")} else {v.1 == name}).map(|(k, _)| *k) {
            if let Ok(modle_info) = self.get_model_by_usize(n) { // (api_key, endpoint, 模型名称, 是否支持深度思考)
                Some((modle_info.0, modle_info.1, modle_info.2))
            } else {
                None
            }
        } else {
            None
        }
    }

    /// 获取 deepseek 的 api key
    fn get_deepseek_api_key(&self) -> String {
        let mut api_key = String::new();
        for i in ["深度求索", "deepseek", "DeepSeek"] {
            if let Some(c) = &self.config.get(i) {
                api_key = c.api_key.clone();
                break
            }
        }
        api_key
    }

    /// 获取 gpt image 的 (api key, base url, model name)
    fn get_gpt_image_api_key(&self) -> Option<(String, String, String)> {
        let mut url_key = None;
        'outer: for i in ["OpenAI-geneseeq", "openai", "OpenAI"] {
            if let Some(c) = &self.config.get(i) {
                for j in &c.models {
                    if j.name.starts_with("gpt-image-2.5") {
                        url_key = Some((c.api_key.clone(), c.endpoint.clone(), j.name.clone()));
                        break 'outer;
                    }
                }
            }
        }
        url_key
    }
}
