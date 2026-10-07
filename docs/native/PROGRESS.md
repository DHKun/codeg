# 进度

每次会话开始先读这个文件和 `PARITY.md`，结束前更新。

## 当前状态

- 分支：`native-rewrite`（从 `fe9fa637` 分出，未推送）。
- 阶段 0（清点）：**完成**。
- 阶段 1（GUI 框架实测）：**完成**。用户 2026-10-07 选定 **gpui**（`gpui-kit` =0.7.1）。
- 阶段 2（骨架）：**进行中**。
- `src-tauri/` 和 `src/` 至今没有任何改动，所以还没有 `CORE_PATCHES.md`。

## 阶段 0 的结果

### 核心不带 Tauri 能编译并通过测试

2026-10-07 在 `fe9fa637` 上实测，命令见 `docs/native/tools/check-core.sh`（不带参数跑前 7 项，`--desktop` 跑后 2 项）。

| 步骤 | 命令（都在 `src-tauri/` 下） | 结果 |
|---|---|---|
| lib-check | `cargo check --no-default-features --lib` | 通过，173 秒（含首次编译全部依赖） |
| server-check | `cargo check --no-default-features --features server-bin --bin codeg-server` | 通过 |
| server-test | `cargo test --no-default-features --features server-bin --bin codeg-server --lib` | 通过：4722 个测试，0 失败，1 个忽略 |
| server-clippy | `cargo clippy` 同上参数，`-D warnings` | 通过，无警告 |
| mcp-check、mcp-clippy | `--features mcp-bin --bin codeg-mcp` | 通过 |
| helper-check | `--features computer-helper --bin codeg-computer-helper` | 通过 |
| desktop-test | `cargo test --features test-utils`（上游桌面构建） | 通过：5032 个测试，0 失败，2 个忽略 |
| desktop-clippy | `cargo clippy --all-targets --features test-utils -- -D warnings` | 通过 |

第一行最重要：`codeg_lib` 关掉全部 feature 后能单独编译，原生端将来依赖的就是这个形态。

两轮测试前后都对比过 `~/.codeg`、`~/.local/share/app.codeg`、`~/.config/app.codeg` 的文件清单，测试没有碰真实数据。

### 现有 Tauri 版的基线

用回收站里那份官方 AppImage（v0.33.0）的副本测的，脚本是 `docs/native/tools/baseline_tauri.py`，原始数据在 `.native-work/raw/baseline/`。

| 项目 | 数值 | 说明 |
|---|---|---|
| 进程启动到窗口出现 | 冷 0.67 秒，热 0.61 秒（4 次中位数） | 「冷」只是把 AppImage 文件赶出了页缓存。清全系统缓存需要 sudo，没做 |
| 进程启动到 CPU 静下来 | 冷 2.08 秒，热 1.95 秒 | 连续 1 秒 CPU 占用低于单核 10% 的起点，作为「可交互」的近似 |
| 空闲 CPU | 单核的 0.65% | 静置 60 秒后取 120 秒平均 |
| 空闲内存（PSS 合计） | 383 MB | 主进程 137，WebKitWebProcess 207，WebKitNetworkProcess 21，AppImage 运行时 18 |
| 进程与线程 | 4 个进程，64 个线程 | |
| 安装体积 | AppImage 147 MB，解开 495 MB | 主程序 142 MB，自带的 WebKit 和 JavaScriptCore 118 MB，ICU 数据 28 MB |

测量条件和局限：

- 状态是**空工作区**：没有打开文件夹，没有会话，没有启用任何 agent。这就是你真实数据的现状（库里 0 个会话、0 个文件夹）。打开一个会话之后的内存没有测，原因见「未决问题」第 2 条。
- 旧版经 XWayland 运行（它的启动脚本强制 `GDK_BACKEND=x11`）。
- 每次启动都包在 `systemd-run --scope` 里，限了任务数和内存，没有出现递归。

### 对性能目标的看法

文档第 10 节的建议值对照基线：

| 目标 | 旧版 | 看法 |
|---|---|---|
| 冷启动到可交互 0.5 秒以内 | 约 2.0 秒 | 可以作为目标。原型的实测值见 `TOOLKIT.md` |
| 空闲 CPU 接近 0 | 0.65% | 合理 |
| 打开一个会话后空闲内存 200 MB 以内 | 空工作区就已 383 MB | 合理，但要注意核心自身的占用：旧版主进程（核心加 Tauri 壳）占了 137 MB，原生端的 200 MB 里有相当一部分会被核心吃掉。阶段 2 骨架做出来后再核实 |
| 5000 条消息滚动跟得上刷新率 | 未测 | 见 `TOOLKIT.md` |

## 文档与现状不一致的地方

`REWRITE_PROMPT.md` 里其余的数字和代码位置都核对过，对得上。

| 文档说 | 实际 |
|---|---|
| 基线可用 `/home/dohokun/Applications/codeg` | 该文件 2026-10-07 15:48:54 被移进了回收站。`~/.local/share/applications/codeg-handler.desktop` 仍指向旧路径 |
| 69 个文件引用 `tauri-runtime` | 70 个 |
| 594 处 `tauri::command`、356 个 `_core`、525 条路由 | 去掉注释和重复后是 592 个命令、353 个 `_core` 函数、522 条路由 |
| 191 处事件发射 | `emit_event(` 127 处，加 `.emit(` 20 处和 `.emit_to(` 11 处共 158 处。事件通道（`xxx://yyy`）有 79 个 |
| 候选「gpui（搭配 gpui-component）」 | crates.io 的 `gpui` 停在 0.2.2（2025-10）。现在的入口是 `gpui-kit` 0.7.1，它锁定并转出 `gpui-pre` 0.3.8（Zed gpui 的快照）、`gpui-base`、`gpui-component` |

## 影响后续设计的发现

1. **事件通道不用加变体**。`EventEmitter::WebOnly { broadcaster, bus }` 就能在进程内用：ACP 流式事件走每个连接的 `ConnectionEventStream` 和全局的 `InternalEventBus`，都是带类型的；其余旁路事件走 `WebEventBroadcaster::subscribe()`，载荷是 JSON。细节在 `PARITY.md` 的「事件怎么到界面」。
2. **`CODEG_HOME` 和 `CODEG_DATA_DIR` 隔离不全**。内置技能目录在 `commands/experts.rs` 的 `central_experts_dir()` 里写死为 `$HOME/.codeg/skills`，两个环境变量都管不到它。阶段 2 给开发版做数据隔离时要处理（改 `HOME`，或者给核心打一个小补丁让它认 `CODEG_HOME`），并且要把核心里其他直接用 `$HOME` 的地方查一遍。
3. **接口面**：`api.ts` 调用的 452 个命令里，430 个原生端可以直接调用。要自己重做的后端相关部分集中在内置浏览器（40 个命令直接操作 WebKitGTK）、窗口管理、文件对话框。
4. **computer use**：辅助程序里只在 X11 会话生效的那部分，在这台机器上一直是关的（会话是 Wayland）。现有 Tauri 版同样如此。原生端沿用同一个辅助程序，能力持平。详见 `PARITY.md` 第 9 组。
5. **桌面模式认 `CODEG_DATA_DIR`**（`paths::resolve_effective_data_dir`），数据库就在那个目录下的 `codeg.db`。

## 出过的岔子

**基线测量改写了 `~/.codeg/skills/` 下的两个清单文件。** 我给旧版设了 `CODEG_HOME` 指向沙盒，以为能管住 `~/.codeg`，实际上内置技能目录不认它（上面第 2 条）。旧版每次启动都会重写清单，于是：

- `~/.codeg/skills/.manifest.json` 被重写（大小没变，里面的 `installed_at` 时间戳更新了）。
- `~/.codeg/skills/.manifest.science.json` 是新建的（2901 字节）。

这两个文件是旧版自己的记账，同一版本正常启动也会这样写。数据库、配置、会话、技能内容本身都没动。我没有去删那个新文件，以免再多改一次。想恢复原状的话：`rm ~/.codeg/skills/.manifest.science.json`。

## 已做的决定

| 决定 | 理由 |
|---|---|
| 缺的环境可以装。系统包把 `sudo dnf install` 命令交给用户执行，cargo 工具自己装 | 用户 2026-10-07 明确说的。`sudo` 需要密码，我跑不了 |
| 只给自己用，不向上游提 PR。许可证从「硬性排除」降为「查清并列出」 | 用户 2026-10-07 明确说的。后半句是我的理解 |
| 仍然少改上游文件，Zed 的 GPL 代码仍不复制 | 还要持续合并上游；文档第 7 节的要求没有被撤销 |
| cargo 的包缓存放 `/data/Project/codeg/.native-work/cargo-home`，所有 cargo 命令都带 `CARGO_HOME` | 「大文件放 /data」。环境里原本的 `CARGO_HOME` 是 `~/.cargo` |
| `.native-work/` 用 `.git/info/exclude` 忽略 | 不改上游的 `.gitignore` |
| 本仓库的 git 身份设为 `DHKun <153045411+DHKun@users.noreply.github.com>`（仅本仓库） | 全局没有配置身份，提交不了。这是你在别的仓库里用得最多的那个 |
| 基线用回收站里的 AppImage 副本，不还原 | 不动你的回收站和 `~/Applications` |
| 只给 gpui、iced、egui 做原型，其余候选只做书面评估 | 文档要求至少这三个；其余的理由写在 `TOOLKIT.md` |
| `upstream` remote 留到阶段 2 开始前再加 | 这两阶段不合并上游 |
| GUI 框架用 gpui（`gpui-kit` =0.7.1） | 用户 2026-10-07 定的，原话「就用gpui，其他你看着来就行」。手动检查的结果用户没有反馈，中文输入等项在阶段 2 结束时再请用户看 |
| 终端测试用 btop 和 nvim 代替 htop 和 vim | 后两者这台机器没装；前两者对终端的要求不低于它们 |
| btop 的截图不提交，留在 `spikes/results/raw/` | 里面有这台机器的进程列表 |
| 提交的原型截图缩到了 60% | 清晰度本来就要用户亲眼看，截图只用来证明布局正确，没必要占体积 |

## 阶段 1 的结果

详见 `TOOLKIT.md`，这里只记要点。

- 三个原型在 `spikes/gpui`、`spikes/iced`、`spikes/egui`，共用 `spikes/common`。每个都有五个屏（对话、终端、代码与 diff、画布、浮层）和一条无人值守的界面测试，三条测试都通过。
- 测量脚本是 `spikes/harness/harness.py`，结果在 `spikes/results/<框架>/summary.json`。
- **我的推荐是 gpui（`gpui-kit` =0.7.1）**。主要依据：自带虚拟列表、流式 Markdown、代码编辑器、带内嵌标记的输入框、停靠布局；唯一能在进程内开 layer-shell 浮层；首帧 260 ms，5000 条消息 110 MB，滚动 166 fps。
- gpui 的两个主要风险：依赖 longbridge 发布的 gpui 快照且最近每周一版；彩色 emoji 在这台机器上是空白（系统的 Noto Color Emoji 是 COLRv1 格式，栅格化库不支持，iced 同样）。
- iced：稳，但虚拟列表、终端（`iced_term` 宽字符错位、没有输入法）、图片粘贴、浮层进程都要自己做；内存 224 MB，首帧 490 ms。
- egui：帧率最好、体积最小，但输入框一有焦点就以刷新率持续重绘（CPU 10.8%），没有系统字体回退，emoji 只有单色。不建议用在这个项目上。

## 阶段 2 做到哪了（2026-10-07 中断于此）

**已做**

- 加了 `upstream` remote 并 fetch：`upstream/main` 就是 `fe9fa637`，目前没有要合并的。
- 新建了 `native/`（包名和二进制名都是 `codeg-native`），独立的包，不建 workspace，不改 `src-tauri/Cargo.toml`。`native/Cargo.lock` 是从 `src-tauri/Cargo.lock` 复制来的，为的是让核心的依赖版本与上游一致。
- 下载了 `native/assets/fonts/Twemoji.Mozilla.ttf`（COLRv0，1.5 MB），打算用它解决 emoji 空白。
- 写了三个纯逻辑模块，**都还没有编译过，也没跑过测试**：
  - `native/src/guard.rs`：清理启动器变量、防重入标记、带时限的登录 shell 环境探测及其缓存。
  - `native/src/instance.rs`：单实例（`flock` 加 Unix socket）。
  - `native/src/i18n.rs`：直接读 `src/i18n/messages/*.json`，支持占位符和复数。
- `native/src/main.rs` 还不存在，所以 `native/` 现在编不出东西。

**已经想好、还没写的设计**

- 启动顺序：发现防重入标记就退出 → 清理环境 → 单实例 → 采用 shell 环境 → 定数据目录 → 日志 → tokio 运行时 → gpui。前五步必须在起任何线程之前。
- 探测 shell 环境在这台机器上要 295 毫秒（`zsh -ilc`），会吃掉大半启动预算。所以结果缓存在 `$XDG_RUNTIME_DIR/codeg-native/shell-env.json`（内存文件系统，注销即清，环境里的密钥不落盘），每次登录后第一次启动才真的探测。
- 开发期数据目录：`CODEG_DATA_DIR` 和 `CODEG_HOME` 都默认指到 `~/.local/share/app.codeg-native`，与旧版的 `app.codeg` 分开。
- 骨架阶段不启动「安装内置技能」这个后台任务，因为它写死 `$HOME/.codeg/skills`。聊天渠道、自动化引擎、待办引擎、配置同步也留到做对应功能时再启动。
- 核心的启动照抄 `src/bin/codeg_server.rs` 到建路由之前为止。版本号传 `codeg_lib::commands::config_sync::APP_VERSION`。
- 界面调核心：核心函数在 tokio 上跑，界面在 gpui 执行器里 await 它的 `JoinHandle`。事件用一个 tokio 任务把 `WebEventBroadcaster` 转进 `smol::channel`。
- 会话列表用 `list_all_conversations_core` 和 `list_all_folder_details_core`。开发库是空的，要先用 `scan_importable_sessions_core` 和 `import_selected_sessions_core` 把本机的 agent 会话导进来（只读用户的会话文件，只写开发库）。
- 语言和外观设置：核心里对应的函数是 `pub(crate)`，原生端直接用 `app_metadata_service` 读写同样的键（`system_language_settings`、`appearance_mode`），格式与旧版一致。
- emoji：`cx.text_system().add_fonts` 注册 Twemoji，再把它放进根元素的字体回退链。看过 gpui 的源码，用户指定的回退链先于系统回退生效，所以这个办法应该可行，但**还没有实际验证**。

## 下一步

1. 让 `native/` 编过：写 `main.rs`、`core.rs`、`events.rs` 和界面（侧栏会话列表、主区占位、状态栏、设置里的语言和外观两项）。先跑 `cargo test` 验证上面三个模块。
2. 验证 emoji 回退链。
3. 真实启动，截图，测首帧、空闲 CPU、内存，查原生 Wayland 和最大化；带着 `ARGV0`、`APPIMAGE` 启动确认不递归。
4. 写 `ARCHITECTURE.md`，更新 `PARITY.md` 第 0 组的状态，在 `CLAUDE.md` 和 `AGENTS.md` 里补原生端的构建和检查命令。
5. 之后是阶段 3：用 Claude Code 打通一次完整对话。
6. `spikes/` 在把终端控件和测量脚本挪走之后可以删掉。

## 未决问题

1. ~~选哪个 GUI 框架~~：已定 gpui。
2. **手动检查的结果用户还没有反馈**：文字清晰度、fcitx5 的预编辑和候选窗位置、终端里的输入法、浮层点击穿透。这些我判断不了，骨架做出来之后要再请用户看。
3. **gpui 的 emoji 空白怎么解决**还没有验证（打算随应用带位图 emoji 字体）。
4. **性能目标是否按文档第 10 节的建议值定**，见「对性能目标的看法」。原型的首帧是 250–490 ms，但那是没有接核心的空壳；接上核心（数据库迁移、后台任务）之后 0.5 秒是否还够得着要到阶段 2 才知道。
5. **旧版「打开一个会话后」的内存没有测。** 你的真实数据里没有会话，而旧版打开会话时会自动连接 agent 并恢复那个会话，拿你的真实会话去试有干扰它的风险。如果想要这个数字，可以由你手动在旧版里打开一个会话，我来采样。
6. `PARITY.md` 3.5（分栏布局怎么持久化）还没核对。

## 环境备忘

- 构建产物：`src-tauri/target/`（约 53 GB，含桌面和服务器两套）、`spikes/target/`。都在 `/data` 上，都已被忽略。
- 2026-10-07 用户装了 `libxkbcommon-x11-devel`、`kdotool`、`mold`、`hyperfine`。`spikes/.cargo/config.toml` 用 clang 加 mold 链接。
- 参考用的上游仓库克隆在 `.native-work/ref/`（gpui-kit、iced 0.14.0、egui 0.36.2），只读，不进版本库。
- 旧版 AppImage 的副本在 `.native-work/baseline/codeg.AppImage`，解包在 `.native-work/baseline/extract/`。
- 这台机器没装 `htop` 和 `vim`（有 `btop`、`nvim`、`vi`），终端测试用的是 btop 和 nvim。
- 测量脚本靠 `kdotool search --class <app_id>` 找窗口。三个原型的 app_id 是 `codeg-spike-gpui`、`codeg-spike-iced`、`codeg-spike-egui`。
- 原型的 release 二进制在 `spikes/target/release/spike-{gpui,iced,egui}`，已按最终源码编好，用户可以直接运行。
