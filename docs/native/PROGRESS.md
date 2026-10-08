# 进度

每次会话开始先读这个文件和 `PARITY.md`，结束前更新。

## 当前状态

- 分支：`native-rewrite`（从 `fe9fa637` 分出，未推送）。
- 阶段 0（清点）：**完成**。
- 阶段 1（GUI 框架实测）：**完成**。用户 2026-10-07 选定 **gpui**（`gpui-kit` =0.7.1）。
- 阶段 2（骨架）：**完成**（2026-10-07）。能启动，能显示真实的会话列表。结构见 `ARCHITECTURE.md`。
- 阶段 3（用 Claude Code 打通一次完整对话）：**完成**（2026-10-07）。新建会话、发送、流式输出、工具调用、权限确认、中止、恢复历史会话，用真实的 Claude Code 在真窗口里跑通，另有对着假 agent 的自动化测试。结果见下面「阶段 3 的结果」。
- 阶段 4（按优先级铺开）：**进行中**。已做前三项：模型、模式、会话配置项的选择器；工具卡片按种类显示；代码块着色与复制、思考过程折叠。下一项见「下一步」。
- 对上游文件的改动仍是三处（一个新文件、`lib.rs` 里一行、两个说明文件末尾各一节），记在 `CORE_PATCHES.md`。阶段 3 只往那个新文件里加了三个包装函数。`src/` 没有改动。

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

**阶段 2 的 shell 环境缓存把某次启动自带的变量也存了进去。** 探测登录 shell 时用的是这次启动的整个环境，结果里就带着这次启动的 `CODEG_HOME`、`CODEG_DATA_DIR`、`WAYLAND_DEBUG` 之类，被缓存下来，下一次启动（哪怕换了数据目录）会沿用。阶段 3 在真窗口里联调时表现为「装好的假 agent 报未安装」，因为核心到上一次启动的目录里去找它了。影响范围：只发生在 `.native-work/` 下几个草稿数据目录之间，没有碰到真实数据（原生端到现在没有用真实数据目录启动过）。已修：探测只从登录会话的变量出发，数据目录的两个变量永远不从 shell 取，缓存加了版本号，旧缓存作废。细节在 `ARCHITECTURE.md`，`smoke.py guard` 里有对应的检查。

**一条测试依赖了「本机没装 Claude Code 的适配器」。** 它用这一点来验证「没装的 agent 会被报告为未安装」。冒烟时把适配器装上之后，这条测试在下一次跑的时候真的启动了一个 Claude Code 适配器进程（`HOME` 是临时目录，没有发任何提示词，没有花额度，进程随测试结束而退出，事后查过没有残留）。已改成用一个注册了但哪里都没装的自定义 agent，不再依赖本机状态。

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
| 打开已有会话不自动连接 agent，发第一句话或点「连接」时才连；新建的会话一打开就连 | 只翻看历史不该启动 agent 进程；新会话要在第一句话之前就能选模型。与旧版不同，列在未决问题第 7 条 |
| 选择器的记忆存在数据库里（`native_selector_prefs`），不和旧版共用 | 旧版存在 webview 的本地存储里，原生端读不到 |
| `native/` 拆成库加一个很薄的二进制 | 跑真会话的测试要用环境变量把核心指到自己的目录，只能各占一个进程，也就是放在 `tests/` 下，那就需要一个库 |
| 自动化测试用假 agent，注册成自定义 agent | 任务说明的要求。注册成自定义 agent 是为了走真实的连接路径，不给测试开后门 |
| 真窗口的冒烟靠 `codeg://dev/` 链接「按按钮」，只有带 `CODEG_NATIVE_DEV=1` 启动才认 | 这台机器没有能往 Wayland 里注入键盘鼠标的工具。真的点击和打字由无头窗口测试覆盖 |
| 阶段 3 的截图提交进 `docs/native/evidence/` | 里面只有假 agent 的台词和我为冒烟发的四句话，没有真实会话内容 |
| 为真实冒烟装了 Claude Code 的 ACP 适配器（全局 npm） | 没有它连不上 Claude Code；走的是应用自己的安装入口，顺带验证了那条路。属于「十分需要的环境可以装」 |
| 用户消息按原文显示，不按 Markdown 解析 | 与旧版一致（`plain-text-with-badges.tsx`） |
| 工具输入一行显示一个字段，按 agent 给的顺序 | 比一整行 JSON 好读。按种类分样式留到阶段 4 |
| 侧栏显示空文件夹 | 否则没法在空文件夹里新建第一个会话 |

## 阶段 1 的结果

详见 `TOOLKIT.md`，这里只记要点。

- 三个原型在 `spikes/gpui`、`spikes/iced`、`spikes/egui`，共用 `spikes/common`。每个都有五个屏（对话、终端、代码与 diff、画布、浮层）和一条无人值守的界面测试，三条测试都通过。
- 测量脚本是 `spikes/harness/harness.py`，结果在 `spikes/results/<框架>/summary.json`。
- **我的推荐是 gpui（`gpui-kit` =0.7.1）**。主要依据：自带虚拟列表、流式 Markdown、代码编辑器、带内嵌标记的输入框、停靠布局；唯一能在进程内开 layer-shell 浮层；首帧 260 ms，5000 条消息 110 MB，滚动 166 fps。
- gpui 的两个主要风险：依赖 longbridge 发布的 gpui 快照且最近每周一版；彩色 emoji 在这台机器上是空白（系统的 Noto Color Emoji 是 COLRv1 格式，栅格化库不支持，iced 同样）。
- iced：稳，但虚拟列表、终端（`iced_term` 宽字符错位、没有输入法）、图片粘贴、浮层进程都要自己做；内存 224 MB，首帧 490 ms。
- egui：帧率最好、体积最小，但输入框一有焦点就以刷新率持续重绘（CPU 10.8%），没有系统字体回退，emoji 只有单色。不建议用在这个项目上。

## 阶段 2 的结果

`native/` 是一个能跑的空壳：启动防护、单实例、在进程内启动核心、事件通道、主窗口（侧栏会话列表、主区、状态栏、可拖动分栏）、明暗主题、十个语言、语言和外观两项设置的读写。

实测（目标机器，导入了本机 229 个会话，`docs/native/tools/smoke.py`）：

| 项目 | 数值 | 旧版 |
|---|---|---|
| 启动到首帧 | 240 ms | 窗口出现 610 ms |
| 启动到核心就绪 | 290 ms | 稳定下来约 2.0 秒 |
| 每次登录后的第一次启动 | 多 0.3 秒左右，用来探测 shell 环境 | 每次启动都探测 |
| 空闲 30 秒 | 提交 0 帧，CPU 0.13% | CPU 0.65% |
| 内存（PSS） | 118 MB | 383 MB（空工作区） |
| 二进制 | 60 MB | 安装包 147 MB |
| 第二次启动 | 3 毫秒内交给已有实例并退出 | — |
| 带着防重入标记启动 | 2 毫秒内退出，什么都不做 | 当年递归出 488 个进程 |
| 带着 `ARGV0`、`APPIMAGE`、`APPDIR` 启动 | 正常，只有一个进程 | — |
| 原生 Wayland | 是，去掉 `DISPLAY` 能启动 | 经 XWayland |
| 最大化、还原、换屏 | 视口跟着窗口变，缩放值一直是 1.25 | 出过内容不跟着变大的故障 |

**这一阶段弄清楚的事**

- **emoji 空白已解决。** 原因有两层，都在 gpui 的源码里：它只把 PostScript 名恰好是 `NotoColorEmoji` 的字体按彩色画；而且按名字请求一个不含字母「m」的字体，它会把这个字体从字体库里删掉。做法是随应用带一份改过名字的 Twemoji（COLRv0 格式），启动时先让 gpui 丢掉系统那份 COLRv1 的，再注册我们的。全部文字（包括 Markdown 组件）都生效，已在原生端截图确认。来历和脚本在 `native/assets/fonts/`。**每次升级 `gpui-kit` 要重新确认。**
- **探测 shell 环境要 0.3 秒**，所以做了登录会话内的缓存，放在内存文件系统里，密钥不落盘。细节在 `ARCHITECTURE.md`。
- **核心的可见性**：354 个 `_core` 函数里有 62 个是 `pub(crate)`。不改它们，在 `src-tauri/src/native_api.rs` 里加包装。
- **导入本地会话**直接能用：核心扫描出 229 个会话、74 个项目目录，侧栏通过事件实时刷新。

**检查结果**（加了核心补丁之后重跑的 `docs/native/tools/check-core.sh --all`，11 步全过）：核心不带 Tauri 4722 个测试通过；上游桌面构建的测试和 clippy 通过；`codeg-mcp`、`codeg-computer-helper` 通过；原生端 15 个测试通过，clippy 无警告。

## 阶段 3 的结果

一个会话视图现在能把一次对话从头走到尾。结构见 `ARCHITECTURE.md` 的「会话」一节，截图在 `docs/native/evidence/phase3/`。

**做了什么**

- 文件夹行上的「+」新建会话，空白页上选 agent。
- 多行输入框，Enter 发送，Shift+Enter 换行。
- 已有的会话发第一句话时才连接 agent（或者点「连接」），恢复的是它原来那个会话。新建的会话一打开就连接。
- 回答边到边显示（只解析新增的部分）；思考、工具调用（名称、状态、输入、输出）各有样式。
- 权限请求显示 agent 给的全部选项，点哪个回哪个。
- 回合进行中发送键变成停止键。
- agent 的适配器没装时不启动任何东西：话先留着，给安装按钮，装完自动连上并发出去。
- 打开一个已有的会话只读历史，不启动 agent 进程。
- 切走时正在跑的会话留在后台跑完；空闲的会话随视图关闭。关窗口时关掉全部会话。

**用真实的 Claude Code 跑的一次**（`smoke.py claude`，2026-10-07，四句很短的话）

| 步骤 | 结果 |
|---|---|
| 本机没装 `claude-agent-acp` 适配器 | 给出安装按钮；经应用自己的安装入口装好，用了 143 秒（`npm install -g`） |
| 「Reply with exactly: ok」 | 装完自动连接并发出，8.7 秒后回答完成 |
| 「Create a file named a.txt containing hi」 | 出现 Claude Code 自己的三个权限选项；选「允许一次」后文件写好，工具卡片打勾并带输出 |
| 「Count from 1 to 300, one number per line.」 | 数到 236 时点停止，0.05 秒后回合结束，连接仍可用 |
| 关窗口 | 进程正常退出，没有残留的 agent 进程 |
| 重新启动，打开同一个会话 | 历史来自 Claude Code 自己的会话文件，8 个回合 |
| 接着问「我第一句问的是什么」 | 答「reply with exactly "ok"」：恢复的是同一个会话 |

**自动化测试**（都对着假 agent，不用模型、不联网、不花额度）

- `native/tests/session.rs`：经核心接口。连接、握手、发送、流式、权限（允许和拒绝各一次）、中止、agent 报错、会话进了侧栏、重读历史、关闭后 agent 进程消失、再用会话 id 恢复且历史不重复。
- `native/tests/window.rs`：经无头窗口。点输入框、打字、点发送、点「Allow」、Shift+Enter 换行、Enter 发送、点停止、关窗后 agent 进程消失。
- `live.rs` 的 5 个单元测试：事件归并的顺序、追加输出、权限请求、出错、丢事件后从快照重建。
- `smoke.py session`：在真窗口里把上面的流程再走一遍并截图，同时数 agent 进程：没有会话时 0 个，新建会话后 1 个，关窗后 0 个，只读历史时 0 个。

**实测数字**见 `ARCHITECTURE.md`「阶段 3 结束时的实测」。要点：首帧 260 ms；没有打开会话时空闲 0 帧；打开着会话且窗口在前台时每秒 2 帧（光标闪烁，CPU 约 1.2%），窗口不在前台时 0 帧；流式输出时 CPU 约 12%；进程自己的内存 47–58 MB，PSS 在 106–172 MB 之间随桌面上别的程序浮动。

**检查结果**（`docs/native/tools/check-core.sh --all`，在最终代码上重跑，11 步全过）：核心不带 Tauri 4722 个测试通过；上游桌面构建 5032 个测试通过，clippy 无警告；`codeg-mcp`、`codeg-computer-helper` 通过；原生端 31 个测试通过（29 个单元测试加 2 个完整对话测试），clippy 无警告。`smoke.py` 七项全过。

**这一阶段弄清楚的事**

- **核心在回合结束之后还会送来这一轮的内容。** 它的回合循环在「agent 的应答」和「排队的通知」之间随机取，agent 把最后几条通知和应答连着发时，应答可能先被处理（核心自己的测试注释里写明了）。界面按这个行为做了，见 `CORE_PATCHES.md`「观察到的核心行为」。连带的后果：自定义 agent 的历史记录有时缺每轮最后一小段；内置 agent 不受影响，因为它们的历史读的是 agent 自己的文件。
- **恢复会话时 agent 重放的历史由核心吞掉**，界面只要把会话 id 传进去，不会出现两份历史。
- **连接的三步**（算环境、确认已安装、启动）和上游的 `acp_connect` 完全一样，原生端照抄。
- **假 agent 可以注册成自定义 agent**：可执行文件的路径里带一层目录时，核心接受脚本作为入口。测试因此走的是真实的连接路径。
- **光标闪烁是打开着会话时唯一的空闲重绘来源**，窗口失去焦点就停。

## 下一步：阶段 4，按 `PARITY.md` 的优先级铺开

第 1 组（对话）还差得多，先把每天都要用的补上，再往后走。打算的顺序：

1. ~~模型、模式、会话配置项的选择器（1.16）~~：已做（2026-10-07），见下面「阶段 4 已做的」。
2. ~~工具卡片按种类分样式（1.11、1.12）~~：已做基本的五种（2026-10-07），见下面「阶段 4 已做的」。待办列表、子 agent、提问这几类的专门卡片，以及输出里的 ANSI 颜色，留到用到时做。
3. ~~代码块高亮与复制、推理过程折叠（1.8、1.10）~~：已做（2026-10-08），见下面「阶段 4 已做的」。
4. **图片和附件**（1.5）：粘贴、拖入、缩略图。原型里已经验证过粘贴图片。**从这里接着做。**
5. **agent 提问、计划审批**（1.14、1.15）：这两样不做，遇到就会卡住回合。
6. **长会话**（1.18）：用 5000 条消息的真实会话核对滚动和内存。
7. **多标签**（第 3 组），把「后台会话」变成看得见的标签；同时做后台会话等待权限时的提醒。
8. 终端（把 `spikes/gpui/src/terminal.rs` 挪进来，之后可以删掉 `spikes/`）。

做委托（多智能体）之前要把 `codeg-mcp` 编出来放在可执行文件旁边，并启动 B11。

## 阶段 4 已做的

**选择器（1.16）**。agent 在会话建立后报上来的模式和配置项（模型、推理强度等，各家不同），界面有什么显示什么：输入框下面每项一个下拉按钮，布尔项一个开关。选了之后由核心去设置，界面等它发回新状态。选择按 agent 记在数据库里，下次连接时由核心在会话交给界面之前先应用。

为了能在第一句话之前选模型，**新建的会话改成一打开就连接**；已有的会话仍然只读历史，状态行上多了一个「连接」按钮，点了不发话也能连上。

顺带修了两处：很短的回合（开始和结束落在同一批事件里）之前不会被当成「回合结束」，后台的会话因此可能不被释放；连接失败时留着的那句话之前会丢，现在回到输入框里。

**工具卡片（1.11、1.12）**。命令、读文件、改文件、搜索、抓取各有样式：标题行是「状态、工具名、它在做什么」，下面按种类显示（命令的输出、改动的逐行对比）。输出默认截到 14 行，读文件的输出默认不显示，点标题行展开。输入里找不到该有的字段时全部按字段显示，不隐藏。做法和取舍在 `ARCHITECTURE.md`「会话」一节。验证：`tool.rs` 的 4 个单元测试（分类、各种类取哪部分输入、读不懂时的退路、对比）；完整对话测试让假 agent 各跑一种工具并核对每张卡片拿到的内容；真窗口截图是 `evidence/phase3/5c-tools.png`。真实的 Claude Code 历史（`claude-7-reopened.png` 那个会话）用新样式重看过一遍的事还没做，下次冒烟时一起看。

**代码块和思考过程（1.8、1.10）**。回答里的文字可以选中复制；代码块按语言着色，右上角有「复制」按钮；思考过程进行时显示最新 6 行，结束后折成一行，点击展开。着色的语法文件只带了 17 种常用语言，二进制因此从 69 MB 到 84 MB（全带是 108 MB），首帧时间没变（260 ms）。验证：窗口测试里点开又合上思考过程和工具卡片；真窗口截图 `evidence/phase3/5d-code.png`、`3-allowed.png`。「复制」按钮我点不了（没有注入鼠标的工具），请你点一下确认剪贴板里是代码。

这一步还查出测试里的一个时序问题，对应核心的一个行为：核心宣布回合结束之后要再过一小会儿才接受下一句话，中间发过去会被拒绝。界面本来就是按「状态回到已连接再发」做的，不受影响；测试改成了同样的等法。

选择器的验证：两条完整对话测试都加了选择器的步骤（设置、生效、记住、重连后恢复）；`smoke.py session` 在真窗口里设置模型、让假 agent 报出它用的模型、重开后点「连接」看到记住的模型，截图是 `evidence/phase3/` 里的 `1`、`5b`、`6b`。真实的 Claude Code 上还没看过它报哪些选择器（要连一次，不发话不花额度，下次冒烟时一起看）。

## 未决问题

1. ~~选哪个 GUI 框架~~：已定 gpui。
2. **需要用户亲手看的几项，到现在都没有结果。** 现在有了真的输入框，可以直接在原生端上看，步骤见本文件末尾「请用户检查」。我能确认的只有：输入框聚焦时程序向合成器启用了 text-input-v3 并上报了光标位置（候选窗应当跟着光标）。
3. ~~gpui 的 emoji 空白~~：已解决，见「阶段 2 的结果」。
4. **性能目标是否按文档第 10 节的建议值定**，见「对性能目标的看法」。原型的首帧是 250–490 ms，但那是没有接核心的空壳；接上核心（数据库迁移、后台任务）之后 0.5 秒是否还够得着要到阶段 2 才知道。
5. **旧版「打开一个会话后」的内存没有测。** 你的真实数据里没有会话，而旧版打开会话时会自动连接 agent 并恢复那个会话，拿你的真实会话去试有干扰它的风险。如果想要这个数字，可以由你手动在旧版里打开一个会话，我来采样。
6. `PARITY.md` 3.5（分栏布局怎么持久化）还没核对。
7. **打开已有会话时不自动连接 agent**，这是我定的，和旧版不同（旧版一打开就连接并恢复）。理由是连接要启动一个 agent 进程，只翻看历史不该有这个代价；代价是第一句话要多等连接的时间（Claude Code 约几秒），想先换模型要先点一下「连接」。新建的会话是一打开就连接的。如果你更想要旧版的行为，改起来很小。
8. **光标闪烁带来的空闲重绘**（窗口在前台且输入框有焦点时每秒 2 帧，CPU 约 1.2%）是否接受。不接受的话可以关掉闪烁。
9. **真实的 Claude Code 冒烟只跑了一次。** 以后每个阶段是否都跑一遍，由你定；我默认只在动了会话路径时跑。

## 请用户检查

先编好：`cd native && CARGO_HOME=/data/Project/codeg/.native-work/cargo-home cargo build --release --example fake_agent_setup --bin codeg-native`（已经编好，没改代码就不用重编）。

不花额度的做法（假 agent）：

```bash
cd /data/Project/codeg
native/target/release/examples/fake_agent_setup .native-work/try-data .native-work/try-workspace
native/target/release/codeg-native --data-dir .native-work/try-data
```

窗口出来后点 `try-workspace` 右边的「+」，选「Fake agent」，然后：

| 看什么 | 怎么看 | 应该是 |
|---|---|---|
| 中文输入 | 在输入框里用 fcitx5 打一句中文，中间夹几个英文单词 | 预编辑的拼音带下划线显示在光标处；候选窗贴着光标；上屏后中英文都对 |
| 回车 | 候选窗开着时按回车；没有候选窗时按回车；按 Shift+Enter | 第一种只上屏不发送；第二种发送；第三种换行 |
| 选择器 | 点输入框下面的「Model: Fast」，选 Smart，然后发一句带 `model` 的话 | 按钮变成「Model: Smart」，回答是 `model=smart` |
| 一次对话 | 随便发一句（不带 `model`、`tools`、`code`） | 出现思考、文字、工具卡片和权限请求；点 Allow 后工具卡片打勾 |
| 工具卡片 | 发一句带 `tools` 的话；点某张卡片的标题行 | 命令、读文件、搜索、改文件四张卡片样式各不相同；点标题行展开或收起 |
| 代码块 | 发一句带 `code` 的话；点代码块右上角的「复制」，到别处粘贴；再用鼠标选一段文字复制 | 两段代码有颜色；粘贴出来的是那段代码；选中的文字能复制 |
| 中止 | 发 `slow`，等它输出几行后点「停止」 | 立刻停下，按钮变回「发送」 |
| 文字清晰度 | 两块屏上各看一眼，再把窗口从一块屏拖到另一块 | 文字始终清晰，不发虚 |
| 最大化 | 最大化、还原、贴边平铺 | 内容跟着窗口重排，没有黑边 |
| 关窗口 | 对话进行中直接关窗口，然后 `pgrep -af fake-agent` | 没有残留进程 |

想用真实的 Claude Code 看，同一个窗口里新建会话时选「Claude Code」即可（适配器已经装好）。

## 环境备忘

- 构建产物：`src-tauri/target/`（约 53 GB，含桌面和服务器两套）、`spikes/target/`。都在 `/data` 上，都已被忽略。
- 2026-10-07 用户装了 `libxkbcommon-x11-devel`、`kdotool`、`mold`、`hyperfine`。`spikes/.cargo/config.toml` 用 clang 加 mold 链接。
- 参考用的上游仓库克隆在 `.native-work/ref/`（gpui-kit、iced 0.14.0、egui 0.36.2），只读，不进版本库。
- 旧版 AppImage 的副本在 `.native-work/baseline/codeg.AppImage`，解包在 `.native-work/baseline/extract/`。
- 这台机器没装 `htop` 和 `vim`（有 `btop`、`nvim`、`vi`），终端测试用的是 btop 和 nvim。
- 测量脚本靠 `kdotool search --class <app_id>` 找窗口。三个原型的 app_id 是 `codeg-spike-gpui`、`codeg-spike-iced`、`codeg-spike-egui`。
- 原型的 release 二进制在 `spikes/target/release/spike-{gpui,iced,egui}`，已按最终源码编好，用户可以直接运行。
- 2026-10-07 阶段 3 冒烟时，经应用自己的安装入口往全局 npm 里装了 `@agentclientprotocol/claude-agent-acp`（在 mise 的 node 目录下）。这是 Claude Code 的 ACP 适配器，旧版 Codeg 用 Claude Code 也要装它。
- 同一次冒烟在 `~/.claude/projects/-data-Project-codeg--native-work-claude-workspace/` 下留了一个会话文件（四句测试对话）。不需要的话可以删掉这个目录。
- 原生端的草稿数据目录都在 `.native-work/` 下：`smoke-data`（导入的本机会话，截图不进仓库）、`session-data`（假 agent，每次冒烟重建）、`claude-data` 和 `claude-workspace`（真实 Claude Code 冒烟用）。
- `native/target/` 约 28 GB。
- release 二进制 84 MB（阶段 2 是 60 MB：会话相关代码约 9 MB，语法文件约 15 MB）。
