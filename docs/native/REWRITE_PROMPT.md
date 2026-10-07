# 任务：为 Codeg 写一个原生 Rust 桌面端

你在 `/data/Project/codeg` 工作。这是 Codeg（多智能体编码工作台）的一个个人 fork。

## 1. 要做什么

用原生 Rust GUI 替换 Codeg 桌面端现在的「Tauri + WebKitGTK + Next.js」界面。后端核心（`src-tauri/` 里的 Rust 库）直接复用，不重写。只面向下面第 5 节描述的这一台 Linux 机器。功能上与现有桌面端对齐。

这是一个跨很多次会话的长期工程，不可能一次做完。请按第 8 节的阶段推进，并按第 13 节把进度写进仓库，保证任何一次新会话都能接着干。

## 2. 为什么做

用户很欣赏 Codeg 实现的功能，但觉得它太重、不够流畅，也不适配自己的机器。实际情况是：

- 界面是约 46 万行 TS/TSX（Next.js 16 + React 19，外加 monaco、xterm、tiptap、shiki、mermaid、xyflow 等），整个跑在 WebKitGTK 里。
- 官方 AppImage 自带一份 WebKit，启动脚本强制 `GDK_BACKEND=x11`。本机是 Wayland + NVIDIA + 1.25 倍分数缩放，于是应用只能经 XWayland 运行。
- 安装当天就出了两起故障，见第 6 节。

所以目标是：轻、快、原生 Wayland、贴合这台机器。做取舍时以此为准。「还原网页版的某个视觉细节」和「轻快」冲突时，选轻快。界面不必像素级复刻，但信息结构和操作路径应让用过原版的人不用重新学。

## 3. 已经定下的事

这些是用户做过的决定，不要重新讨论。

| 事项 | 决定 |
|---|---|
| 界面 | 原生 Rust GUI，桌面窗口里不再有 webview |
| 后端 | 复用 `src-tauri/` 现有核心，作为库在进程内直接调用 |
| 平台 | 只做 Linux。macOS、Windows 相关代码和功能不用管，也不必保持它们可用 |
| 功能范围 | 除 macOS/Windows 支持和下一行之外，现有功能全部保留 |
| 服务器模式与远程访问 | 暂时不做。包括独立服务器、桌面内嵌的 web 服务、手机和浏览器访问、远程工作区，详见第 7 节 |
| 桌宠 | 保留，但排在最后做 |
| GUI 框架 | 未定。由你在本机做原型实测后给出建议，用户拍板（阶段 1） |
| 网页前端 `src/` | 保留不删，但原生端不用它提供任何界面。它是行为参照和国际化文案的来源，删掉还会让以后合并上游处处冲突 |

## 4. 仓库现状

以下是 2026-10-07 在提交 `fe9fa637`（v0.33.0）上核实过的事实。数字用来帮你估规模，动手前请先读 `CLAUDE.md`（与 `AGENTS.md` 内容相同），里面有架构说明和检查命令。

**来源**

- `origin` 是 `https://github.com/DHKun/codeg.git`（用户的 fork）。上游是 `spacering-net/codeg`，本地还没有配这个 remote。
- 上游非常活跃：近 30 天 571 个提交，经常跟着各家 agent 的版本改适配。
- 许可证 Apache-2.0。

**后端 `src-tauri/`，约 46 万行 Rust，单个 crate（库名 `codeg_lib`）**

| 模块 | 行数 | 内容 |
|---|---|---|
| `acp/` | 12.1 万 | Agent Client Protocol 连接管理，含 `delegation/`（2.5 万，多智能体委托） |
| `commands/` | 10.2 万 | 业务逻辑。`_core` 后缀函数不依赖 Tauri |
| `parsers/` | 6.4 万 | 各 agent 的本地会话文件解析器 |
| `db/` | 2.5 万 | SeaORM + SQLite，含迁移 |
| `computer/` | 2.5 万 | computer use |
| `browser/` | 2.3 万 | 内置浏览器 |
| `web/` | 2.1 万 | Axum HTTP API + WebSocket + 静态文件 |
| `work_task/`、`forge/`、`chat_channel/` | 各 1.3–1.5 万 | 待办任务、代码托管平台集成、聊天渠道 |

- 四个二进制目标，由 feature 控制：`codeg`（`tauri-runtime`，默认）、`codeg-server`（`server-bin`）、`codeg-mcp`（`mcp-bin`）、`codeg-computer-helper`（`computer-helper`）。后三个都不依赖 Tauri。
- 核心与 Tauri 的耦合不深：488 个 `.rs` 文件里 69 个引用 `tauri-runtime`。文档记载服务器模式可以用 `--no-default-features --features server-bin` 完整编译（我没有实际编译验证，请你先跑一遍）。
- 接口面：594 处 `tauri::command` 标注，356 个 `_core` 函数，525 条 Axum 路由，191 处事件发射。
- `web/event_bridge.rs` 里的 `EventEmitter` 有三个变体：`Tauri(AppHandle)`、`WebOnly { broadcaster, bus }`、`Noop`。`WebEventBroadcaster::subscribe()` 返回一个 `broadcast::Receiver`，`acp/internal_bus.rs` 里有给进程内订阅者用的 `InternalEventBus`。原生界面很可能可以直接订阅它们，请核实后再决定是否需要新增变体。
- `src/bin/codeg_server.rs` 是一份不依赖 Tauri 的完整启动流程，是原生端初始化的最佳参照。`lib.rs` 里的 `tauri_app` 模块（约第 85–2215 行）是桌面端的启动流程，读它可以知道桌面壳要负责哪些事（单实例、深链接、托盘、通知、窗口状态、自启动、全局快捷键等，共用到 15 处 Tauri 插件调用）。
- 有些原生端也需要的东西目前挂在 `tauri-runtime` 这个 feature 下，例如 `keyring`（`keyring_store.rs` 在非 Tauri 构建下走的是另一条分支）。需要你拆分 feature。
- 现有桌面进程内带着一个 web 服务（日志里有 `[WEB] Web server stopped`）。原生端不启动它，见第 7 节。

**前端 `src/`，约 46 万行 TS/TSX，其中测试约 16.7 万行**

- `src/lib/api.ts`（6131 行，468 个导出函数）就是界面实际用到的后端接口清单。`src/lib/types.ts`（5237 行）是 Rust 模型的 TS 镜像。
- 界面各区域规模见附录 A，页面和窗口清单见附录 B。
- 前端里有大量非界面逻辑：`lib/` 5.9 万行、`contexts/` 1.4 万行、`stores/` 1.0 万行、`hooks/` 0.8 万行（均不含测试）。其中 `lib/adapters/` 负责把各 agent 的响应适配成可渲染的结构。这些逻辑要在 Rust 侧重新实现，配套的 vitest 测试可以当行为规格来读。
- 国际化：`src/i18n/messages/` 下 10 个语言的 JSON，每个约 6900 行。

**支持的 agent**

内置 15 个：Claude Code、Codex、OpenCode、Gemini、OpenClaw、Cline、Hermes、CodeBuddy、Kimi Code、Pi、Grok、Cursor、DeepSeek、Qoder、Antigravity，另有用户自定义的 ACP agent。

## 5. 目标机器

| 项目 | 值 |
|---|---|
| 系统 | Fedora 44 KDE Plasma Desktop Edition，内核 7.1.3，Plasma 6.7.2，Wayland 会话 |
| CPU / 内存 | i7-13700H（20 线程），64 GB |
| 显卡 | NVIDIA RTX 4060 Laptop，专有驱动 595.80（open kernel module），Vulkan 1.4 可用 |
| 显示器 | DP-1 2560×1440@170Hz 和 eDP-1 2560×1600@165Hz，两块都是 1.25 倍缩放 |
| XWayland 缩放 | KWin 设为 1.25（X11 应用自行缩放），`Xft.dpi` 为 120 |
| 输入法 | fcitx5。用户日常用中文输入 |
| Shell | zsh，用 mise 管理工具链，另有 conda/mamba、starship、zoxide、fzf |
| Rust | rustc/cargo 1.97.1（rustup，在 `~/.cargo/bin`）。有 sccache，没有 mold |
| Node | node 24.18、pnpm 11.20（mise 管理） |
| 已装开发库 | `webkit2gtk4.1-devel` 2.52.4、`gtk3-devel`、`vulkan-loader-devel`、`wayland-devel`、`libxkbcommon-devel`、`fontconfig-devel`、`alsa-lib-devel`、`openssl-devel`、`qt6-qtbase-devel` |
| 未装 | `gtk4-devel`、`libadwaita-devel` |
| 字体 | 有 JetBrainsMono Nerd Font。中文字体情况请用 `fc-list` 自行确认 |
| 本机已装的 agent CLI | `claude`、`codex`、`grok`、`pi`、`dsh`（DeepSeek Harness）、`agy`（Antigravity）、`cursor-agent` |

现有 Tauri 版的数据位置：数据库 `~/.local/share/app.codeg/codeg.db`，配置 `~/.config/app.codeg/`，日志和技能在 `~/.codeg/`。

## 6. 两起已经发生的故障

原生端必须从设计上避免这两类问题，并各有一条回归测试或检查项。

**故障一：启动递归，488 个进程、35 GB 内存**

- 桌面端启动时调用 `fix_path_env::fix()`（`src-tauri/src/lib.rs:527`），它会执行 `zsh -ilc 'echo -n "_SHELL_ENV_DELIMITER_"; env; ...'` 来抓登录 shell 的环境。
- AppImage 运行时导出了 `ARGV0=<AppImage 路径>`。zsh 会把继承到的 `ARGV0` 当作所有外部命令的 `argv[0]`。
- 用户的 `~/.zshrc` 里有 `eval "$(mise activate zsh)"`。mise 按 `argv[0]` 判断自己是不是 shim，于是去执行了 `codeg activate zsh`，又启动一个 Codeg，无限递归。
- 这条因果链已用假的 `codeg` 复现并确认。当前的规避办法是 `~/.zshenv` 里的 `unset ARGV0`，请不要动它。

对原生端的要求：

- 启动任何子进程（抓环境的 shell、agent、终端、git）之前清理环境，至少去掉 `ARGV0`、`APPIMAGE`、`APPDIR`，以及指向应用自身目录的 `LD_LIBRARY_PATH`、`PYTHONHOME`、`PYTHONPATH`。
- 抓 shell 环境要有超时，要有防重入标记（例如设一个环境变量，启动时若发现它已存在就拒绝再抓并直接退出），失败时退回到进程自身的环境而不是卡住。
- 单实例：第二次启动只把参数转交给已运行的实例。
- 不打 AppImage。

**故障二：最大化后内容不跟着变大**

- 窗口最大化后，网页内容仍停在最大化之前的尺寸，其余区域全黑。
- 当时的条件：经 XWayland 运行、NVIDIA 专有驱动、1.25 倍缩放、无系统标题栏的自绘窗口。
- 根因没有定位，用户后来自行解决了。

对原生端的要求：

- 以原生 Wayland 客户端运行，不走 XWayland。
- 「最大化、还原、平铺、在两块显示器之间拖动、改变缩放倍数」后内容正确重排且文字清晰，是每个里程碑的必查项。

## 7. 架构要求

**与上游保持可合并**

上游改动很快，其中 agent 适配部分是这个项目最有价值、也最难自己维护的东西。所以：

- 新代码放在新的目录或 crate 里，依赖 `codeg_lib` 并关闭默认 feature。目录结构由你定，比如把仓库改成 Cargo workspace。
- 对 `src-tauri/` 里现有文件的修改越少越好，每处改动都要小而独立。在 `docs/native/CORE_PATCHES.md` 里逐条记录改了什么、为什么，方便以后合并上游时处理冲突。
- 上游的桌面构建、`codeg-mcp` 和核心的测试要保持通过。如果某处改动必然破坏其中一种，先停下来说明。
- `codeg-server` 不需要你维护，也不用验证它的运行效果。但它是「核心不带 Tauri 也能编译」的现成检查，保持它能编译即可。
- 定期合并上游（需要先添加 `upstream` remote）。

**进程内直接调用**

- 原生界面直接调用 `_core` 函数和核心里的管理器，不经过 HTTP，也不经过 Tauri 命令层。
- 事件从核心到界面走进程内通道。界面线程不能被后端阻塞，后端的高频事件（流式输出）到界面要有合并或节流。

**把重的东西隔离出去**

- 桌面主进程里不加载 WebKit。
- 内置浏览器在 Linux 上现在就是独立的顶层窗口（`browser/surface_window.rs`），不是嵌在主窗口里的。建议把它放进一个按需启动的独立辅助进程，用到浏览器功能时才加载 WebKitGTK。具体方案请你评估后提出。
- `codeg-mcp` 和 `codeg-computer-helper` 已经是独立的非 Tauri 二进制，原样复用。
- Computer use 的辅助程序里有只在 X11 会话下生效的部分（`computer/helper/x11win.rs`）。请查清它在 Wayland 会话下现在能做到什么程度，如实记录差距，不要假装对齐。

**暂不做：服务器模式与远程访问**

用户目前不需要这些。原生端不实现、不启动、也不提供入口：

- 独立的 `codeg-server` 和 Docker 部署。
- 桌面进程内嵌的 web 服务，包括它的设置页（`web-service`）、令牌登录页（`/login`），以及手机和浏览器访问。
- 远程工作区，也就是让桌面窗口连到另一台机器上的 codeg-server（`commands/remote_proxy.rs`，界面上叫 RemoteWorkspace）。

这带来一个简化：原生端的构建不需要 Node 和 pnpm，也不需要前端的静态导出产物。

相关代码留在核心里，不要删。用户说的是「目前」不需要，以后可能加回来，所以不要做会堵死这条路的设计，但也不要为它预先写任何东西。在 `PARITY.md` 里把这几项列出来并标为「暂不做」，不要直接略去。

聊天渠道不在此列，仍然要做。它在核心里独立运行，没有引用 Axum 或 web 服务的代码，界面只需要做设置页和状态展示。

**桌面集成（都走 Linux 桌面标准接口）**

单实例、`codeg://` 深链接（见 `docs/url-scheme.md`）、系统托盘（KDE 用 StatusNotifierItem）、系统通知、开机自启（XDG autostart）、文件选择对话框（xdg-desktop-portal，这样弹出的是 KDE 原生对话框）、密钥存储（Secret Service）、全局快捷键（Wayland 下需要走 portal）、窗口位置和大小记忆。

**国际化**

直接读取现有的 `src/i18n/messages/*.json`，沿用同一套键，这样 10 种语言的翻译都不丢，上游新增的文案也能自动跟上。优先保证简体中文和英文。

**数据**

- 沿用核心的数据库结构和迁移，不另起一套。
- 开发期间用独立的数据目录（核心支持 `CODEG_HOME`、`CODEG_DATA_DIR` 覆盖路径，请核实桌面模式下数据库路径如何确定），不要碰用户的真实数据。功能稳定后再切到真实目录，并且不要让新旧两个版本同时打开同一个数据库。
- 开发期间二进制名和 `.desktop` 文件名与现有的 `codeg` 区分开，两者要能并存。

## 8. 工作阶段

**阶段 0：清点**

- 通读 `CLAUDE.md`、`src/bin/codeg_server.rs`、`lib.rs` 的 `tauri_app` 模块、`src/lib/api.ts`、`src/app/` 下的页面。
- 先验证核心能否在不带 Tauri 的情况下编译和通过测试。
- 产出 `docs/native/PARITY.md`：一张功能对齐清单。按界面区域列出每个功能点、它依赖的后端接口、它需要的原生能力，每项有状态栏。这张表是之后所有工作的依据和进度表。
- 测一次现有版本的基线：冷启动到可交互的时间、空闲时的 CPU 占用、所有相关进程的内存合计（含 WebKit 的子进程）、安装体积。可以用已安装的 `/home/dohokun/Applications/codeg` 来测。

**阶段 1：GUI 框架实测，然后停下来等用户决定**

至少比较 gpui（搭配 gpui-component）、iced、egui 三个，你认为值得的可以再加。每个候选做同一个最小原型，放在 `spikes/` 下，在本机实测以下项目：

| 检查项 | 说明 |
|---|---|
| 原生 Wayland | 确认没有走 XWayland |
| 分数缩放 | 两块显示器 1.25 倍下文字清晰；最大化、还原、跨屏拖动后内容正确 |
| NVIDIA 渲染 | 稳定无闪烁；空闲时不持续重绘，CPU 接近 0 |
| 中文输入 | fcitx5 下多行输入框的预编辑文字显示、候选窗位置、中英混排、粘贴图片 |
| 长会话 | 5000 条消息的虚拟列表，流式追加 Markdown 时滚动不掉帧 |
| Markdown | 代码高亮、表格、中文和 emoji 字体回退 |
| 终端 | 通过 PTY 跑 `vim`、`htop`，中文宽字符和输入法正常 |
| 代码与 diff | 有没有现成的代码编辑器和 diff 组件，还是要自己写 |
| 自绘画布 | 500 个节点的平移缩放（无限画布用） |
| 浮层窗口 | Wayland 下透明、置顶、鼠标穿透的窗口能否实现（桌宠和 computer use 指示器要用） |
| 可自动化测试 | 有没有不需要人操作的界面测试手段 |
| 体积与资源 | 二进制大小、空闲内存、冷启动时间 |
| 成熟度与许可证 | 发布节奏、API 稳定性、能否锁定版本；许可证须与 Apache-2.0 兼容 |

中文输入和文字清晰度你无法自己判断。请给用户一份简短的手动检查步骤和可直接运行的原型，让用户亲自试。

产出 `docs/native/TOOLKIT.md`：实测数据对比表、你的推荐和理由、各候选的主要风险。然后停下来，等用户选定。

说明：Zed 编辑器是 gpui 写的 ACP 客户端，可以参考它的设计思路。但 Zed 应用本身的代码是 GPL，不能复制进这个 Apache-2.0 的仓库。

**阶段 2：骨架**

工程结构、核心接入、应用状态初始化、事件通道、单实例、日志、主窗口、主题、国际化加载、设置读写。完成标志是一个能启动、能显示真实会话列表的空壳。

**阶段 3：纵向打通一条线**

用 Claude Code 把一次完整对话做通：新建会话、发送、流式输出、工具调用的展示、权限确认、中止、恢复历史会话。这一步会暴露架构里的大部分问题，做通之前不要铺开别的功能。

**阶段 4：按优先级铺开**

见第 9 节。每完成一块就更新 `PARITY.md`。

**阶段 5：安装与集成**

安装到 `~/.local`（二进制、`.desktop`、图标、深链接注册），补齐桌面集成各项，切换到真实数据目录。

## 9. 功能优先级

从上到下依次做。同一级内部的顺序你来定。

1. 对话与消息渲染：输入框（@ 引用、斜杠命令、附件、图片）、流式 Markdown、各类工具调用的展示、权限和提问交互、模型与模式切换。
2. 会话：列表、聚合、搜索、导入本地会话、各 agent 的历史会话查看。
3. 工作区与布局：文件夹和项目管理、标签页、分栏、多窗口、命令面板、快捷键。
4. 终端。
5. 文件与 Git：文件树、代码查看与编辑、diff、提交、推送、合并、stash。
6. 设置：agent 管理与安装、模型供应商、MCP、技能与技能包、外观、通用、快捷键、系统、版本控制、日志。
7. 多智能体协作（委托）、待办任务、自动化。
8. Forge 集成。
9. 内置浏览器、computer use。
10. 聊天渠道的设置与状态。
11. 无限画布。
12. 专家、科研、办公工具。
13. 用量统计、项目启动器、备份与配置同步、快捷消息。
14. 桌宠。

所有 15 个内置 agent 和自定义 agent 都要支持，但联调时优先本机已装的那七个。

自动更新单独处理：上游的更新通道指向上游的发布包，接上去会把这个 fork 覆盖成官方 Tauri 版，所以不能直接沿用。放到最后，做之前先问用户想要什么形式。

## 10. 验证

- 「编译通过」不算完成。每个里程碑都要在本机真实启动、实际操作过，并留下截图或测试记录。
- 能自动化的尽量自动化：把前端里有测试的逻辑移植到 Rust 时，把对应的测试也移过来；界面用所选框架的测试手段覆盖关键流程。
- 自动化测试用假的 ACP agent 或录制好的数据。真实 agent 只做少量冒烟测试，提示词要短，因为这会消耗用户的订阅额度。
- 每个里程碑必查：原生 Wayland、最大化和跨屏、中文输入、空闲 CPU、内存。
- 性能目标（建议值，阶段 0 测出基线后与用户确认）：
  - 冷启动到可交互在 0.5 秒以内
  - 空闲时 CPU 接近 0
  - 打开一个会话后空闲内存在 200 MB 以内（不含 agent 子进程）
  - 5000 条消息的会话滚动时跟得上显示器刷新率
  - 流式输出期间输入不卡顿
- 测试结束后清理自己启动的进程。

## 11. 约束

- **Git**：在新分支上工作，小步提交，提交信息沿用仓库现有的英文 conventional commits 风格。不要推送、不要改写历史，除非用户明确要求。
- **系统**：不要自行 `sudo` 或安装系统包。需要什么就列出来让用户装。不要修改用户的 shell 配置。
- **大文件**：构建产物、下载的 SDK 等放在 `/data` 下（仓库本身就在 `/data`）。不要放 `/home`，也不要放 `/tmp`。
- **机密**：解析器会读用户真实的 agent 会话和配置。不要把其中的令牌、密钥、会话内容写进日志、测试数据、文档或提交。
- **不要做的事**：不要删除或重写 `src/`；不要为了「更干净」去重构核心里与本任务无关的代码；不要删除 macOS/Windows 的代码（不维护即可，删了会让合并上游变难）。
- **许可证**：保留现有的许可证和版权声明，新增依赖的许可证须与 Apache-2.0 兼容。
- **沟通**：向用户汇报用中文。

## 12. 什么时候停下来问用户

- 阶段 1 结束，选 GUI 框架。
- 需要安装系统包。
- 某项功能在 Wayland 下做不到与原版对齐（例如 computer use 的某些能力、全局快捷键），需要用户在替代方案里选。
- 需要对核心做较大改动，或者必然破坏上游某种构建方式。
- 自动更新的形式。
- 准备切换到用户的真实数据目录之前。
- 需要推送或发布。

除此之外自行决定并继续，把决定和理由记在进度文档里。

## 13. 跨会话的连续性

所有过程文档放在 `docs/native/`：

| 文件 | 内容 |
|---|---|
| `REWRITE_PROMPT.md` | 本文件 |
| `PARITY.md` | 功能对齐清单与状态 |
| `TOOLKIT.md` | 框架实测与选型结论 |
| `ARCHITECTURE.md` | 原生端的结构、线程与事件模型、与核心的接口 |
| `CORE_PATCHES.md` | 对上游文件的每处改动 |
| `PROGRESS.md` | 当前阶段、已完成、进行中、下一步、未决问题、已做的决定及理由 |

每次会话开始先读 `PROGRESS.md` 和 `PARITY.md`，结束前更新它们。架构落地后，在 `CLAUDE.md` 和 `AGENTS.md` 里补一节原生端的构建和检查命令。

---

## 附录 A：前端各区域规模

行数含测试，用来估工作量。

| 目录 | 行数 |
|---|---|
| `components/settings/` | 6.6 万 |
| `components/chat/` | 3.1 万 |
| `components/layout/` | 3.0 万 |
| `components/message/` | 2.8 万 |
| `components/conversations/` | 2.4 万 |
| `components/browser/` + `lib/browser/` | 2.3 万 |
| `components/tasks/` | 1.3 万 |
| `components/forge/` | 1.3 万 |
| `components/canvas/` | 1.3 万 |
| `components/ai-elements/` | 1.2 万 |
| `components/files/` | 0.8 万 |
| `lib/adapters/` | 0.7 万 |
| `components/automations/` | 0.4 万 |
| `components/computer/` + `lib/computer/` | 0.4 万 |
| `components/token-usage/` | 0.4 万 |
| 桌宠（`app/pet/`、`app/pet-panel/`、`lib/pet/`） | 0.3 万 |
| `components/diff/` | 0.3 万 |
| `components/terminal/` + `lib/terminal/` | 0.3 万 |
| `components/merge/`、`project-boot/`、`workspace/`、`import-sessions/` | 各约 0.15 万 |

## 附录 B：页面与窗口

`src/app/` 下的页面，其中不少是独立窗口：

- 主界面：`/`、`/workspace`。另有 `/login`，是 web 模式的令牌登录页，暂不做
- 独立窗口：`/commit`、`/push`、`/merge`、`/stash`、`/import-sessions`、`/project-boot`
- 浮层：`/pet`、`/pet-panel`、`/computer-indicator`、`/computer-marker`
- 设置（20 页，其中 `web-service` 暂不做）：`agents`、`appearance`、`browser`、`chat-channels`、`collaboration`、`computer-use`、`experts`、`general`、`logs`、`mcp`、`model-providers`、`office-tools`、`quick-messages`、`science`、`shortcuts`、`skill-packs`、`skills`、`system`、`version-control`、`web-service`

## 附录 C：网页依赖对应的原生能力

选框架和估工作量时参考。右列是需要解决的问题，不是指定方案。

| 现有网页依赖 | 原生端需要的能力 |
|---|---|
| monaco-editor | 代码编辑器、diff 编辑器、语法高亮 |
| xterm.js | 终端模拟与渲染（后端 PTY 已在核心里，用的是 `portable-pty`） |
| tiptap | 带 @ 引用、斜杠命令、附件的多行富文本输入，输入法支持是重点 |
| streamdown、react-markdown、shiki | 流式 Markdown 渲染与代码高亮 |
| katex、mermaid | 数学公式和图表。可以先显示源码，后补渲染 |
| @xyflow/react | 可平移缩放的节点画布 |
| virtua | 虚拟列表 |
| cmdk | 命令面板 |
| react-resizable-panels | 可拖动的分栏 |
| sonner | 应用内提示 |
| motion | 动画。按需保留，不追求还原 |
| html-to-image | 把内容导出为图片 |
| next-intl | 国际化，见第 7 节 |
| next-themes、Tailwind、shadcn/ui | 主题与基础控件 |
