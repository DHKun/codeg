# 对上游文件的改动

原生端要求尽量不动 `src-tauri/` 里上游维护的文件。这里逐条记下每一处改动：改了什么，为什么，合并上游时怎么处理。

## 总的做法

原生端需要的东西如果在核心里是 `pub(crate)`，**不去改它原来的可见性**，而是在 `src-tauri/src/native_api.rs` 里加一个 `pub` 的包装函数。这个文件是我们新增的，上游没有，所以不会冲突。上游文件里只多了一行 `pub mod native_api;`。

这样做的好处：上游如果改了被包装函数的签名，`native_api.rs` 会编译失败，合并时立刻就能发现，而不是悄悄地行为不一致。

核心里有 62 个 `_core` 函数是 `pub(crate)` 的（另外 292 个是 `pub`），后面用到哪个就在 `native_api.rs` 里包哪个。

## 改动清单

| # | 文件 | 改动 | 原因 | 合并上游时 |
|---|---|---|---|---|
| 1 | `src-tauri/src/lib.rs` | 在 `pub mod models;` 后面加了一行 `pub mod native_api;` | 注册下面这个新模块 | 这一行附近如果冲突，保留双方即可 |
| 2 | `src-tauri/src/native_api.rs` | **新文件** | 见下 | 上游没有这个文件，不会冲突。编译失败说明上游改了某个被包装的函数，按新签名调整包装 |
| 3 | `CLAUDE.md`、`AGENTS.md`，新加的 `GEMINI.md` | 在前两个文件末尾各加了一节「原生桌面端（`native/`）」，其中指向 `docs/native/HANDOFF.md`；`GEMINI.md` 是指向 `AGENTS.md` 的符号链接（2026-10-14） | 任务说明要求补上原生端的构建和检查命令；交接给别的 AI 时，Claude Code、Codex、Gemini CLI 各读各的文件名 | 加在最后，上游改前面的内容不会冲突。上游若在末尾也加了新节，两边都保留 |
| 4 | `src-tauri/Cargo.toml` | 新增 feature `os-keyring = ["dep:keyring"]`；`tauri-runtime` 的列表里原来的 `"dep:keyring"` 换成 `"os-keyring"` | 让原生端也能把账号令牌存进系统密钥环（旧版存的地方），而不必把整个 Tauri 运行时带进来。用户 2026-10-09 定的 | `tauri-runtime` 那个列表上游常改：冲突时保留上游的全部条目，只确认里面是 `"os-keyring"` 而不是 `"dep:keyring"`，并保留 `os-keyring` 这个 feature 的定义 |
| 5 | `src-tauri/src/keyring_store.rs` | 27 处条件编译：`feature = "tauri-runtime"` 一律换成 `feature = "os-keyring"`（含文件末尾测试模块的那一处）。函数体一个字没动 | 同上：存哪儿由这个新 feature 决定，不再由「是不是桌面版」决定 | 上游若在这个文件里新加了 `#[cfg(feature = "tauri-runtime")]` 的函数，把它也换成 `os-keyring`；漏了的话不带 Tauri 又开了 `os-keyring` 的构建（就是原生端的安装版）会编译失败，能立刻发现 |
| 6 | `src-tauri/src/commands/folders.rs` | 两处，共多了约 6 行：`prepare_remote_git_cmd_with_remote` 和 `prepare_remote_git_cmd_for_url` 里，没有给凭据、也没有存着的账号对得上时（原来这里什么都不做），调用 `native_api::keep_git_from_asking_the_desktop` | 核心关掉了终端询问，本意是「服务器要凭据时让调用失败，由应用自己问」。但 git 放弃之前还会去问 `SSH_ASKPASS` 指的程序，桌面会话里它是有值的（KDE 是 `ksshaskpass`）：于是弹出的是桌面的对话框，调用一直挂着等人；没人看着的调用（自动化的推送）会永远挂住。见下面「第 6 条」 | 这两个函数上游偶尔会动。冲突时保留上游的写法，只要保证「没有注入任何凭据」的那个分支最后调用了这个函数 |

### 第 4、5 条改变了什么，没改变什么

- 上游的三种构建行为不变：桌面版（`tauri-runtime`）仍然带密钥环，因为它的列表里现在是 `os-keyring`；服务器版和伴生程序不开这个 feature，仍然用数据目录里的 `tokens.json`。`check-core.sh --all` 改完后 11 步全过。
- 原生端有一个同名的 feature（`native/Cargo.toml`），**默认不开**。`cargo test` 和冒烟脚本用的构建不开它，所以测试不管做什么都碰不到运行者的密钥环，令牌写在它自己的临时数据目录里；只有安装脚本的那次构建打开它。
- 令牌在密钥环里的条目名没变（服务名 `codeg`，键 `github-token:<账号 id>`），所以旧版存的令牌原生端的安装版直接读得到。

### 第 6 条改变了什么，没改变什么

- **改变的**：核心自己发起的 fetch、pull、push、clone，在没人可答（没给凭据、没有对得上的账号）时，git 的用户名密码询问不再落到 `SSH_ASKPASS` 指的桌面程序上，而是由核心自己的应答脚本用空值回答，服务器拒绝，调用以「认证失败」结束，应用再用自己的输入框去问。上游的桌面版和服务器版也是这个行为了：对它们来说，这正是那段代码注释里写的意图（「Always disable interactive prompts (prevent hanging in a GUI app)」）。
- **没改变的**：你在 git 里配的凭据助手（`credential.helper`，比如 `gh auth setup-git` 或 libsecret）照常先被问到，能答就直接成功。`SSH_ASKPASS` 本身没动，所以 SSH 远程用它问密钥口令的那条路不受影响。agent 进程和应用里的终端的环境也没动，只有核心发起的这几种调用受影响。
- 怎么知道它起作用：`native/tests/credentials.rs` 里放了一个冒充 `SSH_ASKPASS` 的脚本，只留一个记号；整条测试走完，记号没有出现。另外用普通的 git 对着同样的服务器验证过：关掉终端询问、设了 `SSH_ASKPASS` 时，git 确实会去运行那个程序。

## `native_api.rs` 里现在有什么

| 导出 | 包装的是 | 谁在用 |
|---|---|---|
| `list_all_conversations` 和 `ConversationFilter` | `commands::conversations::list_all_conversations_core` 和它的参数结构 | 侧栏会话列表 |
| `load_system_language_settings` | `commands::system_settings::load_system_language_settings` | 设置里的语言 |
| `SYSTEM_LANGUAGE_SETTINGS_KEY`、`LANGUAGE_SETTINGS_UPDATED_EVENT` | `commands::system_settings` 里同名的两个常量 | 写入语言设置并广播 |
| `verify_agent_installed` | `commands::acp::verify_agent_installed` | 连接前确认 agent 的适配器已安装。没装就提示安装，会话本身从不下载东西 |
| `build_session_runtime_env` | `commands::acp::build_session_runtime_env` | 启动 agent 进程时带的环境（服务商密钥、代理、git 凭据助手） |
| `install_agent` | 按分发方式分三路，照抄旧版设置页的做法：npm 包走 `acp_prepare_npx_agent_core`；下载的二进制走 `acp_download_agent_binary_core`（升级时先 `acp_clear_binary_cache`），再 `acp_detect_agent_local_version_core`；经 `uvx` 运行的装的是 `uv` 工具本身（`acp_install_uv_tool_core`）。都按注册表钉的版本。取代了原来只管 npm 的 `install_npx_agent` | 设置页的安装与升级；对话里「未安装」提示上的安装按钮 |
| `uninstall_agent` | `commands::acp::acp_uninstall_agent_core` | 设置页的卸载 |
| `list_agents` | `commands::acp::acp_list_agents_core` | 设置页的 agent 列表（装没装、版本、是否启用、顺序） |
| `set_agent_enabled` | **不是照抄**。旧版开关一个 agent 走的是 `acp_update_agent_preferences_core`，它要拿到这个 agent 的全部偏好（环境变量、各种配置），并顺带用它们重写 agent 自己的配置文件。原生端还没有这些的编辑界面，手里没有可靠的全量，所以只改数据库里那一列：用同一个服务（`agent_setting_service::update`），其余两列原样写回，然后发同一个事件（`emit_acp_agents_updated`，`pub(crate)`） | 设置页的启用开关 |
| `git_fetch`、`git_pull`、`git_push` | `commands::folders` 的 `git_fetch_core`、`git_pull_core`、`git_push_core`（都是 `pub(crate)`）。多带一个可选的用户名密码：给了就只用于这一次调用，没给就走应用里存的账号或 git 自己的凭据助手。`git_pull` 把核心的结果结构拆成「改了几个文件、哪些文件冲突」，`git_push` 拆成「推了几个提交、是否这次建立了跟踪」，因为那几个结构体的字段类型在包外用不上 | 「变更」面板里的抓取、更新代码、推送 |
| `load_terminal_settings`、`set_terminal_settings` | `commands::system_settings::load_system_terminal_settings`、`set_system_terminal_settings_core`（存下来、交给替 agent 执行命令行的运行时、广播） | 设置页的「默认终端」；新开终端时用哪个 shell |
| `effective_terminal_shell`、`terminal_shell_exists` | `commands::system_settings::resolve_effective_shell`、`probe_terminal_shell_path_core` | 设置页上「当前使用」那一行，以及输入的路径不存在时的提醒 |
| `AGENT_INSTALL_EVENT`、`AGENTS_UPDATED_EVENT` | `commands::acp` 里两个私有常量的值（`app://agent-install`、`app://acp-agents-updated`） | 订阅安装进度和「agent 有变化」 |
| `rename_conversation` | 三步，照抄网页端处理函数 `update_conversation_title`：`update_conversation_title_core`、`emit_conversation_upsert`（`pub(crate)`）、`sync_conversation_title_to_channels_core` | 侧栏里重命名会话 |
| `pin_conversation` | 两步，照抄网页端处理函数 `update_conversation_pinned`：`update_conversation_pinned_core`、`emit_conversation_upsert` | 侧栏里置顶和取消置顶 |
| `git_commit` | `commands::folders::git_commit_core`（`pub(crate)`） | 「变更」面板里的提交 |
| `git_clone` | `commands::folders::clone_repository_core`（`pub(crate)`），同样多带一个可选的用户名密码 | 侧栏的「克隆仓库」 |
| `set_agent_env` | 和已有的 `set_agent_enabled` 同一个做法：经 `agent_setting_service` 只写 `env_json` 一列，再 `emit_acp_agents_updated`（`pub(crate)`）。**例外**（2026-10-13 起）：这个 agent 绑着模型供应商时，改走上游的 `acp_update_agent_env_core`，带上原来的开关和供应商 id，这样供应商给的模型仍然说了算，和旧版设置页一致 | 设置页里每个 agent 的环境变量 |
| `SYSTEM_CLOSE_BEHAVIOR_SETTINGS_KEY` | `commands::system_settings` 里同名常量的值（`system_close_behavior_settings`）。那个常量只在带 Tauri 的构建里存在，这里没法引用，只能把字面量再写一遍；文件末尾有一条只在桌面构建里编译的测试，两边一旦不一致它就失败 | 读写「关闭按钮行为」 |
| `database_file_name` | `db::database_file_name`（`pub(crate)`） | 启动前判断数据目录是不是已经有别的 Codeg 在用（它们在 `<数据库文件名>.lock` 上持锁） |
| `wants_credentials` | 读核心错误的代码是不是 `AuthenticationFailed`（错误类型在核心的私有模块里，外面叫不出它的名字） | 推送、拉取、克隆被服务器以「要凭据」拒绝时，弹出凭据输入框而不是报错 |
| `keep_git_from_asking_the_desktop`（`pub(crate)`） | 不是包装：给一条 git 命令设上核心自己的应答脚本和空的用户名密码。由改动清单第 6 条的两处调用 | 见第 6 条 |
| `detect_git` | `commands::version_control::detect_git_core`（`pub(crate)`） | 设置页「版本控制」里显示本机的 git |
| `save_accounts` | 照抄桌面版命令 `update_github_accounts`（它只在带 Tauri 的构建里存在）：把账号列表序列化后写到 `github_accounts` 这个键下。键名在核心里是三个文件各自的私有常量，这里是第四处写这个字面量 | 设置页「版本控制」里添加、删除账号、设默认 |
| `load_proxy_settings` | `commands::system_settings::load_system_proxy_settings`（`pub(crate)`） | 设置页「系统」里的网络代理 |
| `set_proxy_settings` | 三步，照抄网页端处理函数 `update_system_proxy_settings`：`normalize_proxy_settings`（`pub(crate)`）、按 `SYSTEM_PROXY_SETTINGS_KEY`（`pub(crate)`）存库、`network::proxy::apply_system_proxy_settings`。没照搬的一步是通知内置浏览器换代理，那一步本来就只在 Tauri 构建里有 | 保存网络代理 |
| `spawn_terminal` | 照抄网页端处理函数 `terminal_spawn`：`prepare_credential_env`（`pub(crate)`）加 `TerminalManager::spawn_with_id`。`terminal` 整个模块是私有的，它的启动参数结构在包外写不出来，所以只能在这里组装。多了一个参数：调用方可以再加环境变量 | 终端面板里开一个 shell |
| `create_backup` | `commands::backup::core::create_backup_core`（`pub(crate)`），照桌面命令 `backup_create` 的调用方式（那个命令只在带 Tauri 的构建里存在）：在这里解析各数据分区的实际位置，归档先写到目标旁边的 `.part` 再改名。不支持中途取消 | 设置页「备份与恢复」的导出 |
| `stage_restore` | 照抄桌面命令 `backup_restore_stage`：`resolve_prepared_zip` → `stage_restore_core`（`pub(crate)`）→ `dispatch_external_after_stage`（`pub(crate)`）→ `release_source_core`。会话记录只传「不恢复」或「旁路目录」两种，不传「写回各 CLI 原始位置」 | 设置页「备份与恢复」的恢复（暂存） |
| `update_hermes_config`、`HermesConfig` | `commands::acp::acp_update_hermes_config_core`（`pub(crate)`）。`HermesConfig` 是 `HermesConfigUpdate`（`pub(crate)`）的公开镜像（2026-10-19） | 设置页「配置管理」里 Hermes 的表单 |
| `sync_antigravity_settings`、`antigravity_login_start`、`antigravity_login_finish`、`antigravity_login_cancel`、`antigravity_sign_out` | `commands::acp::acp_sync_antigravity_settings_core`、`acp_antigravity_login_start_core`、`acp_antigravity_login_finish_core`、`acp_antigravity_login_cancel_core`、`acp_antigravity_sign_out_core`（都是 `pub(crate)`，2026-10-19） | 设置页「配置管理」里 Antigravity 的表单、无浏览器登录、退出登录 |
| `pi_trust_entries`、`set_pi_trust`、`install_pi_binary` | `commands::acp::acp_pi_list_trust_entries_core`、`acp_pi_set_project_trust_core`、`acp_install_pi_binary_core` 和 `acp_uninstall_pi_binary_core`（都是 `pub(crate)`，2026-10-19） | 设置页「配置管理」里 Pi 的项目信任列表和 pi 二进制的安装卸载 |
| `update_pi_config`、`load_pi_config`、`validate_pi_command`、`PiConfig` | `commands::acp::acp_update_pi_config_core`、`load_pi_config_for_db`、`acp_validate_pi_command_core`（都是 `pub(crate)`）。`PiConfig` 是 `PiConfigUpdate`（`pub(crate)`）的公开镜像（2026-10-19） | 设置页「配置管理」里 Pi 的表单 |
| `update_kimi_config`、`fetch_kimi_models`、`KimiConfig` | `commands::acp::acp_update_kimi_code_config_and_refresh`、`acp_fetch_kimi_models_core`（都是 `pub(crate)`）。`KimiConfig` 是 `KimiCodeConfigUpdate`（`pub(crate)`）的公开镜像，逐字段照搬（2026-10-19） | 设置页「配置管理」里 Kimi Code 的表单：写配置和门控令牌、「测试并获取模型」 |
| `update_agent_config` | `commands::acp::acp_update_agent_config_and_refresh`（`pub(crate)`）。只把原生端有编辑界面的几样传进去（通用的 JSON 文本、Codex 的 `auth.json` 和 `config.toml` 文本、Codex 的模型目录、沙箱结构化设置、Grok 的 `config.toml`、Cursor 的 `cli-config.json`），其余参数一律传「不写」。2026-10-19 加了 `codex_auth_json`、`codex_model_catalog`、`grok_structured`、`cursor_structured` 四个参数 | 设置页「配置管理」：保存智能体自己的配置文件；Codex 的沙箱与审批开关、四个开关、ChatGPT 账号登录后写 `auth.json` |
| `binds_model_providers` | 不是包装：原生端给哪些 agent 绑定模型供应商。现在是能建供应商的那三种：Claude Code、Codex、Gemini | 设置页「模型供应商」里要不要给出「启用」开关 |
| `bind_model_provider` | `commands::acp::acp_update_agent_env_and_refresh`（`pub(crate)`），带上这个 agent 存着的开关和环境变量、加上供应商 id。绑定时写 agent 自己配置文件的事都是核心原有的逻辑。**Codex 多两步**：再调一次 `cascade_update_model_provider`（`pub(crate)`，就是「改了一个绑定着的供应商」时核心走的那条路），由它把 `model_provider = "codeg"`、`[model_providers.codeg]` 和 `auth.json` 里的密钥写好——旧版这些是网页前端在 Codex 面板里改文本写的，最后的结果相同；然后把 `auth.json` 里的 `auth_mode` 去掉（前端选「API Key / 模型供应商」时也去掉它），否则 Codex 仍然走 ChatGPT 登录 | 设置页「模型供应商」的「启用」 |
| `unbind_model_provider` | **不是照抄**。旧版的解绑逻辑在网页前端（选「官方订阅」时改配置文本再保存）。这里做同样的事：从存着的环境变量和 agent 自己配置文件的 `env` 里，去掉地址、密钥（两个名字照抄 `commands::acp::agent_env_keys` 的两行，那个函数是私有的）和各个模型变量（取自 `parse_provider_model`，`pub(crate)`）；写文件用 `acp_update_agent_config_core`（`pub(crate)`，值为 null 的键被删掉），写库用 `acp_update_agent_env_and_refresh`。`native/tests/settings.rs` 里绑定、改供应商、再解绑，核对文件和库都回到原样：上游哪天改了变量名，那条测试会失败。**Codex 另走一条**：它的配置是 TOML 和一个 JSON，没法用「打补丁」的办法删键。先经 `acp_list_agents_core` 读出两个文件的文本（只有它知道 Codex 的目录在哪），用 `toml_edit`（核心已有的依赖）去掉根上的 `model_provider`（仅当它是 `codeg`）、`[model_providers.codeg]`、以及和供应商给的模型相同的根 `model`，别的内容连注释一起保留；`auth.json` 把 `auth_mode` 设回 `chatgpt`、`OPENAI_API_KEY` 置空（Codex 自己用 ChatGPT 登录时就是这么写的，前端选「官方订阅」时也是这么改），登录令牌不动；再经 `acp_update_agent_config_core` 写回，并让它顺手把供应商生成的模型目录引用清掉。要拿掉的根 `model` 是绑定时写进去的那个：Codex 的供应商存的是一份模型列表，按绑定时的算法（`codex_model_catalog::default_slug_for_env`，公开的）从列表里算出默认模型再比对（2026-10-19；之前直接拿存的文本比，只对旧式的裸模型名有效）。三个改文本的小函数（`codex_auth_with_key`、`codex_auth_without_key`、`codex_config_without_provider`）在文件里有自己的单元测试 | 设置页「模型供应商」的「停用」 |

`rename_conversation`、`pin_conversation`、`set_proxy_settings`、`spawn_terminal` 这几个包装和其余的不同：它们不是把一个函数原样转出来，而是把网页端处理函数里的几步照搬了一遍（那些处理函数带着 HTTP 框架的参数，原生端调不了）。上游如果往那些处理函数里加了步骤，这里不会编译失败，要靠对照发现。删除会话没有这个问题，核心有现成的 `delete_conversation_with_cleanup_core`。

## 没有改核心、而是在原生端绕过去的地方

这些地方核心里没有可以直接调用的东西，原生端自己照着做了一份。它们不算核心补丁，但合并上游时要留意上游那边的实现有没有变。

| 原生端的位置 | 对应的上游实现 | 说明 |
|---|---|---|
| `native/src/core.rs` 的 `APPEARANCE_MODE_KEY` | `commands/windows.rs` 的 `APPEARANCE_MODE_DB_KEY` | 那个文件只在 Tauri 构建里存在。键名 `appearance_mode` 和取值 `system` / `light` / `dark` 是照抄的 |
| `native/src/core.rs` 的 `set_language_settings` | `commands/system_settings.rs` 的 `update_system_language_settings` | 上游那个函数带 Tauri 参数。原生端写同一个键、发同一个事件 |
| `native/src/core.rs` 的 `Core::boot` | `src/bin/codeg_server.rs` 的 `async_main` | 启动顺序照抄到建路由之前。上游往启动流程里加东西时，这里要跟着看要不要加 |
| `native/src/core.rs` 的 `Core::connect` | `commands/acp.rs` 的 `acp_connect`（Tauri 命令） | 上游那个函数带窗口参数。步骤照抄：算环境 → 确认已安装 → `spawn_agent`。首选模式和首选配置项取自原生端自己记的选择（见下一行） |
| `native/src/core.rs` 的 `SelectorPrefs` | `src/lib/selector-prefs-storage.ts` | 每个 agent 上次选的模式和配置项。结构相同（`modeId`、`configValues`），存的地方不同：旧版在 webview 的本地存储里，原生端在 `app_metadata` 的 `native_selector_prefs`。旧版那边对个别 agent 的旧值有修补逻辑（`healLegacyValues`），原生端没有旧值，不需要 |
| `native/src/live.rs` | `src/contexts/` 下前端的实时消息归并逻辑 | 把 `AcpEvent` 归并成界面上的条目。现在只处理文字、思考、工具调用、权限、状态、错误、模式和配置项这几类事件，其余 30 多种事件忽略。上游新增事件类型不会让它编译失败，要靠对照 `PARITY.md` 发现 |

## 观察到的核心行为（没有改）

写原生端时碰到、会影响界面但不属于本任务该改的地方。记在这里是为了以后看到同样的现象不用再查一遍。

| 现象 | 原因 | 原生端怎么处理 |
|---|---|---|
| `TurnComplete` 之后还会收到属于这一轮的文字或工具更新 | 核心的回合循环在「agent 的应答」和「排队的通知」之间随机取一个（`acp/connection.rs` 的测试注释里写明了）。agent 把最后几条通知和应答连着发出时，应答可能先被处理 | `live.rs` 在回合结束后不关闭正在接收的那段文字，迟到的内容接在原来那句后面。测试里等的是「用户最终看到的内容」，不是「回合结束」这一刻 |
| 核心宣布回合结束之后，要再过一小会儿才接受下一句话，中间发会被拒绝（`turn already in progress`） | `TurnComplete` 之后状态才回到「已连接」 | 状态没回来之前发的话先留着，回来了再发 |
| 终端输出里的汉字偶尔变成「�」 | 核心按 8 KB 一块读终端的输出，每块单独按 UTF-8 解码，一个字正好被切在两块之间就坏了。旧版同样如此 | 不处理。只在大量输出时偶发 |
| 关掉终端后，里面正在跑的程序还活着 | 核心只结束 shell 这一个进程，不管它启动的东西；读输出的线程还握着终端的另一头，所以内核也不会替它挂断 | 原生端在核心放手之后，把这个 shell 所在会话的全部进程挂断（先 SIGHUP，半秒后 SIGKILL）。shell 是靠启动时塞进环境的一个标记找到的，核心不告诉它的进程号 |
| shell 自己退出后留下一个僵尸进程 | 核心读到输出结束就把记录删了，没有等它 | 原生端知道它的进程号，顺手收掉 |
| 自定义 agent 的历史记录可能缺每轮最后一小段 | 同上。自定义 agent 的历史是核心自己记的，迟到的那几条有时没记进去。内置 agent（Claude Code 等）的历史读的是 agent 自己的会话文件，不受影响 | 不处理。实时界面上内容是全的，只有关掉重开后从历史里读才会缺 |
