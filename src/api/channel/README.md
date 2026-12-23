# Chatsong 手机私信

只响应一个 Discord 账户给 Bot 发的私信。默认自动跟随本机网页正在使用的对话，无需输入 UUID 或先发私信。电脑端每次提问都会更新绑定。只有本轮实际产生工具调用记录并成功完成时，Bot 才主动私信最终文本。收到后直接发文字追问。网页不会自动跳转，刷新同一 UUID 可重读问答和工具记录。手机只发文本，不转发工具消息、图片、语音、审批内容或流式片段。

## 先接入网页事件

按当前网页代码选择一个补丁。两个补丁都在 `src/api/channel` 下，请在 Chatsong 根目录操作。先执行对应的 `git apply --check`，检查成功再执行 `git apply`。应用后重新编译并重启服务。

- 若 `chat.rs` 和 `index.rs` 已有 `desktop_selected`，但 `chat.rs` 缺少 `DesktopTurn::begin` 和 `turn.finish()`，使用恢复补丁。它只改 `src/api/handlers/chat.rs`。

```powershell
git apply --check src/api/channel/restore-tool-push.patch
git apply src/api/channel/restore-tool-push.patch
```

- 若还没有接入任何网页事件，使用完整补丁。

```powershell
git apply --check src/api/channel/desktop-events.patch
git apply src/api/channel/desktop-events.patch
```

- 若下表四个入口都在，不需要再应用补丁。仅有 `desktop_selected` 时可以跟随会话，但不会发出回答完成事件。

行号对应应用前的源码。所有调用都有 `#[cfg(feature = "bot")]`，均不等待 Discord 网络请求。

| 文件和位置 | 接入点 |
| --- | --- |
| `src/api/handlers/chat.rs` 第 694 行前 | 在工具和常规问答分支之前共用 `DesktopTurn::begin(addr, &client_para.uuid)`，更新绑定并记录本轮起点。跳过计划与麦克风模式。 |
| 同文件第 713 行后 | 工具分支在 `tool_error.is_ok()` 时调用 `turn.finish()`。只有本轮产生工具调用记录才会推送。普通流式和非流式分支都无需调用 `finish()`。 |
| 同文件第 1044 行后 | 网页新建或切换会话、装载历史后调用 `desktop_selected(addr, &tmp_uuid)`。 |
| `src/api/handlers/index.rs` 第 54 行后 | 网页刷新加载已有 UUID 后调用 `desktop_selected(addr, &uuid)`。 |

## 启动

### 使用现有的 config.txt 配置 Discord 与 Bark

`main-config.patch` 只涉及 `config_template.txt` 和 `src/api/parse_paras.rs`，独立于网页事件补丁。若主配置解析器尚未调用 `Channel::from_sources`，请在项目根目录执行第一条命令，检查成功后再执行第二条。

```bash
git apply --check src/api/channel/main-config.patch
git apply src/api/channel/main-config.patch
```

在已有的 `config.txt` 顶层加入以下字段，例如放在 `port` 后面。已有配置文件不会随模板自动更新。请把示例值替换成实际凭据。仅启用一项时，另一项可以省略或写成 `None`。

```ron
discord: Some((
    token: "BOT_TOKEN",
    // user_id: "123456789012345678",
)),
bark: Some("DEVICE_KEY"),
```

- 省略 `user_id` 时，Bot 启动后自动查询 Discord 应用所有者，团队应用取团队所有者。查询失败时停止启动该 Bot。主配置不读取 Discord 环境变量。
- 若需指定其他授权账户，取消 `user_id` 前的注释，填写该账户的个人用户数字 ID 字符串。显式填写空字符串、零或非数字值会报错。要恢复自动获取，请删除整行 `user_id`。服务器 ID 不能用作私信收件人。
- `bark` 可以是设备密钥，也可以是带密钥的完整地址，如 `Some("https://bark.example/DEVICE_KEY/")`。仍由原来的 Bark 工具发送通知。
- `config_template.txt` 会编入程序，请保留 `discord: None,` 和 `bark: None,`。真实密钥只放在私有的运行配置里。Linux 下建议对运行配置执行 `chmod 600 config.txt`。同账户运行的工具仍可能读取文件。
- 命令行 `-C` 和 `-B` 分别覆盖对应配置。请移除含明文密钥的启动参数，避免出现在进程列表中。旧的独立 JSON 文件入口 `-C discord:@file=...` 已移除。

编译时保留你使用的其他功能选项。下面的命令同时启用 Discord 和 Bark。

```bash
cargo build --release --features bot,bark
./target/release/chatsong -c config.txt
```

### 兼容旧参数

仍支持 `discord:token:guild_id` 和 `discord:@env:guild_id`。前者会在进程参数中显示 Token，后者读取 `CHATSONG_DISCORD_TOKEN`。这些旧入口优先使用 `CHATSONG_DISCORD_USER_ID`，缺省时只认 Discord 应用所有者或团队所有者。指定了无效 ID 则拒绝启动该 Bot。服务器 ID 只用于兼容旧参数，不参与授权。

### 电脑来源和消息范围

默认仅跟随来自 `127.0.0.1` 或 `::1` 的网页请求。若浏览器通过局域网访问，在启动 Chatsong 的终端额外设置 `$env:CHATSONG_DESKTOP_IP = "192.168.1.20"`，替换为服务器实际看到的这台电脑的来源 IP。不要填所有人共享的代理地址。每个已配置的 Bot 都有独立的跟随状态和接收人，请只启用可信的私人 Bot。

默认跟随最后一次向服务端发送新建、切换、刷新或生成请求的桌面会话。仅切换浏览器标签且没有发送请求时，服务端无法识别焦点。刷新、切换只更新 UUID，不重复推送历史。较早标签页的回答晚到时不会覆盖当前对话或推送到另一个会话。关闭无痕模式后需重新选择正常会话。

## 使用

以下都是发给 Bot 的普通私信文本。建议使用 `!`，无需注册 Slash Command。正文若以 `!` 或 `/` 开头，用 `!ask 正文`。

| 目的 | 示例 |
| --- | --- |
| 恢复跟随最近的电脑会话 | `!auto` |
| 保持当前会话，暂不跟随网页切换 | `!pin` |
| 临时指定对话，查看刚完成的回答 | `!bind 12345678-1234-4567-89ab-123456789abc` |
| 查询当前会话和手机参数 | `!current` |
| 查看当前轮最后的文本 | `!last` |
| 追问 | `再解释一下第二点` |
| 创建新 UUID | `!new` |
| 新建并发送问题 | `!new prompt=1 model=1 tools=timestamp -- 今天几号？` |
| 设置后续追问的参数 | `!config tools=group:codebase skill=none effort=high num=p5qa` |
| 关闭工具和技能 | `!config tools=none skill=none` |
| 查看可选项 | `!models`、`!prompts`、`!tools`、`!skills` |
| 显示当前进程中最近 15 个已绑定或新建的会话 | `!list` |
| 切换会话 | `!switch 完整UUID` |
| 开关网页回答推送 | `!notify off`、`!notify on` |
| 停止跟踪当前会话 | `!unbind` |
| 查看命令 | `!help` |

绑定、切换和新建时都使用手机默认配置。网页记录中的历史和已有 Prompt 属于会话，仍然保留。手机不读取网页的模型、工具、技能等选择。手机配置只保存在内存，切换后重置。重启后默认跟随，电脑刷新已有会话即可恢复。自动跟随时，!new 和 !bind 会切换手机目标，下一次网页活动会再次跟随。要一直保持手机目标，请发送 !pin。!unbind 会暂停跟随，!auto 恢复。!notify off 只关闭推送。网页下次提交时仍使用页面自己的参数。

## 自动推送和绑定

| 电脑端本轮情况 | 手机跟随 UUID | 主动发私信 |
| --- | --- | --- |
| 普通或流式回答，没用工具 | 是 | 否 |
| 已经选了工具或 Skill，但模型直接回答 | 是 | 否 |
| 本轮有工具调用记录并产生最终文本 | 是 | 是，每轮一次 |
| 只刷新或切换到已有对话 | 是 | 否 |

每次开始回答先记录 UUID 和当前消息数，完成时只检查新增的 `DataType::CallTool` 记录。以前的工具调用不计入新一轮。推送首段显示分隔线、轮次、会话名和 UUID 前 8 位，长答案后续分段不重复标题。会话名可能由首问自动生成。

手机直接提问和主动查询 `!last` 不受自动推送过滤影响。电脑新对话即使没有调用工具，手机下一条消息也会进入这个新对话。如需继续停留在原会话，先发 `!pin`。用 `!auto` 恢复跟随。

## 参数

`!new` 和 `!config` 接受空格分隔的 `key=value`。有参数的首问放在 ` -- ` 后面。先用查询命令确认实际名称和编号。

| 参数 | 可选值 |
| --- | --- |
| prompt | 仅限新建。0 表示不指定，其他编号看 !prompts |
| model | !models 中的数字，默认是服务端默认模型 |
| tools | none（默认）、all、builtin、external、mcp、group:codebase、group:file_system，或逗号分隔的内置及外部工具名 |
| skill | none（默认）、all、技能名、group:分组目录名 |
| effort | minimal、low（默认）、medium、high、xhigh、max，仅对推理模型设置 |
| num | unlimit（默认）、5qa 等问答轮数、10 等消息数。前缀 p 保留 Prompt，例如 p5qa |
| temp | 0 到 2 或 default |
| topp | 大于 0 且不超过 1，或 default |

## 运行边界

- 同一 Bot 的私信排队执行。电脑端没有跨入口互斥锁，请等一端回答完再从另一端提问。检测到待处理输入、进行中的工具或目标任务时，手机会拒绝追问。无痕会话不允许绑定。
- Web 回答成功写入后，检查本轮是否有工具调用记录，再读取最终 Assistant 文本，排除工具、隐藏消息和无痕记录。通过内存事件发送给 Bot。队列可保留 128 个事件，长时间堵塞或停机不会持久化补发。用 !last 重查。
- 普通回答和流式回答只更新绑定。计划、麦克风、压缩和图片生成不触发自动推送。
- 手机新建对话登记到本机会话列表，不改浏览器 Cookie。网页刷新后选择新会话或输入对应 UUID。空白会话在收到实际回答前可能不会被核心持久化。
- 使用现有 Chatsong 聊天和工具执行函数。网页特有的自动选工具、联网预处理、语音、目标模式等不由手机触发。

## 验证

```powershell
cargo check --features bot
cargo test --features bot --lib channel::
```

1. 启动并确认日志出现“Chatsong Discord 已连接”。手机无需先发消息。
2. 电脑端新建普通会话并向模型提问 hi，不调用工具。手机应无推送。发送 !current 核对新 UUID，!last 仍可查询答案。
3. 手机直接追问，网页按 F5 确认同一会话的新问答。刷新本身不应推送。要取升级之前的旧答案，在对应网页刷新后发送 !last。
4. 在刚才问 hi 的同一对话中实际调用 timestamp，应收到一条带会话短 UUID 的最终回答。下一轮保留工具勾选但让模型直接回答，应无推送。另开对话使用工具，确认新推送有分隔线，且短 UUID 已更新。
5. 若工具回答未收到，先核对上表中的 `begin` 和 `finish` 是否齐全，确认重新编译并重启。再检查本轮是否真的调用了工具、启动参数和来源 IP。若已出现“Discord 已跟随电脑会话”，检查 !notify on、授权账户和私信权限。若出现“Discord 已推送电脑端最终回答”，先看 Bot 私信内是否有消息，再排查手机通知设置。
