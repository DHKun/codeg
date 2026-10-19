# 功能对齐清单

原生端要对齐的全部功能，以及每项的进度。之后所有工作以这张表为准，做完一块就改这里的状态。

- 核对基准：提交 `fe9fa637`（v0.33.0），2026-10-07。
- 后端接口的完整对照在 [`PARITY_API.md`](PARITY_API.md)，由 `docs/native/tools/api_map.py` 生成，合并上游后重跑。本表「后端接口」一列只写代表性的命令和它在附录里的分节名。
- 「前端参照」是 `src/` 下的路径，省略了 `src/components/` 前缀。那里的代码和 vitest 测试是行为规格。
- 状态取值：`未开始`、`进行中`、`完成`、`有差距`（做了但与原版不一致，差距写在备注里）、`暂不做`、`不做`。

## 接口面概况

| 项目 | 数量 |
|---|---|
| `api.ts` 导出函数 | 468 |
| 它们调用到的不同后端命令 | 452 |
| 原生端可直接调用（有 `_core`，或命令函数本身不依赖 Tauri） | 430 |
| 逻辑在 web handler 里，需要逐个看怎么复用 | 15（备份 9 个、运行中反馈 1 个、内嵌 web 服务 5 个，后者暂不做） |
| 只有桌面壳版本，原生端要自己实现 | 5（远程工作区上传 4 个，暂不做；备份导出 1 个） |
| `api.ts` 之外还有的 Tauri 命令 | 142，其中 50 个只有桌面壳版本（内置浏览器 40 个） |
| 事件通道 | 79 个 |

结论：对话、会话、Git、文件、终端、设置这些主体功能的后端接口都能不经 Tauri 直接调用。真正要原生端自己重做的后端相关部分集中在三处：内置浏览器（40 个命令直接操作 WebKitGTK）、窗口管理、文件对话框。

## 事件怎么到界面

已核实，不需要给 `EventEmitter` 加新变体，用现成的 `WebOnly { broadcaster, bus }` 即可：

| 事件类别 | 核心里的出口 | 原生端怎么接 |
|---|---|---|
| ACP 流式事件（消息增量、工具调用、权限请求等） | 每个连接自己的 `ConnectionEventStream`（`acp/event_stream.rs`），事件带序号，`SessionState::recent_events_after` 可补发错过的部分，配合会话快照做到「先取快照再订阅」；另有全进程的 `InternalEventBus`。都是带类型的 `Arc<EventEnvelope>`，不经 JSON | 打开会话时走快照加订阅。高频增量在进界面线程之前合并 |
| 其余旁路事件（`conversation://changed`、`folder://changed`、`tabs://changed`、`terminal://output/{id}` 等 79 个通道里的大多数） | `WebEventBroadcaster::subscribe()`，载荷是 `Arc<serde_json::Value>` | 订阅后按通道名分发。载荷类型在核心里只实现了 `Serialize`，原生端要么按 JSON 读，要么给这些类型补 `Deserialize`（属于核心改动，届时记入 `CORE_PATCHES.md`） |

注意：`WebEventBroadcaster::send` 在没有订阅者时直接丢弃，所以原生端必须在启动后台任务之前先订阅。

## 桌面壳要负责的事

`src-tauri/src/lib.rs` 的 `tauri_app` 模块做的事，原生端要逐项接手。

| # | 现在由谁做 | 职责 | 原生端的做法 | 状态 |
|---|---|---|---|---|
| S1 | `fix-path-env` | 抓登录 shell 的环境变量 | 自己实现：清理环境、超时、防重入标记、失败回退（故障一） | 完成。`native/src/guard.rs`，结果在登录会话内缓存 |
| S2 | `tauri-plugin-single-instance` | 单实例，第二次启动把参数转给已运行的实例 | Unix socket 或 D-Bus 名字 | 完成。`native/src/instance.rs`，`flock` 加 Unix socket |
| S3 | `tauri-plugin-deep-link` | `codeg://` 深链接，逻辑在 `deep_link.rs` | `.desktop` 的 `x-scheme-handler`，参数走 S2 转交 | 完成。`docs/url-scheme.md` 里的几种形式都认（按编号、按 agent 自己的会话 id、`workspace?…`、`open`），解析和查找用的是核心自己的函数；冷启动和已在运行两种情况都行。`install.sh` 写桌面入口并把 `codeg://` 的默认处理程序指过来 |
| S4 | `tauri-plugin-window-state` | 记住窗口大小、位置、最大化 | 自己存。Wayland 客户端不能设置自己的位置，位置只能靠 KWin | 进行中。大小和是否最大化存在数据目录的小文件里，下次按它打开。位置由 KWin 管，没存 |
| S5 | `tauri-plugin-dialog` | 文件和目录选择、确认框 | xdg-desktop-portal FileChooser，弹 KDE 原生对话框 | 进行中。选图片文件和选目录用的是 gpui 的系统对话框（走桌面门户）；保存对话框还没用到 |
| S6 | `tauri-plugin-opener` | 用系统程序打开文件、目录、链接 | portal OpenURI 或 `xdg-open` | 进行中。回答里的链接由工具包交给系统打开；文件面板右键「打开于 · 文件管理器」。用默认程序打开、用 VS Code 打开没做 |
| S7 | `tauri-plugin-notification` | 系统通知，含点击回到会话 | `org.freedesktop.Notifications` | 进行中。一轮结束或开始等用户（权限、提问）时，用户没在看那个会话就发系统通知，点击回到会话；设置页有开关和测试通知。按事件细分、提示音、隐藏内容没做。点击后能否把窗口提到最前取决于 KWin（没有传激活令牌） |
| S8 | Tauri `tray-icon` | 托盘图标和菜单，关闭时隐藏到托盘 | StatusNotifierItem | 进行中。设置里选了「最小化到托盘」后在托盘放一个图标（`ksni`，StatusNotifierItem），菜单两项：显示窗口、退出。只有程序自己正常运行时才放；冒烟和测试不放。没在你的桌面上实际看过 |
| S9 | `tauri-plugin-autostart` | 开机自启 | XDG autostart 的 `.desktop` | 完成。设置页「系统」里的开关写或删 `~/.config/autostart/codeg-native.desktop`，启动的是安装脚本写的那个启动器；从源码目录直接跑的构建不提供这个开关 |
| S10 | `tauri-plugin-global-shortcut` | computer use 的全局停止键 | portal GlobalShortcuts。首次需要用户在系统对话框里确认 | 未开始 |
| S11 | `keyring`（挂在 `tauri-runtime` 下） | 令牌存进系统密钥环 | Secret Service。需要把 `keyring` 从 `tauri-runtime` 里拆出来 | 完成。核心里拆出了 `os-keyring` 这个 feature（`CORE_PATCHES.md` 第 4、5 条）；原生端只在安装用的构建里打开它 |
| S12 | `tauri-plugin-updater`、`tauri-plugin-process` | 自动更新与重启 | 另行处理，做之前先问用户 | 不做（用户 2026-10-09 交给我定）。这是从本仓库源码构建的自用版本，更新就是拉上游后重新跑 `install.sh`。设置页「常规」最下面显示版本和构建时的提交 |
| S13 | `handle_main_close_request` | 关闭主窗口时按设置隐藏、询问或退出；有运行中的终端要确认 | 照搬逻辑 | 进行中。有会话在跑或有终端开着时，关窗先问一句。设置页「常规」里选「退出 codeg」或「最小化到托盘」（和旧版同一个设置项）。选了后者且托盘可用时，关窗口后进程和核心留着（自动化、待办任务照常跑），从托盘或再次启动重新开窗口；正在进行的会话回合不会断（窗口再开时接回去看），**终端会随窗口结束**，这点和旧版的隐藏窗口不同。「每次询问」没做，按「退出」处理 |
| S14 | `workspace_windows` | 多个工作区窗口，退出时记录、下次启动恢复 | 多窗口 | 不适用，同 3.7：记录和恢复的是远程工作区的窗口 |
| S15 | `commands/windows.rs` | 设置、提交、合并、stash、推送、导入会话、项目启动器各自的独立窗口 | 多窗口或应用内面板，按「轻快」取舍 | 不做成独立窗口。设置、提交、合并与冲突、贮藏、推送、导入会话都是主窗口里的页面或面板；项目启动器没做 |
| S16 | `shut_down` | 退出时收尾：停终端、停预览服务、记桌宠状态 | 照搬 | 进行中。退出前关闭全部会话并结束 agent 进程（实测无残留）。留在托盘时不做这一步：空闲的会话和终端随窗口结束，正在跑一轮的会话留在核心里接着跑；从托盘点「退出」时才收尾 |
| S17 | `apply_webview_rendering_override` | WebKit 渲染模式开关 | 不需要 | 不做 |
| S18 | `app_menu`（仅 macOS） | 应用菜单 | — | 不做 |

## 核心启动时要拉起的后台任务

对照 `src/bin/codeg_server.rs`（不依赖 Tauri 的完整启动流程）和 `lib.rs` 的 `setup`。原生端启动时都要做，除非标了「不做」。

| # | 任务 | 核心入口 |
|---|---|---|
| B1 | 定下数据目录并写回 `CODEG_DATA_DIR`，必须在起任何线程之前 | `paths::resolve_effective_data_dir` |
| B2 | 日志三步：初始化、读库里的级别、接上事件发射器 | `logging::init::*`、`logging::hub` |
| B3 | 把 node 和用户 npm 前缀加进 `PATH` | `process::ensure_node_in_path` 等 |
| B4 | 打开数据库并跑迁移 | `db::init_database` |
| B5 | 应用已保存的代理设置，必须早于第一个网络请求 | `init_proxy_from_db` |
| B6 | 清理 ACP 二进制缓存的残留和临时目录 | `sweep_acp_binary_trash`、`scratch_sweep_task` |
| B7 | 回收孤儿聊天目录 | `gc_orphan_chat_dirs_core` |
| B8 | 建委托栈：broker、令牌表、socket 路径、各项运行时开关 | `app_state::build_delegation_stack` |
| B9 | 把库里的委托、反馈、提问、会话信息、对话内创建、浏览器工具、computer use 开关推进运行时 | 各 `apply_persisted_*_config` |
| B10 | 终端设置同步到连接管理器 | `apply_persisted_terminal_settings` |
| B11 | 委托监听服务（`codeg-mcp` 伴生进程连它） | `DelegationListener`、`DelegationService` |
| B12 | 安装内置的专家技能和科研技能到 `~/.codeg/skills/`（原生端：只有装好的那一份启动时做，见 `ARCHITECTURE.md`「技能包」） | `ensure_central_experts_installed`、`ensure_central_science_installed` |
| B13 | 聊天渠道的后台任务 | `ChatChannelManager::start_background` |
| B14 | 生命周期订阅者：把跨连接的状态写库，结算委托 | `lifecycle_subscriber_task` |
| B15 | 桌宠状态映射 | `pet_state_subscriber_task` |
| B16 | 桌宠面板的活动会话汇总（仅桌面端有） | `lib.rs` 约 1004 行 |
| B17 | 闲置连接清扫 | `idle_sweep_task` |
| B18 | office 预览服务清扫 | `office_watch_idle_sweep_task` |
| B19 | 自动化引擎 | `automation::build_engine`、`run_automation_engine` |
| B20 | 待办任务引擎 | `work_task::build_task_engine`、`run_task_engine` |
| B21 | 配置同步的定时上传 | `config_sync::auto_sync::run_auto_sync_loop` |
| B22 | 给旧的工作树目录补别名 | `backfill_worktree_folder_aliases` |
| B23 | computer use 服务（桌面端总是启动） | `ComputerService::start` |
| B24 | 内嵌 web 服务自启动 | 不做，见「暂不做」 |

## 骨架（阶段 2）

| # | 功能点 | 前端参照 | 后端接口 | 原生能力 | 状态 |
|---|---|---|---|---|---|
| 0.1 | 工程结构，依赖 `codeg_lib` 并关默认 feature | — | — | — | 完成 |
| 0.2 | 应用状态初始化（B1–B23） | — | `AppState` | tokio 运行时与界面线程并存 | 进行中。已启动 B1–B10、B11、B14、B17、B19、B20，其余按功能启动，见 `ARCHITECTURE.md` |
| 0.3 | 事件通道与节流 | `lib/transport/` | 见「事件怎么到界面」 | 跨线程通道 | 完成。旁路事件和每个连接的 ACP 流式事件都已接通，批量处理，落后时从快照补齐 |
| 0.4 | 单实例、日志 | — | S2、B2 | — | 完成 |
| 0.5 | 主窗口与布局骨架 | `layout/sidebar`、`app-title-bar`、`status-bar` | — | 分栏、标题栏 | 完成。侧栏、主区、状态栏、可拖动分栏；标题栏用系统的 |
| 0.6 | 主题：明暗、强调色、字体 | `appearance-provider`、`theme-provider`、`lib/theme-presets` | `update_appearance_mode` | 主题系统 | 进行中。明暗和跟随系统已做；强调色和字体设置没做 |
| 0.7 | 国际化：读 `src/i18n/messages/*.json` | `i18n/`、`i18n-provider` | `get_system_language_settings` | ICU 复数和占位符 | 完成。十个语言，占位符和复数 |
| 0.8 | 设置读写 | `settings/settings-shell` | 各 `get_*_settings` | — | 进行中。语言和外观两项，与旧版同键同格式 |
| 0.9 | 显示真实的会话列表 | `conversations/sidebar-conversation-list` | `get_sidebar_data`、`list_all_conversations` | 虚拟列表 | 完成。按文件夹分组，虚拟列表 |

## 1. 对话与消息渲染

| # | 功能点 | 前端参照 | 后端接口 | 事件 | 原生能力 | 状态 |
|---|---|---|---|---|---|---|
| 1.1 | 连接 agent、新建会话、恢复会话 | `chat/conversation-shell`、`contexts/` | `acp_connect`、`acp_preflight`、`acp_get_session_snapshot`、`create_conversation` | `acp://event` | — | 进行中。连接、新建、恢复都已打通（Claude Code 实测，假 agent 有自动化测试），连接时带上次的选择；没有自动重连 |
| 1.2 | 多行输入框，Enter 与 Shift+Enter，提交键可配 | `chat/composer/rich-composer`、`submit-key` | — | — | 富文本输入，输入法 | 进行中。多行自动增高，Enter 发送，Shift+Enter 换行；提交键不可配 |
| 1.3 | `@` 引用：文件、会话、agent、提交 | `chat/file-mention-menu`、`composer/reference-*`、`use-reference-search` | `list_workspace_files`、`list_all_conversations` | — | 输入框内嵌标记，弹出菜单 | 进行中。`@` 加文件名的开头：列出文件夹里的文件（忽略规则排除的不列），方向键选、回车或 Tab 取、Esc 收起；取中的文件随提示词以链接发出，打的字变成它的路径。会话、agent、提交的引用没做 |
| 1.4 | 斜杠命令、专家命令 | `chat/composer/composer-commands`、`experts-command-menu` | `acp_list_agent_skills`、`experts_list` | — | 弹出菜单 | 进行中。`/` 加名字的开头列出 agent 报上来的命令，取法同 `@`。专家命令没做 |
| 1.5 | 附件和图片：选择、拖入、粘贴、缩略图 | `chat/composer/use-composer-attachments`、`composer-image-thumbnails`、`clipboard-actions` | `create_chat_dir`、`read_file_base64` | — | 剪贴板读图，拖放，图片解码 | 进行中。图片：粘贴、拖入、选择、缩略图、移除。其他文件：拖入或选择后作为链接随提示词发出，消息里显示成文件标签。附件上传到远端、文件夹整个附上没做 |
| 1.6 | 发送、排队、中止 | `chat/message-input`、`message-queue-display` | `acp_prompt`、`acp_cancel` | `acp://event` | — | 进行中。发送、中止、排队（回合进行中发的话排在后面，结束后自动发；停止时退回输入框）已做；排队的内容不能编辑、不能调顺序，「插入当前回合」只有留言那一条路 |
| 1.7 | 流式 Markdown | `message/live-transcript-view`、`ai-elements/message` | — | `acp://event` | 增量 Markdown，节流 | 进行中。流式增量解析（只解析新增部分），文字可选中复制；用户消息按原文显示。公式等见 1.9 |
| 1.8 | 代码块高亮与复制 | `ai-elements/code-block` | — | — | 语法高亮 | 进行中。17 种常用语言着色，每个代码块有复制按钮；其余语言不着色；没有行号、没有折叠长代码块 |
| 1.9 | 数学公式、mermaid 图 | `ai-elements/mermaid-block` | — | — | 先显示源码，后补渲染 | 未开始 |
| 1.10 | 推理过程折叠 | `ai-elements/reasoning` | — | `acp://event` | — | 完成。进行时显示最新几行，结束后折成一行，点击展开；没有显示思考用时（核心的事件里没有这个时长） |
| 1.11 | 工具调用卡片，按工具种类分样式 | `message/tool-call-block`、`agent-tool-call`、`lib/adapters/` | — | `acp://event` | 适配层要在 Rust 重写 | 进行中。命令、读文件、改文件、搜索、抓取各有样式；应用自己的工具（提问、委派、查委派、看留言、读会话）各成一行；其余按字段全部显示；点标题行展开。待办列表以「计划」卡片显示在输入框上方。没有图标 |
| 1.12 | 工具输出里的 diff、终端输出、搜索结果、JSON 树、文件树 | `ai-elements/terminal`、`json-tree`、`file-tree`、`message/search-results-output` | — | — | diff 视图，等宽文本 | 进行中。改文件显示逐行对比（上下文加删改，无行内对比、无高亮）；命令和搜索的输出按等宽文字显示并截断；没有 JSON 树、文件树、ANSI 颜色 |
| 1.13 | 权限确认 | `chat/permission-dialog` | `acp_respond_permission` | `acp://event` | — | 进行中。显示 agent 给的全部选项并回传所选；选项附带的说明（`_meta.permission`）没显示，排队的多个请求一次只显示一个 |
| 1.14 | agent 提问与回答 | `chat/ask-question-card`、`question-dialog` | `acp_answer_question`、`get_question_settings` | `acp://event`、`question-settings://changed` | — | 完成。输入框上方的卡片，一次一题：单选、多选、用自己的话回答、跳过。提问设置的开关（`get_question_settings`）没有界面，用核心的默认值（开） |
| 1.15 | 计划卡片与计划审批 | `chat/plan-approval-card`、`agent-plan-overlay`、`message/plan-card` | `acp_answer_plan_approval` | `acp://event` | — | 进行中。agent 的计划（待办清单）显示在输入框上方：进度、当前一步，点开看全部。Grok 的计划审批没做（Claude Code 退出计划模式走的是普通权限请求，已能处理） |
| 1.16 | 模型、模式、会话配置项切换 | `chat/model-option-picker`、`mode-selector`、`session-config-selector` | `acp_set_mode`、`acp_set_config_option`、`acp_describe_agent_options` | `acp://event` | 下拉选择 | 进行中。agent 报上来的模式和配置项各有一个下拉或开关，选择按 agent 记住并在下次连接时应用；选项的说明文字没显示，没有搜索，没有「推荐值」提示 |
| 1.17 | agent 选择器 | `chat/agent-selector` | `acp_list_agents`、`acp_get_agent_status` | `app://acp-agents-updated` | — | 进行中。新会话的空白页上列出全部 agent 供选，换 agent 会重新连接；没有图标、没有安装状态、不记上次的选择 |
| 1.18 | 5000 条消息的长会话 | `message/virtualized-message-thread`、`message-list-view` | `get_folder_conversation_turns`（分页） | — | 虚拟列表 | 完成（按现有的条目种类）。5000 条、每秒 6000 像素滚动：窗口化 168 帧每秒，最大化 173 帧每秒（显示器 170 Hz），最大化时约 5% 的帧错过一次刷新；进程自己的内存 52 MB。以后加了新的条目种类要用 `smoke.py long` 重测 |
| 1.19 | 消息导航、用户消息折叠、回合统计 | `message/conversation-message-nav`、`collapsible-user-message`、`turn-stats`、`live-turn-stats` | `turn_timings` | — | — | 完成。回复下面的统计行（模型、耗时、token、时间）、进行中和刚结束那一轮的用时、标题栏的消息导航和 Alt+↑/↓、长消息折叠。导航里每句话改了哪些文件、输出速度没做 |
| 1.20 | 上下文用量、压缩卡片 | `chat/composer-context-usage`、`message/context-compaction-card` | — | `acp://event` | — | 完成。输入框下面那行显示「上下文 N%」。agent 压缩上下文时，对话里是一条横线（不是工具卡片）：压缩前后的 token 数、用时、触发方式或失败原因；agent 给了保留下来的摘要时，线上有「摘要」可以展开。实时和历史里都认，新旧两种标记都认 |
| 1.21 | 运行中反馈（中途给 agent 留言） | `chat/feedback-dialog`、`feedback-notes-display` | `submit_session_feedback`、`get_feedback_settings` | `feedback-settings://changed` | — | 完成。见第 7 组旁的说明：agent 拿到看留言的工具时，干活期间发出去的话成为留言，显示在输入框上方并标明是否已读。带图片的留言、一轮结束后没读到的留言改发为消息没做 |
| 1.22 | 分叉会话 | `chat/` | `acp_fork` | — | — | 完成。标题栏的「分叉会话」（从末尾）和回复上右键的「从此处分叉」；没连上的会话先连再分。从中间分只对着假 agent 验证了「定位不了就不分」，没在真 agent 上分过 |
| 1.23 | 目标控制（goal） | `message/goal-tool-call`、`goal-control-context` | `acp_goal_control` | `acp://event` | — | 未开始 |
| 1.24 | 后台任务条、停止异步任务 | `chat/async-task-strip`、`message/background-task-card` | `acp_stop_async_task` | `acp://event` | — | 进行中。标题栏下的任务条和「停止」做了；打开输出文件、记录里的后台任务卡片没做。只对着假 agent 验证过 |
| 1.25 | 生成的图片、HTML 文件预览、回复产物 | `message/generated-images-block`、`html-file-previews`、`reply-artifacts` | `read_file_base64` | — | 图片；HTML 预览要走浏览器辅助进程 | 进行中。工具调用带回来的图片（读图片文件、生成图片）显示在卡片下面，实时和历史都有，右键复制。另存为、HTML 文件预览、回复产物没做 |
| 1.26 | 选中文字后的操作气泡、引用到输入框 | `message/selection-action-bubble`、`composer/quote-decoration` | — | — | 文本选择 | 进行中。选中后输入框上方出现「引用」「复制文本」，引用写成 `> ` 进输入框。对选中内容提问、存为便签、输入框里引用块的特殊显示没做 |
| 1.27 | 从消息创建待办任务 | `message/use-create-task-from-message` | `work_task_create` | — | — | 完成。右键一条回答 →「由此消息创建任务」：打开待办任务页并把表单填好（标题取第一行，描述是整条回答，文件夹是会话所在的） |
| 1.28 | 会话失败、配置过期、连接状态提示 | `chat/session-failure-banner`、`session-config-stale-banner`、`composer-connection-status` | `acp_list_connections`、`acp_touch_connection` | `acp://event` | — | 进行中。连接状态、未安装、错误显示在输入框下面那行；重试中、agent 没接受的设置、会话加载失败显示在输入框上方。配置过期的提示没做 |
| 1.29 | Pi 项目信任提示 | `chat/pi-project-trust-banner` | `acp_pi_project_trust_state` 等 | — | — | 未开始 |
| 1.30 | 欢迎页与快捷操作 | `chat/welcome-hero`、`quick-actions` | `quick_messages_list` | — | — | 进行中。没有打开会话时主区显示欢迎页：问候语、会话数、五个起步按钮（打开文件夹、新建聊天、克隆仓库、待办任务、自动化）、每天一条用法提示。旧版的「代码开发 / 日常办公」快捷卡片没做（它们依赖专家和办公工具） |
| 1.31 | 把内容导出为图片 | `html-to-image` 的调用处 | — | — | 离屏渲染成图 | 进行中。会话标题栏的「导出会话」有两种：Markdown 文件（标题、智能体、模型、token 合计，然后按顺序是用户、助手、工具调用及其结果的前 40 行），或者一个自带样式、能直接在浏览器里打开的 HTML 页面（同样的内容；会话里的标记只显示不执行）。导出为图片没做（原生端没有把一整段会话画成图的现成办法） |

## 2. 会话

| # | 功能点 | 前端参照 | 后端接口 | 事件 | 原生能力 | 状态 |
|---|---|---|---|---|---|---|
| 2.1 | 侧栏会话列表，按文件夹和分组聚合 | `conversations/sidebar-conversation-list`、`sidebar-conversation-grouping` | `get_sidebar_data`、`list_all_conversations` | `conversation://changed`、`conversations://bulk-changed` | 虚拟列表 | 进行中。按文件夹聚合，空文件夹也显示，置顶区在最上面，其下是「聊天」一节；没有文件夹分组 |
| 2.2 | 运行状态点、悬停详情 | `conversations/conversation-status-dot`、`sidebar-conversation-hover-details` | — | `conversation://changed` | 悬浮卡片 | 进行中。侧栏状态点三种颜色；标签上有「进行中」「等你处理」的圆点；没有悬停详情 |
| 2.3 | 搜索会话 | `conversations/search-command-dialog` | `list_conversations` | — | 命令面板式弹窗 | 完成。按标题搜索，不分大小写，即打即出；没有按状态、agent、标签筛选 |
| 2.4 | 导入本地会话：扫描、勾选、导入 | `import-sessions/`、`app/import-sessions` | `scan_importable_sessions`、`import_selected_sessions`、`import_local_conversations` | `import-scan://progress` | — | 完成。「导入本地会话」打开一页：扫描、按文件夹分组、勾选（全选、清空、按文件夹）、导入所选、已删除的可恢复、导入后重新扫描。按 agent 筛选、搜索标题没做 |
| 2.5 | 查看各 agent 的历史会话（15 个解析器） | `message/session-viewer-host` | `get_conversation`、`get_folder_conversation` | — | — | 进行中。Claude Code 和自定义 agent 的历史已在界面里看过；其余解析器走的是同一条路，还没逐个在界面上核对 |
| 2.6 | 重命名、置顶、改状态、删除 | `conversations/conversation-manage-dialog` | `update_conversation_title`、`update_conversation_pinned`、`update_conversation_status`、`delete_conversation` | `conversation://changed` | — | 进行中。重命名（行内输入框）、置顶、标记为已完成或重新打开、删除（先确认）都在右键菜单里；批量操作没做 |
| 2.7 | 会话标签：定义、着色、排序、筛选、分支标签 | `conversations/conversation-tag*`、`sidebar-tag-filter` | `list_conversation_tags` 等 7 个 | `conversation-tag://changed` | — | 进行中。新建标签、给会话贴和撕、行上的色点、按一个标签筛选、删除标签。改名改色、排序、多标签筛选、文件夹专属标签、分支标签没做 |
| 2.8 | 会话详情面板 | `conversations/conversation-detail-panel`、`session-details-content` | `acp_get_session_snapshot_by_conversation` | — | — | 完成。右侧「会话详情」面板：元信息、Token 用量、时长，点一行复制。旧版的详情是弹出层，这里放在侧面板里 |
| 2.9 | 子会话（委托产生的） | `message/sub-agent-session-dialog`、`subagent-session-button` | `list_child_conversations` | — | — | 进行中。子会话不进列表，从父会话里子 agent 的卡片打开成普通标签页。侧栏里展开子会话的做法没做 |
| 2.10 | 无文件夹的纯聊天会话 | `chat/` | `create_chat_conversation`、`create_chat_dir` | — | — | 进行中。「新建聊天」建一个不属于任何文件夹的会话，列表里归在「聊天」一节。新建时不能选 agent（用排在最前的那个）；点了就建行，不等第一句话 |

## 3. 工作区与布局

| # | 功能点 | 前端参照 | 后端接口 | 事件 | 原生能力 | 状态 |
|---|---|---|---|---|---|---|
| 3.1 | 打开、新建、克隆文件夹 | `layout/new-folder-dropdown`、`clone-dialog`、`workspace-folder-dialog` | `open_folder`、`create_folder_directory`、`clone_repository`、`add_folder_to_history` | `folder://changed` | 目录选择对话框（S5） | 进行中。侧栏顶上的「打开文件夹」弹出系统的目录选择框，选中的目录加进列表；「⋯」菜单里的「克隆仓库」填地址和目标目录，克隆完加进列表。新建空目录没做（目录选择框里可以新建） |
| 3.2 | 文件夹分组、排序、别名、颜色、默认 agent、从工作区移除 | `conversations/sidebar-folder-group-header`、`layout/sidebar-section-order-control` | `list_folder_groups` 等、`apply_sidebar_layout`、`update_folder_alias`、`update_folder_color`、`update_folder_default_agent` | `folder-group://changed`、`folder://changed` | 拖拽排序 | 进行中。文件夹右键菜单：别名、默认智能体、移动到分组（含新建分组）、修改颜色、上移下移、复制路径、在文件管理器中显示、从工作区移除。分组：标题行可折叠，右键重命名、改颜色、上移下移、删除（先确认）。顺序由核心保存，和旧版一致；工作树跟在它的仓库下面。列表只列在工作区里的文件夹。拖动排序没做（用上移下移代替）；分组的折叠状态不保存 |
| 3.3 | 多文件夹工作区（文件夹链接） | `layout/workspace-folder-dialog` | `list_folder_links` 等 6 个 | `folder://links-changed` | — | 未开始 |
| 3.4 | 标签页：打开、关闭、拖动排序、持久化 | `tabs/` | `list_opened_tabs`、`save_opened_tabs` | `tabs://changed` | 标签栏，拖拽 | 进行中。打开、切换、关闭、持久化（与旧版共用同一张表）、重启恢复、状态圆点；拖动排序、右键菜单（关闭、关闭其它、关闭所有）、重新打开关掉的标签；没有固定；快捷键见 3.9 |
| 3.5 | 分栏和并排对话 | `conversations/group-split-handle`、`tile-scroll-container`、`conversation-detail-panel` | 布局怎么持久化待核对 | — | 可拖动分栏 | 进行中。「平铺显示」：标签右键菜单里打开后，所有打开的会话在主区里并排，各占一栏、各有自己的输入框，太多时横向滚动；点哪一栏哪一栏就是「最前面」的（旁边的变更、文件面板跟着它）；再点「取消平铺」回到一次看一个。「向右拆分 / 向下拆分」那种两个分栏各带一组标签的做法没做；平铺的选择不保存 |
| 3.6 | 右侧辅助面板：文件树、Git 改动、Git 日志、会话详情 | `layout/aux-panel*` | 见第 5 组 | — | 分栏 | 完成。右侧面板有「变更」「文件」「提交」「会话详情」四项，共用位置 |
| 3.7 | 多窗口与恢复 | `layout/workspace-chrome-controller` | `open_folder_window`、`take_workspace_restore_failures` | `workspace://restore-failed` | 多窗口（S14） | 不适用。旧版的「多个工作区窗口」指本地主窗口加各个远程工作区的窗口（每个保存的远程连接一个），远程工作区这次不做。留在托盘后重开窗口见 S13 |
| 3.8 | 命令面板 | `cmdk` 的调用处 | — | — | 模糊匹配弹窗 | 进行中。`Ctrl+P` 弹出：快捷操作、会话（按标题）、在某文件夹新建会话、当前文件夹的文件；回车执行。按 agent 筛选、搜会话内容没做 |
| 3.9 | 应用内快捷键 | `settings/shortcut-settings`、`hooks/` | — | `app://close-shortcut` | 键位映射 | 进行中。旧版的默认键位都有了（标签页、新会话、侧栏、辅助面板、终端、设置、打开文件夹、搜索、缩放）。`Ctrl+Shift+T` 重开刚关的标签。键位可以在设置页里改（见 6.10） |
| 3.10 | 标题栏与窗口控制 | `layout/app-title-bar`、`folder-title-bar`、`window-controls` | — | — | 用系统标题栏还是自绘，阶段 2 定 | 未开始 |
| 3.11 | 状态栏：统计、MCP、任务、computer use、更新、告警 | `layout/status-bar*` | `get_stats`、`get_codeg_mcp_service_status`、`work_task_attention_count` | 多个 | — | 进行中。左边的会话数点了打开 Token 用量页；`codeg-mcp` 一项带状态圆点（运行中绿、未运行红、伴生程序缺失黄、没开工具组灰），菜单里是地址、伴生程序位置、会话数、进行中的委派、深度上限、上次错误，以及刷新、启动服务、打开设置。有任务等你处理时显示「等你处理 N」，点了打开看板。computer use、更新、告警没做 |
| 3.12 | 文件夹命令（一键跑脚本） | `layout/command-dropdown`、`command-manage-dialog` | `list_folder_commands` 等 6 个 | — | 配合终端 | 进行中。状态栏「命令」：列出最前面那个会话所在文件夹的命令，点一条就在该文件夹里新开一个终端跑它；添加、删除。改名、改内容、拖动排序、停止正在跑的命令没做 |
| 3.13 | 用外部程序打开 | `layout/open-in-menu` | `open_in_code`、`open_folder` | — | S6 | 进行中。文件面板和侧栏文件夹的右键菜单里「打开于」：文件管理器、终端（应用内的终端，开在那个目录）、VS Code（核心找得到才行）、系统默认程序（只对文件）。可配置的外部编辑器列表没做 |
| 3.14 | 应用内提示（toast） | `sonner` 的调用处 | — | — | 浮层提示 | 完成（机制）。窗口左下角的提示条，约 5 秒后自己消失；现在说这些事：打开 / 移除文件夹、导入结果、各种存库失败、终端起不来、VS Code 打不开。各面板自己的结果（提交、推送、保存文件等）仍显示在面板里，没改成提示条 |
| 3.15 | 关闭确认框 | `workspace/close-request-dialog` | `resolve_close_request` | `app://close-request` | S13 | 进行中。见 S13 |
| 3.16 | 深链接打开会话 | `workspace/deep-link-bootstrap` | `take_pending_deep_link`、`focus_conversation` | `workspace://deep-link-pending`、`workspace://focus-conversation` | S3 | 进行中。`codeg://session/<数字>` 和 `codeg://workspace?conversationId=` 打开或切到对应标签；按 agent 自己的会话 id 打开还没做 |
| 3.17 | 工作区背景图 | `settings/workspace-background-section` | `background_*` 6 个 | — | 图片 | 未开始 |

## 4. 终端

| # | 功能点 | 前端参照 | 后端接口 | 事件 | 原生能力 | 状态 |
|---|---|---|---|---|---|---|
| 4.1 | 终端面板，多标签 | `terminal/terminal-panel`、`terminal-tab-bar` | `terminal_spawn`、`terminal_list`、`terminal_kill` | `terminal://exit/{id}` | — | 进行中。底部面板，多个终端，开关、新建、关闭；shell 退出自动关标签；没有改名、关闭其它 |
| 4.2 | 终端渲染与输入：`vim`、`htop`、宽字符、输入法 | `terminal/terminal-view`、`lib/terminal/` | `terminal_write`、`terminal_resize`、`terminal_snapshot` | `terminal://output/{id}` | 终端模拟与渲染 | 进行中。颜色、粗体斜体下划线、宽字符对齐、全屏程序、输入法、粘贴、滚动历史、鼠标选择（拖选、双击选词、三击选行）和复制都有。程序要鼠标时（vim、htop、tmux）点击、拖动、滚轮上报给程序，按住 Shift 仍是选择；`less`、`man` 这类没要鼠标的全屏程序里滚轮当方向键 |
| 4.3 | 链接识别与菜单 | `terminal/terminal-link-menu` | `browser::service_url` | `browser://service-detected` | — | 进行中。按住 Ctrl 点终端里的网址用浏览器打开；点一个确实存在的文件路径（可带 `:行号`）在文件面板里打开；悬停时加下划线。本机服务的识别、右键菜单、跳到行没做 |
| 4.4 | 终端设置：默认 shell、命令着色 | `settings/system-network-settings` | `get_system_terminal_settings`、`get_available_terminal_shells`、`probe_terminal_shell_path` | `app://terminal-settings-updated` | — | 进行中。默认 shell 在设置页（系统默认或自定义路径）。命令着色的开关没有界面 |
| 4.5 | 屏幕按键条 | `terminal/term-keybar` | — | — | 触屏用，桌面上可省 | 未开始 |

## 5. 文件与 Git

| # | 功能点 | 前端参照 | 后端接口 | 事件 | 原生能力 | 状态 |
|---|---|---|---|---|---|---|
| 5.1 | 文件树：浏览、新建、重命名、移动、删除、复制路径 | `layout/aux-panel-file-tree-tab`、`file-tree-copy-menu` | `get_file_tree`、`create_file_tree_entry`、`rename_file_tree_entry`、`move_file_tree_entry`、`delete_file_tree_entry`、`copy_files_to_clipboard` | `folder://workspace-state-event` | 树控件，剪贴板放文件 | 进行中。「文件」面板里浏览（逐层展开，跟随最前面的会话，回合结束自动刷新）、复制相对或绝对路径、新建文件和目录、重命名、删除（先确认）。移动（拖动）、把文件本身放上剪贴板没做 |
| 5.2 | 工作区状态流（文件变化实时刷新） | `lib/` | `start_workspace_state_stream`、`get_workspace_snapshot` | `folder://workspace-state-event` | — | 完成。「变更」「文件」「提交」面板开着时，核心监视最前面会话的文件夹，磁盘上有变化面板就重读。用的是核心的监视流，但只要「有变化」这个信号，树和 git 状态由面板自己读 |
| 5.3 | 代码查看与编辑、保存、外部修改冲突 | `files/file-document-view`、`file-workspace-panel`、`external-conflict-dialog` | `read_file_for_edit`、`read_file_preview`、`save_file_content`、`save_file_copy` | — | 代码编辑器 | 进行中。工具包的代码编辑器（着色、行号、选中复制、搜索），过长的文件退回纯文本列表。点「编辑源码」后可改，保存（`Ctrl+S`）时核心核对文件有没有被别人改过，改过就问是重新加载还是覆盖。另存为副本、与磁盘对比、多个文件同时开着编辑没做 |
| 5.4 | 图片、Markdown、HTML、office 文档预览 | `files/image-preview`、`markdown-document-preview`、`html-preview`、`office-preview` | `read_file_base64`、`officecli_render_html`、`start_office_watch` | — | 图片；HTML 和 office 要走浏览器辅助进程 | 进行中。图片在文件面板里直接显示；Markdown 可切换成排版后的预览；HTML、office 没做 |
| 5.5 | diff 查看：并排、统一、图片 | `diff/` | `git_diff`、`git_diff_with_branch`、`git_show_diff`、`git_show_file` | — | diff 视图 | 进行中。统一格式和并排两种看法，面板标题上的按钮切换，选择会记住（变更面板和提交记录共用）：并排时左边是原来的、右边是现在的，删掉的行和紧跟着加上的行逐行对齐，各带自己的行号。红绿着色，虚拟列表。没有图片对比、语法高亮、与分支对比 |
| 5.6 | Git 改动列表、暂存、回滚文件 | `layout/aux-panel-git-changes-tab` | `git_status`、`git_add_files`、`git_rollback_file`、`git_is_tracked` | — | — | 进行中。改动文件列表和状态，自动跟随最前面的会话、回合结束自动刷新；勾选要提交的文件；回滚单个文件（先确认）。单独的暂存、删除未跟踪文件、按目录批量操作没做 |
| 5.7 | 提交 | `layout/commit-dialog`、`app/commit` | `git_commit`、`git_current_user` | `folder://git-commit-succeeded` | — | 进行中。在「变更」面板里写说明、提交勾选的文件；没有单独的提交窗口、提交作者显示、修改上次提交 |
| 5.8 | 推送、拉取、抓取 | `layout/push-workspace`、`app/push` | `git_push`、`git_push_info`、`git_pull`、`git_fetch` | `folder://git-push-succeeded`、`push://retarget-branch` | — | 进行中。「变更」面板里抓取、更新代码（拉取）、推送：推送到跟踪的远端，第一次推送时建立跟踪；结果和 git 的报错原话显示在面板里。选远端和分支的推送窗口、拉取冲突的处理界面没做（冲突时列出冲突文件） |
| 5.9 | 分支：切换、新建、删除、工作树 | `layout/branch-dropdown`、`branch-selector-list`、`shared/branch-picker` | `git_list_branches`、`git_checkout`、`git_new_branch`、`git_delete_branch`、`git_worktree_add`、`git_remove_worktree` | `folder://git-branch-changed` | — | 进行中。「变更」面板里显示当前分支，下拉切换本地分支，新建分支，删除分支（没并到别处的先问再强制删）。远程分支、工作树没做 |
| 5.10 | 合并、变基、冲突解决（三栏） | `merge/`、`app/merge`、`layout/conflict-dialog` | `git_merge`、`git_rebase`、`git_list_conflicts`、`git_conflict_file_versions`、`git_resolve_conflict`、`git_abort_operation`、`git_continue_operation` | `folder://merge-*` | 三栏合并编辑器 | 进行中。分支下拉里「合并到当前分支」和「变基分支」（变基先在面板里问一句）。合并或变基停在冲突上时，面板列出冲突文件，每个文件可以「采用本地」「采用远程」或在别处改好后「标记已解决」（文件里还有冲突标记时拒绝）；全部解决后「完成合并 / 继续变基」，或者「中止」。重启后也认得出停在一半的是合并还是变基。三栏对照、逐块选择的合并编辑器没做 |
| 5.11 | stash | `layout/stash-dialog`、`unstash-dialog`、`app/stash` | `git_stash_*` 7 个 | — | — | 进行中。「贮藏」下拉：贮藏当前更改，取消贮藏、应用、删除。带说明的贮藏、保留暂存区、查看贮藏里改了什么没做 |
| 5.12 | Git 日志：时间线、按分支和作者筛选、提交详情、reset | `layout/git-log-timeline`、`aux-panel-git-log-tab` | `git_log`、`git_commit_files`、`git_commit_branches`、`git_search_authors`、`git_reset` | — | 虚拟列表 | 进行中。「提交」面板：当前分支最近 200 个提交，点开看改了哪些文件和每个文件的改动，未推送的有标记，右键复制哈希和说明。筛选、别的分支、提交所属分支、reset 没做 |
| 5.13 | 远程管理 | `layout/remote-manage-dialog` | `git_list_remotes`、`git_add_remote`、`git_remove_remote`、`git_set_remote_url`、`git_fetch_remote` | — | — | 完成。「变更」面板分支下拉里的「管理远程...」：列出远程，添加，同名再加一次就是改地址，删除。地址里写了密码的不显示密码 |
| 5.14 | Git 凭据询问 | `GitCredentialDialog` 文案 | `git_credential.rs` | — | — | 完成。变更面板的抓取、拉取、推送和侧栏的克隆，被服务器以「要凭据」拒绝时不报错，而是在原地出一个输入框：GitHub 填个人访问令牌（验证后存为账号）；其他服务器填用户名和密码，可勾选「保存凭据」（成功后存为账号）；输错了提示「凭据无效，请重试」，输入框留着；只对 HTTP(S) 远程提供（SSH 要的是密钥）。核心这边有一处小改动，让 git 的询问不再弹到桌面的密码对话框上（`CORE_PATCHES.md` 第 6 条）。「生成令牌」的链接没做 |
| 5.15 | 文件保存到任意位置 | — | `save_text_file`、`save_binary_file` | — | S5 | 未开始 |

## 6. 设置

共 20 页，`web-service` 暂不做。

| # | 功能点 | 前端参照 | 后端接口 | 原生能力 | 状态 |
|---|---|---|---|---|---|
| 6.1 | agent 管理：检测、安装、卸载、更新、排序、诊断 | `settings/acp-agent-settings`、`agent-diagnostics-dialog` | `acp_list_agents`、`acp_download_agent_binary`、`acp_install_uv_tool`、`acp_prepare_npx_agent`、`acp_uninstall_agent`、`acp_env_diagnostics`、`acp_reorder_agents` | — | 进行中。设置页里列出全部 agent（装没装、版本、分发方式）、安装、升级到注册表钉的版本、卸载（先确认）、启用开关；新建会话时只给启用的、按用户的顺序。排序、诊断、装指定版本、查最新发布没做。每个 agent 的环境变量可以逐条加、改、删（名字像密钥的值不回显） |
| 6.2 | 各 agent 的专属配置面板（Codex、OpenCode、Pi、Kimi、Cursor、DeepSeek、Qoder、CodeBuddy、Antigravity、Hermes、Cline、OpenClaw） | `settings/*-config-panel`、`codex-model-list-editor`、`opencode-*` | `acp_update_agent_config`、`acp_update_*_config`、`opencode_*`、`codex_*_device_code`、`acp_antigravity_login_*` | 表单 | 进行中。设置页多了「配置管理」一栏：选一个智能体，直接看和改它自己的配置文件（Claude Code、Gemini、Cursor、Qoder 的 JSON，Codex、Grok 的 TOML），保存前由核心校验格式；Claude Code 和 Gemini 是合并写入（这里删掉的键会从文件里删掉），其余整份写入。Codex 另有「沙箱与审批」的开关（审批策略、沙箱模式、可写工作区里是否允许联网）。登录方式由「模型供应商」页管（6.4）。Codex 另有（2026-10-19）：登录方式的显示（模型供应商 / 官网订阅已登录 / 自定义接口 / 未登录）、用 ChatGPT 账号登录（设备码，令牌只在核心里，未对真账号验证）、四个开关（WebSocket、Skills、默认模式下允许提问、Fast）。CodeBuddy（API Key、海外 / 中国 / iOA / 私有化部署）和 DeepSeek（端点、API Key）各有一张环境变量表单（2026-10-19）。Kimi Code 有完整的表单（API Key / 账号登录、六种供应商类型、接入点、模型和「测试并获取模型」、上下文、推理档位、凭据位置、整份改写，2026-10-19）。Pi 的配置和运行时（供应商、模型、思考档位、Key、自定义供应商和推理声明、默认或自定义 pi 命令和目录、pi 二进制的检测安装卸载、项目信任列表、Pi 报的模型档位，2026-10-19）。Antigravity（四种认证方式和凭据、写进它的 settings.json、无浏览器登录、退出登录、残留临时文件清理，2026-10-19）。Hermes（39 家供应商分组、Key、模型、地址、在终端里跑它的交互式设置、整份改写 config.yaml，2026-10-19）。Cline（三组供应商、Key、模型、地址，Cline 自己的登录给出 `cline auth` 命令，写进它的 `providers.json`，别家条目保留）和 OpenClaw（Gateway 地址、Token、Session Key）各有一张表单（2026-10-19）；旧版 Cline 面板下面那个 JSON 文本框没做，它的内容就是这四个字段。DeepSeek 的模型列表在它的环境变量表单下面（增删改、图片支持和上限、按 agent 的规则检查、固定 / 退回代理默认，2026-10-19）。各智能体的结构化面板（OpenCode 的多供应商，Codex「自定义接口」方式，Cursor 的登录状态和模型列表）没做。Grok（权限模式、推理级别、自动压缩、账号 / API Key / 自带端点）和 Cursor（沙箱、允许和拒绝规则）各有一张表单（2026-10-19）。Codex 供应商的模型列表编辑器在「模型供应商」页（6.4）|
| 6.3 | 自定义 ACP agent 与注册表 | `settings/add-custom-agent-dialog` | `acp_list_custom_agents`、`acp_save_custom_agent`、`acp_fetch_registry_catalog`、`acp_add_registry_agent` | — | 进行中。设置页「智能体」下面的「添加自定义智能体」：手动填写（ID、名称、版本、启动方式 npx / uvx / binary、分发信息 JSON、版本查询命令、MCP 支持），编辑、移除（先确认）。从公开 ACP 注册表里挑选、图标、技能目录的声明没做 |
| 6.4 | 模型供应商 | `settings/model-provider-settings` | `list_model_providers` 等 4 个 | — | 进行中。设置页「模型供应商」：列表（可按智能体筛）、添加、编辑（密钥留空即不变）、删除（先确认；有智能体在用时拒绝并说出是谁）。Claude Code 的供应商可填主模型、推理模型、各档默认模型和自定义模型项；Gemini 填一个模型名。Codex 的供应商是一份模型列表（2026-10-19）：官方模型可去掉、再加回，可加自己的模型（GPT 或「OpenAI 兼容」模板、id、显示名、上下文、基础模板），可设默认，存的格式和旧版前端一字不差；「从 codex 刷新」只有程序本身能点。旧版「高级」里那十几个字段没做。三种智能体的供应商都可以直接「启用 / 停用」（绑定和解绑） |
| 6.5 | MCP：本地扫描、市场、安装、按 agent 开关 | `settings/mcp-settings` | `mcp_*` 8 个 | — | 进行中。设置页「MCP」一栏：扫描各 agent 配置里的服务器、按 agent 开关、新建、改 JSON、卸载（先确认）、读不了的配置给出警告。市场（搜索、安装）没做 |
| 6.6 | 技能：各 agent 的技能、自定义技能、技能与 agent 的矩阵 | `settings/skills-settings`、`custom-skills-settings`、`skill-agent-matrix` | `acp_*_agent_skill`、`custom_*` 10 个 | — | 进行中。设置页「Skills」：选智能体（内置的、已启用的），看它自己的技能或某个打开的文件夹里的技能；搜索；点开一个看元信息和 Markdown 预览；编辑保存；新建（按该智能体的模板起头，名字由核心校验）；删除（先确认）；智能体自带的技能标「系统」、只读。Codeg 自己管理的自定义技能在「技能包」页（6.7）。技能与智能体的整张矩阵（批量开关）、从智能体导入没做 |
| 6.7 | 技能包 | `settings/skill-packs-settings` | 同 6.6 及第 12 组 | — | 进行中。设置页「技能包」，三个标签：专家（14 个）、科学研究（13 个）、自定义。左边搜索和列表（名字按界面语言），右边是选中的技能：每个智能体一个开关（开 = 在它的技能目录里放一个指向共享库的链接），同名目录或别处的链接挡着时照核心的说法标出来、不覆盖；下面是 SKILL.md 预览。自定义的可以新建、编辑、复制为新技能、删除（先确认）、从文件夹导入。办公工具那一页、批量开关、从智能体导入、打开中央目录没做 |
| 6.8 | 外观：主题、字体、自定义 CSS、背景 | `settings/appearance-settings`、`font-settings-section`、`custom-css-dialog` | `update_appearance_mode`、`background_*` | 自定义 CSS 在原生端没有对应物，需要替代方案 | 进行中。明暗主题已做；字体已做（界面、代码、终端各选字体和字号，只用系统已装的字体）。连字和换行开关、内置字体预设、自定义 CSS、背景没做 |
| 6.9 | 通用：语言、关闭行为、通知与提示音 | `settings/general-settings`、`close-behavior-settings`、`desktop-notification-settings`、`notification-sound-settings` | `*_system_language_settings`、`*_system_close_behavior_settings`、`send_notification`、`notification_identity` | 播放提示音 | 进行中。语言（十种，立即生效并保存）、关闭按钮行为（退出或最小化到托盘）、桌面通知开关和测试通知已做。「每次询问」的关闭方式、按事件细分的通知、提示音没做 |
| 6.10 | 快捷键 | `settings/shortcut-settings` | — | — | 完成。设置页「快捷键」一栏列出全部键位；十七个动作可以改键（点按钮后按下新的组合键，Esc 放弃）、单个恢复默认、全部恢复默认；和别的动作冲突或不像快捷键的会被拒绝并说明；改动立即生效并保存。切换到第 N 个标签等几样固定的只列出不给改。发送消息和换行的键没有做成可改的 |
| 6.11 | 系统：代理、终端、自启动、渲染 | `settings/system-network-settings` | `*_system_proxy_settings`、`*_system_autostart_settings` | S9。渲染设置是 WebKit 专用，不做 | 进行中。默认终端（系统默认或自定义路径）、网络代理（开关、地址、不走代理的地址）、开机自启（只在安装版里提供）已做。「给 agent 的命令强制上色」开关没有界面；渲染模式是 WebKit 的事，不需要 |
| 6.12 | 版本控制：git 路径、GitHub / GitLab / Gitea 账号与令牌 | `settings/version-control-settings`、`add-git-account-dialog` | `detect_git`、`get_git_settings`、`validate_*_token`、`save_account_token` | S11 | 进行中。设置页「版本控制」：显示检测到的 git（版本、路径）；账号列表，添加 GitHub / GitLab / Gitea 账号（令牌先向服务器验证，列出用户名和权限范围）或普通 Git 服务器账号（地址、用户名、密码），设为默认，删除（先确认）。自定义 git 路径、更新已有账号的令牌的专门入口（现在是同服务器同用户再登一次）、「生成令牌」的跳转没做 |
| 6.13 | 日志：级别、实时查看、打开目录 | `settings/logs-settings` | `get_log_settings`、`get_recent_logs`、`list_log_files`、`read_log_file` | `logs://appended`，虚拟列表 | 进行中。设置页「运行日志」一栏：记录级别、最近 500 条（按级别筛、手动刷新）、日志文件列表、打开文件夹。搜索、按模块覆盖、实时滚动没做 |
| 6.14 | 协作（委托）设置、codeg-mcp 工具组开关 | `settings/collaboration-settings`、`delegation-settings`、`agent-tools-settings` | `*_delegation_settings`、`set_codeg_mcp_tool_group`、各 `*_settings` | — | 进行中。设置页「会话内工具」：委派、实时反馈、提问、会话信息、自动化、任务看板六个开关。委托深度、各 agent 作为子 agent 时的默认配置、结果缓存上限没做；浏览器、桌面两组原生端不提供 |
| 6.15 | 浏览器设置 | `settings/browser-settings` | `browser_set_host_rules` 等 | — | 换了做法，完成。见 9.5：设置页「浏览器操作」是 BrowserSkill 的检测和给 agent 装 skill；内嵌浏览器的那些设置（链接在哪开、浏览数据、标签页承载方式）不适用 |
| 6.16 | computer use 设置 | `settings/computer-use-settings`、`computer-settings` | `get_computer_tools_settings` 等、`computer_driver_*` | — | 暂不做，见 9.9 |
| 6.17 | 聊天渠道、专家、科研、office 工具、快捷消息 | 见第 10、12、13 组 | — | — | 未开始 |
| 6.18 | 发行说明 | `settings/release-notes` | `app_update_state` | 随自动更新一起定 | 未开始 |

## 7. 多智能体协作、待办任务、自动化

| # | 功能点 | 前端参照 | 后端接口 | 事件 | 原生能力 | 状态 |
|---|---|---|---|---|---|---|
| 7.1 | `@` 多个 agent 并行开工，子智能体卡片实时填充 | `message/delegation-*`、`collab-agent-card`、`delegated-sub-thread`、`chat/sub-agent-overlay` | `acp/delegation/`（经 `codeg-mcp`） | `acp://event` | — | 进行中。子 agent 的卡片（谁、状态、任务、结果）挂在那次工具调用下面，实时更新；能点开子会话。`@` 提及、子 agent 的输出实时内嵌、取消与恢复、重启后从历史重建卡片没做 |
| 7.2 | codeg-mcp 服务状态与重启 | `layout/status-bar-mcp` | `get_codeg_mcp_service_status`、`start_codeg_mcp_service` | — | — | 完成。伴生程序随构建放在可执行文件旁边，监听随启动拉起；状态栏显示状态，监听停了可以从菜单里重新启动 |
| 7.3 | 待办任务看板与列表 | `tasks/tasks-page`、`board-columns`、`task-list` | `work_task_list`、`work_task_reorder` | `task://changed` | 看板，拖拽 | 进行中。侧栏底部「待办任务」一页：四列看板（待办、进行中、等你处理、已完成），卡片上有状态、文件夹、改动量、来源条目、定时。可以切到列表视图（按最近更新排，按状态筛）；「显示已归档」把收起来的任务也列出来，可以取消归档。任务正在跑的时候打开它的会话，看到的是实时输出。拖动排序、「显示已取消」的单独开关、全部归档没做 |
| 7.4 | 任务的新建、编辑、定时、模板、目录级设置 | `tasks/task-editor-dialog`、`task-schedule-dialog`、`task-settings-dialog` | `work_task_create`、`work_task_schedule`、`work_task_template_*`、`work_task_settings_*` | `task://changed` | — | 进行中。新建和编辑（标题、任务描述、智能体、文件夹、基准分支；只给项目文件夹，不给 worktree）；没开始的任务才能改。模板：把表单里的内容存成模板，以后点一下填回表单，可删除。定时开始（输入时间或点预设，可清除）。任务设置（右上「任务设置」）：全局默认或某个文件夹单独配置；默认智能体、自动处理、最大并发、自动压缩阈值和压缩命令、合并策略、自动合并、合并后删不删 worktree、预检命令、worktree 位置、初始化命令、五个阶段各自的补充提示词。每个智能体的模式和配置项、从命令列表里选预检命令没做 |
| 7.5 | 任务的启动、重试、取消、退回 | `tasks/task-actions`、`task-restart-dialog`、`task-cancel-dialog` | `work_task_start`、`work_task_retry`、`work_task_cancel`、`work_task_return` | `task://changed` | — | 进行中。开始、取消、失败后重试、取消后重新排队、验收时退回（带一段说明，在同一会话里接着做）都有；重试和重新排队时不能补充说明，取消时不能填原因 |
| 7.6 | 验收：看 diff、合并、发 PR、完成、清理 | `tasks/task-acceptance`、`task-merge-dialog`、`task-deliver-pr-dialog`、`task-complete-dialog` | `work_task_diff`、`work_task_changed_files`、`work_task_merge`、`work_task_deliver_pr`、`work_task_complete`、`work_task_cleanup` | `task://changed` | diff 视图 | 进行中。验收时看改了哪些文件和每个文件的 diff；合并（填提交信息，默认是任务标题；合并后删 worktree）；不合并直接完成；归档；删除（先确认，有 worktree 的可以选是否一并删除；worktree 里有没提交的东西时核心不让删，取消勾选后只删任务）。从仓库面板建的任务多一个「创建 PR / 推回该 PR」：议题的任务填 PR 标题、可选草稿；拉取请求的任务推回它原来的分支；交付后可选删 worktree；成功后给出链接。合并排队的修改、预检命令的红绿灯、清理失败的重试没做 |
| 7.7 | 任务详情与执行记录 | `tasks/task-detail-sheet`、`task-transcript-dialog` | `work_task_get`、`work_task_events` | — | — | 进行中。右侧详情：状态、智能体、文件夹、分支、计划开始时间、来源条目（可在浏览器打开）、任务描述、智能体最后说的话、出错原因；「查看会话」打开任务的会话；「推进记录」按时间列出这个任务经历的每一步（创建、状态变更、启动配置、智能体结论、合并、回写评论等）。token 用量没做 |
| 7.8 | 自动化：列表、编辑、cron、模板、立即运行、运行记录 | `automations/` | `automation_*` 11 个 | `automation://changed` | cron 编辑器 | 进行中。侧栏底部「自动化」一页：列表、新建和编辑（名称、提示词、智能体、文件夹、手动或按计划、cron 和三个预设、下次运行时间的预览、是否每次新建 worktree）、立即运行、取消运行、运行历史、打开某次运行的会话、启用停用、删除（先确认）。模板、计划生成器、每个智能体的模式和配置项、指定分支、「任务入队」动作、按文件夹筛选没做 |
| 7.9 | 在对话里创建自动化和任务 | `message/codeg-mcp-tool-card` | `*_chat_authoring_settings` | `chat-authoring-settings://changed` | — | 完成。设置页「会话内工具」多了「创建自动化」「创建待办任务」两个开关（默认关）；打开后 agent 调用这两个工具时，对话里各显示成一行卡片。建出来的东西在「自动化」「待办任务」页里 |

## 8. Forge 集成

| # | 功能点 | 前端参照 | 后端接口 | 原生能力 | 状态 |
|---|---|---|---|---|---|
| 8.1 | Issue 和 PR 列表、筛选、标签 | `forge/forge-page`、`forge-issue-row` | `folder_forge_remote`、`forge_list_issues`、`forge_tab_count`、`forge_list_labels` | 虚拟列表 | 进行中。主区的「仓库面板」页（侧栏底部、命令面板都能进）：选一个打开的文件夹，按它 `origin` 远程找到仓库（GitHub / GitLab / Gitea）；议题和拉取请求两个标签，各带数量；按状态（开启中 / 已关闭 / 全部）、「指派给我」、标签（仓库自己的标签，可多选）、搜索（回车才发请求）筛选，排序，翻页；每行有状态、标签（带颜色）、作者、更新时间、评论数。没有账号时用上游的话提示并给出「添加账号」。每页条数、头像没做 |
| 8.2 | 详情、评论、改状态、新建 Issue | `forge/forge-issue-detail-sheet`、`forge-new-issue-dialog` | `forge_list_comments`、`forge_create_comment`、`forge_set_item_state`、`forge_create_issue` | Markdown | 进行中。点一行在列表旁边打开：描述（Markdown）、评论（一次二十条，可加载更多）、以谁的身份评论、发表评论（显示的是服务器存下的那条）、关闭和重新打开（先确认；显示的是服务器返回的状态）、在浏览器中打开；新建议题（标题必填，建好后直接显示它）。新建议题时选标签没做 |
| 8.3 | PR 的改动文件与合并 | `forge/forge-issue-detail-sheet` | `forge_change_detail`、`forge_change_files`、`forge_merge_options`、`forge_merge_change` | diff 视图 | 完成。打开一条拉取请求时，详情里多一块：从哪个分支合并到哪个分支（来自 fork 的会写明）、文件数和增删行数、能否合并（可以 / 有冲突 / 还在检查）、检查项（几项通过、失败、进行中，逐项列出）；「对话 / 文件更改」两个标签，文件列表第一次点开才去取，每个文件点一下展开它的改动（按增删着色）；合并按钮旁可选仓库允许的合并方式，点了先确认，合并请求带上当时看到的那个提交。草稿、有冲突的、已合并的不给合并 |
| 8.4 | 从 Issue 起任务 | `forge/forge-start-dialog` | `work_task_create_from_forge`、`work_task_lookup_by_source` | — | 完成。打开的议题或拉取请求上有「处理」：选处理方式（议题：直接修复 / 先出方案；拉取请求：评审并修复 / 仅评审）、哪个智能体、补充说明、完成后是否回写评论，创建一个待办任务（到看板里开始）。已经有任务在处理这一条时先说明，要「仍要新建」才再建；已合并的拉取请求不给建。有任务的条目在列表里标出任务状态，详情里有「在看板中查看任务」 |
| 8.5 | Forge 账号与面板设置 | `forge/forge-settings-dialog`、`settings/add-forge-account-dialog` | `forge_identity`、`forge_settings_get`、`forge_settings_set` | S11 | 完成。账号用的是「设置 → 版本控制」里存的那些（6.12），面板缺账号时直接带过去。面板右上的「面板设置」：作用域（全部文件夹 / 当前文件夹，文件夹可以跟随全局或单独配置）、议题和拉取请求各自的默认处理方式、默认是否回写评论、常驻提示词（所有场景一段，四种处理方式各一段）。和旧版存在同一个键下，互相读得到 |

## 9. 内置浏览器与 computer use

内置浏览器的 40 个命令都只有桌面壳版本，直接操作 WebKitGTK（`src-tauri/src/browser/`，2.3 万行，整个模块挂在 `tauri-runtime` 下）。Linux 上它现在就是独立的顶层窗口（`browser/surface_window.rs`）。方案待评估：放进按需启动的辅助进程，主进程不加载 WebKit。

| # | 功能点 | 前端参照 | 后端接口 | 事件 | 原生能力 | 状态 |
|---|---|---|---|---|---|---|
| 9.1 | 浏览器标签、导航、前进后退、刷新、停止 | `browser/browser-toolbar`、`browser-tab-view`、`browser-surface-host` | `browser_open_tab`、`browser_navigate`、`browser_go_back` 等 | `browser://state`、`browser://closed` | WebKit 辅助进程 | 不做（2026-10-09 定的方向）：原生端不内嵌浏览器，见 9.5 |
| 9.2 | 页内查找、开发者工具、下载、弹窗处理 | `browser/browser-find-bar` | `browser_find`、`browser_open_devtools`、`browser_list_downloads` | `browser://download`、`browser://popup` | 同上 | 不做（2026-10-09 定的方向）：原生端不内嵌浏览器，见 9.5 |
| 9.3 | 设备模拟与自定义尺寸 | `browser/browser-device-*` | `browser_set_window_viewport`、`browser_set_bounds` | — | 同上 | 不做（2026-10-09 定的方向）：原生端不内嵌浏览器，见 9.5 |
| 9.4 | 截图标注、选取元素交给 agent | `browser/browser-screenshot-markup`、`browser-page-handoff` | `browser_page_capture`、`browser_pick_element` | — | 图片标注 | 不做（2026-10-09 定的方向）：原生端不内嵌浏览器，见 9.5 |
| 9.5 | agent 操作浏览器：快照、点击、执行脚本、授权确认 | `browser/browser-agent-access`、`browser-eval-confirm` | `browser_agent_*` 6 个、`browser_eval_decide` | `browser://agent-activity`、`browser://agent-grant`、`browser://eval-request` | 同 9.1 | 换了做法，完成。agent 通过腾讯的 BrowserSkill（`bsk`）借用你已登录的 Chrome / Edge，授权和确认由它的浏览器扩展负责。设置页「浏览器操作」：检测 `bsk` 和版本、`bsk doctor`、列出它认识的各个 agent 并给选中的装上或更新它的 skill。`bsk` 本身和浏览器扩展不由 Codeg 安装。没在装了真 `bsk` 的机器上试过 |
| 9.6 | 识别终端里的开发服务地址并打开 | `browser/browser-service-bridge` | `browser_list_services` | `browser://service-detected` | — | 未开始。终端里的网址已经可以点开（交给系统浏览器）；识别开发服务并列出来没做 |
| 9.7 | 浏览器数据与站点规则 | `settings/browser-settings` | `browser_clear_data`、`browser_set_host_rules`、`browser_remove_profile` | `browser://egress`、`browser://navigation-blocked` | — | 不做（2026-10-09 定的方向）：原生端不内嵌浏览器，见 9.5 |
| 9.8 | 文档预览（HTML、office） | `files/doc-guest-preview` | `browser_doc_open`、`browser_doc_state` | `browser://doc-state` | 同 9.1 | 未开始。没有内嵌浏览器，HTML 和 office 文档的预览要另想办法（交给系统程序打开已经有了） |
| 9.9 | computer use：驱动安装、权限、状态 | `settings/computer-use-settings` | `computer_driver_info`、`computer_driver_install`、`computer_status` | `computer://driver`、`computer://backend-status` | — | 暂不做（2026-10-09）。旧版靠 X11 帮助进程，Wayland 下本来就受限；将来按「命令行工具加 skill」的形状做 |
| 9.10 | computer use：选窗口共享、缩略图、撤销 | `computer/computer-window-picker`、`layout/status-bar-computer` | `computer_list_shareable_windows`、`computer_share_window`、`computer_window_thumbnail`、`computer_revoke_all` | `computer://state`、`computer://agent-grant` | — | 暂不做（2026-10-09）。旧版靠 X11 帮助进程，Wayland 下本来就受限；将来按「命令行工具加 skill」的形状做 |
| 9.11 | computer use：操作指示条与动作标记 | `computer/computer-indicator`、`computer-marker`、`app/computer-indicator`、`app/computer-marker` | `computer_indicator_fit`、`computer_stop` | `computer://marker`、`computer://agent-activity` | 透明、置顶、鼠标穿透的浮层 | 暂不做（2026-10-09）。旧版靠 X11 帮助进程，Wayland 下本来就受限；将来按「命令行工具加 skill」的形状做 |
| 9.12 | computer use：全局停止键 | — | `computer_stop_key_status` | `computer://stop-key` | S10 | 暂不做（2026-10-09）。旧版靠 X11 帮助进程，Wayland 下本来就受限；将来按「命令行工具加 skill」的形状做 |

**computer use 在 Wayland 下的现状（读代码得出，尚未实测）**

- 实际干活的是外部驱动 `cua-driver-rs` 0.32.0（`computer/driver.rs`），由 `codeg-computer-helper` 拉起。它在 Wayland 会话里能列出、截取、操作哪些窗口，取决于驱动本身，要等做到这一组时实测。
- 辅助程序里补充驱动信息的部分只在 X11 会话生效：哪些窗口最小化了、哪些在别的虚拟桌面、当前按住了哪些修饰键（`x11win.rs`、`keystate.rs`）。判断条件是有 `DISPLAY` 且没有 `WAYLAND_DISPLAY`，所以在这台机器上一直是关的。
- 「共享整个屏幕」在 Linux 上本来就不提供。
- 现有 Tauri 版虽然经 XWayland 运行，但会话仍是 Wayland，上面这些限制它同样有。也就是说原生端沿用同一个辅助程序，能力与现有版本持平，不会更差，但也不比 X11 会话下完整。

## 10. 聊天渠道

| # | 功能点 | 前端参照 | 后端接口 | 事件 | 状态 |
|---|---|---|---|---|---|
| 10.1 | 渠道列表、新建、编辑、删除、连接、测试 | `settings/chat-channel-settings`、`channel-list-tab`、`add-chat-channel-dialog` | `list_chat_channels` 等、`connect_chat_channel`、`test_chat_channel` | `chat-channel://status` | 已做（2026-10-14）。设置页「消息渠道」：Telegram（Bot Token、Chat ID、话题群模式）、飞书（App ID、App Secret、Chat ID）、微信（扫码）；新建、编辑（连着时不能改）、启用停用（停用先断开）、连接断开、测试连接、删除（先问）；状态灯随 `chat-channel://status` 更新；每日报告和推送时间。后台 B13 只在程序本身里启动。只对着测试自己的假 iLink 验证过，真的 Telegram / 飞书 / 微信没试过 |
| 10.2 | 渠道令牌 | 同上 | `save_chat_channel_token`、`get_chat_channel_has_token` | — | 已做（2026-10-14）。掩码输入，交给核心存（安装版进系统钥匙串），列表只显示「未设置令牌」；编辑时不填就保留 |
| 10.3 | 微信扫码登录 | `settings/weixin-qrcode-dialog` | `weixin_get_qrcode`、`weixin_check_qrcode` | — | 已做，未验证（2026-10-14）。微信渠道连接失败时、或点「扫码登录」时在那一行下面显示二维码，2 秒问一次，5 分钟过期可刷新，确认后自动连接。二维码只能向微信自己要（核心里写死），测试拿不到，只测了「被拒时」的那条路；要你用真微信试 |
| 10.4 | 命令前缀、事件过滤、webhook、消息语言 | `settings/channel-commands-tab`、`channel-events-tab`、`channel-other-tab` | `*_chat_command_prefix`、`*_chat_event_filter`、`*_chat_event_webhooks`、`*_chat_message_language` | — | 已做（2026-10-14）。指令页：前缀（1–3 个非字母数字）和内置指令列表；事件页：五种事件的开关（「用户消息」默认关）、webhook 的增改删和开关、请求格式和五种事件的示例；其他页：十种消息语言 |
| 10.5 | 渠道消息记录 | `settings/channel-list-tab` | `list_chat_channel_messages` | — | 已做（2026-10-14）。每个渠道一行「消息记录」，展开看最近 30 条：时间、收到/发出、类型、第一行内容、失败原因（旧版前端其实没有显示它） |

## 11. 无限画布

| # | 功能点 | 前端参照 | 后端接口 | 事件 | 原生能力 | 状态 |
|---|---|---|---|---|---|---|
| 11.1 | 画板列表、新建、改名、删除 | `canvas/canvas-board-list`、`canvas-board-dialogs` | `canvas_list_boards` 等 4 个 | `canvas-board://changed` | — | 未开始 |
| 11.2 | 画布：平移、缩放、框选、拖动、分区 | `canvas/canvas-view`、`canvas-model` | `canvas_list_nodes`、`canvas_move_nodes`、`canvas_group_into_region`、`canvas_detach_member` | `canvas://changed` | 自绘画布 | 未开始 |
| 11.3 | 节点：会话卡片、会话详情、文件、便签、分区、终端 | `canvas/nodes/` | `canvas_create_node`、`canvas_update_node`、`canvas_delete_nodes` | `canvas://changed` | 画布里嵌入消息列表和终端 | 未开始 |
| 11.4 | 画布内的对话抽屉 | `canvas/canvas-conversation-drawer` | 同第 1 组 | — | — | 未开始 |

## 12. 专家、科研、办公工具

| # | 功能点 | 前端参照 | 后端接口 | 状态 |
|---|---|---|---|---|
| 12.1 | 专家技能：列表、查看、挂到各 agent | `settings/experts-settings` | `experts_*` 8 个 | 已做（在「技能包」页，见 6.7）。按类别分组显示、对话里的专家命令菜单（1.4）没做 |
| 12.2 | 科研技能 | `settings/science-settings` | `science_*` 8 个 | 已做（同上） |
| 12.3 | office 工具：检测、安装、技能同步 | `settings/office-tools-settings` | `officecli_*` 12 个 | 未开始 |
| 12.4 | office 文档实时预览 | `files/office-preview` | `start_office_watch`、`stop_office_watch`、`officecli_render_html` | 未开始 |

## 13. 用量统计、项目启动器、备份与配置同步、快捷消息

| # | 功能点 | 前端参照 | 后端接口 | 事件 | 原生能力 | 状态 |
|---|---|---|---|---|---|---|
| 13.1 | 用量看板：筛选、图表、同步 | `token-usage/` | `token_usage_report`、`token_usage_facets`、`token_usage_sync` | `token-usage-sync://progress` | 图表 | 进行中。「Token 用量」页：时间范围、总量和四种 token 的构成、按天趋势、按智能体 / 模型 / 文件夹分布、消耗最高的会话、手动刷新统计。筛选、粒度、对比、热力图、全量重建没做 |
| 13.2 | 用量分享卡片 | `token-usage/share-card` | — | — | 离屏渲染成图 | 未开始 |
| 13.3 | 项目启动器：shadcn、hyperframes | `project-boot/`、`app/project-boot` | `detect_package_manager`、`create_shadcn_project`、`create_hyperframes_project` | `folder://open-in-workspace` | shadcn 预览现在是网页，需要替代方案 | 未开始 |
| 13.4 | 备份与恢复 | `settings/backup-settings` | `backup_*` 11 个：9 个的逻辑在 web handler 里，`backup_create` 只有桌面壳版本，`backup_create_ticket` 是 web 专用 | `backup://progress` | S5 | 进行中。设置页「备份与恢复」。备份：选保存位置、是否包含各智能体的会话记录、可选口令（要输两遍；没有口令时提示归档里的密钥是明文）。恢复：选文件、有口令的先解锁、看备份详情（时间、版本、是否兼容），确认后暂存，**下次启动时生效**（核心在打开数据库之前替换，并先给当前数据做快照）；暂存后可以放弃；备份里的会话记录可以不恢复或恢复到旁路目录。恢复前快照可以回退。「恢复到各 CLI 的原始位置」、进度条和取消、暂存后自动重启没做 |
| 13.5 | 配置同步（WebDAV） | `settings/config-sync-settings`、`data-sync-settings` | `config_sync_*` 15 个 | `config-sync://status` | S5 | 未开始 |
| 13.6 | 快捷消息 | `settings/quick-messages-settings` | `quick_messages_*` 5 个 | — | — | 进行中。设置页「快捷消息」一栏：新建、修改、删除；输入框旁的下拉把选中的一条放进输入框。拖动排序、搜索没做 |

## 14. 桌宠

| # | 功能点 | 前端参照 | 后端接口 | 事件 | 原生能力 | 状态 |
|---|---|---|---|---|---|---|
| 14.1 | 桌宠窗口：精灵动画、随 agent 状态变化、拖动、右键菜单 | `app/pet`、`lib/pet/` | `open_pet_window`、`pet_get_current_state`、`pet_read_spritesheet`、`pet_save_window_state`、`pet_show_context_menu` | `pet://state`、`pet://oneshot`、`pet://menu-action` | 透明、置顶的浮层，精灵动画 | 未开始 |
| 14.2 | 桌宠面板：活动会话列表 | `app/pet-panel` | `toggle_pet_panel`、`pet_list_active_sessions` | `pet://sessions`、`pet://active-changed` | 浮层 | 未开始 |
| 14.3 | 桌宠管理：添加、编辑、导入 Codex 桌宠、市场 | `settings/pet-manager-section`、`pet-editor`、`pet-importer`、`pet-marketplace-dialog` | `pet_list`、`pet_add`、`pet_update_meta`、`pet_import_codex`、`pet_marketplace_*` | — | — | 未开始 |

## 暂不做

用户目前不需要。核心里的相关代码保留不动，原生端不实现、不启动、不提供入口，也不为它预先写任何东西。

| 功能 | 涉及 | 状态 |
|---|---|---|
| 独立服务器 `codeg-server` 与 Docker 部署 | `src/bin/codeg_server.rs`、`Dockerfile` | 暂不做 |
| 桌面进程内嵌的 web 服务 | `web/mod.rs` 的 `start_web_server` 等 5 个命令 | 暂不做 |
| web 服务设置页 | `settings/web-service-settings`、`app/settings/web-service` | 暂不做 |
| 令牌登录页 | `app/login` | 暂不做 |
| 手机和浏览器访问 | `components/connection/`、`lib/transport/` 的 web 部分 | 暂不做 |
| 远程工作区（RemoteWorkspace） | `commands/remote_proxy.rs`、`commands/remote_workspace.rs`、`layout/remote-workspace-manage-dialog`、`layout/workspace-upload-dialog` | 暂不做 |
| web 模式的目录浏览器 | `shared/directory-browser*`、`server-file-browser-dialog` | 暂不做（原生端用系统对话框） |

## 不做

| 功能 | 原因 |
|---|---|
| macOS、Windows 支持 | 已定只做 Linux。相关代码不删 |
| 沿用上游的自动更新通道 | 会把这个 fork 覆盖成官方 Tauri 版。更新形式另行决定 |
| WebKit 渲染模式设置 | 原生端没有 webview |
| 打 AppImage | 故障一的诱因之一 |

## 每个里程碑的必查项

| 检查 | 做法 |
|---|---|
| 原生 Wayland | 去掉 `DISPLAY` 能启动；窗口不在 `xlsclients` 里 |
| 最大化、还原、平铺、跨屏、改缩放 | 内容正确重排，文字清晰（故障二） |
| 中文输入 | fcitx5 下预编辑、候选窗位置、中英混排 |
| 空闲 CPU | 接近 0 |
| 内存 | 对照 `PROGRESS.md` 里的基线和目标 |
| 启动递归防护 | 带着 `ARGV0`、`APPIMAGE`、`APPDIR` 启动，不应递归，子进程环境里不应有它们（故障一） |
| 上游构建 | `docs/native/tools/check-core.sh --all` 通过 |
