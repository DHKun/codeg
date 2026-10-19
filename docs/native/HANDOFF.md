# 交接说明

给接手这项工作的 AI（以及之后再接回来的）。这项工作是用原生 Rust GUI（gpui）重写 Codeg 的桌面端，代码在 `native/`，全部文档在 `docs/native/`。你看不到之前的对话，需要知道的都在这些文件里；这里没写、文件里也查不到的，按下面「什么时候停下来问用户」办。

## 先读什么（按顺序）

1. 本文件，全部。
2. `PROGRESS.md` 的「当前状态」和「下一步」两节（文件很长，其余部分需要时再查）。
3. `PARITY.md` 里你要做的那几行，和第 1 节的背景任务表。
4. `ARCHITECTURE.md` 的目录结构、和你要做的功能最像的那一节（比如设置页的表单看「模型供应商」「聊天渠道」）、「测试」一节。
5. 需要时再看：`REWRITE_PROMPT.md`（用户最初的任务说明，下面的规矩大多出自这里）、`CORE_PATCHES.md`（对上游文件的改动）。

## 当前交接点

- **起点**：分支 `native-rewrite` 上最后一次改本文件的那个提交（`git log -1 --format=%h -- docs/native/HANDOFF.md`）。那时工作区干净，原生端全量测试和 clippy 都是绿的。开工前先用 `git log --oneline` 确认它之后没有别的提交；有的话，先读那些提交和它们写的交接。
- **上一位做完的**：6.2 的一大半（见 `PROGRESS.md`「阶段 4 已做的」最上面几段，和下面的交接记录）。之前是第 10 组聊天渠道；调试构建只留行号表（编译缓存曾涨到 368 GB）。
- **交给你的任务**，按顺序，**做完一项提交一项**：
  1. **6.2 各智能体专门的配置面板，还剩这些**（已做的：Codex 的账号登录、四个开关、供应商的模型列表；CodeBuddy、DeepSeek 的环境变量表单；Grok、Cursor 的结构化表单；Kimi Code 的完整表单——做法都在 `ARCHITECTURE.md`「配置管理」，照着做）：
     - Pi（`pi-config-panel.tsx`，核心 `acp_update_pi_config_core`、`acp_pi_*_trust_*`、`acp_install_pi_binary_core` 等，都是 `pub(crate)`，要在 `native_api.rs` 加包装）。
     - Antigravity（`antigravity-config-panel.tsx`，含登录 `acp_antigravity_login_*`：要对外联网，只给程序本身，照 Codex 设备码登录的门做）。
     - OpenCode：`opencode-behavior-section`、`opencode-permissions-section`、`opencode-plugins-modal`、`opencode-connect-dialog`（核心 `opencode_*`）。注意它的配置文件允许注释，不能整份重写。
     - Hermes（`config.yaml`）、Cline、DeepSeek 的模型列表（`deepseek-model-list-editor.tsx`）、Cursor 和 Qoder 的登录状态（要运行它们的 CLI：只给程序本身）、Codex 的「自定义接口」方式。
     - 旧版每个面板旁边的 `*.test.tsx` 写着它该有的行为，是很好的验收清单。
     - **这些面板写的是用户真实的智能体配置文件**。读写都要过 `Core::may_touch_agent_files()`，测试必须在 `Sandbox` 里；对外的网络请求在测试里用自己起的替身（照 `tests/settings.rs` 末尾的 `kimi_endpoint`）。
  2. 6.2 做完后，做 `PROGRESS.md`「打算的下一步顺序」里 ⑤ 的零碎项：数学公式和 mermaid（1.9）、导出为图片、文件夹拖动排序、分栏拆分、三栏合并编辑器、图片对比和与分支对比、MCP 市场、从 ACP 注册表选智能体（6.3）、用量看板的筛选（13.1）。挑一项做一项。
  3. 画布（第 11 组）最后做。它要设计（自绘画布、在画布里嵌消息列表和终端），动手前先在 `ARCHITECTURE.md` 写清楚做法。
- **不要做的**：桌宠（用户说先不做）；computer use（暂不做）；服务器模式、内嵌 Web 服务、远程工作区（暂不做）；内嵌浏览器（用户定了走 BrowserSkill）；应用内自动更新（用户定了不做）。

## 硬规矩

违反其中任何一条，都可能伤到用户的真实数据、花掉他的额度，或者打扰他正在用的桌面。

### 用户的数据和机器

- **不要在用户的真实数据上启动原生端。** 真实数据是 `~/.local/share/app.codeg`、`~/.config/app.codeg`、`~/.codeg`。装好的那一份（`~/.local/bin/codeg`、`~/.local/lib/codeg-native/`）用的就是真实数据：**不要运行它**。第一次在真实数据上启动留给用户。开发和测试一律用 `.native-work/` 下或测试自己的临时目录，比如 `native/target/release/codeg-native --data-dir .native-work/xxx-data`。
- **不要跑 `docs/native/tools/install.sh`**（重新安装由用户或接回的人决定）。
- **不碰真实的智能体目录、钥匙串和用户的仓库。** 智能体目录指 `~/.claude`、`~/.codex`、`~/.gemini` 等。测试用 `native/tests/common` 的 `Sandbox`：它把 `HOME`、`CODEG_HOME`、`CODEG_DATA_DIR`、`XDG_*_HOME` 都指到临时目录，并去掉 `SSH_ASKPASS`、`SSH_ASKPASS_REQUIRE`、`GIT_ASKPASS`。注意 `native/src/ui.rs` 里的模块内测试用的是**真实 HOME**，所以一个视图不能一创建就去读机器上的东西，要等它 `show` 的时候才读。
- 测试和冒烟不发桌面通知，不往托盘放东西。
- **机密**：核心的解析器会读用户真实的会话和配置。令牌、密钥、会话内容**不写进日志、测试数据、文档、提交**。原生端自己的日志只记数量和状态（`tracing::info!("[native] xxx={}", n)` 这种）。
- 不改用户的 shell 配置。`~/.zshenv` 里的 `unset ARGV0` 别动。
- 需要系统包时停下来，给用户一条 `sudo dnf install -y …` 让他自己跑。安全类工具只检测、不安装。

### 代码里的门（不要绕开，新功能照着加）

- `Core` 只有程序本身（`main.rs` 传 `Launch.real_agents`，于是调 `allow_built_in_agents`）才能启动、安装、卸载内置的智能体。测试用假 agent（`native/tests/fake_agent.py`，注册成自定义 agent），不依赖本机装了哪些真 agent。
- 碰智能体自己文件的操作都要先过 `Core::may_touch_agent_files()`：技能、MCP 写入、技能包、供应商的启用停用、配置文件读写、带会话的备份。测试要先 `core.allow_agent_files()`，而且必须在 `Sandbox` 里。
- 对外连接的操作要先过 `Core::may_reach_channels()`：聊天渠道的连接、测试，渠道后台。测试要先 `core.allow_channels()`，而且存的地址必须指向测试自己起的替身。
- 钥匙串的代码只在 cargo feature `os-keyring` 下编译，只有 `install.sh` 打开它，产物在 `native/target/installed/`。开发和测试的构建把令牌存在数据目录的 `tokens.json`。

### 额度和桌面

- **真实智能体的冒烟会花用户的订阅额度**：`smoke.py claude`，以及任何连真 Claude Code / Codex 的操作，用户没说就不跑。
- **不带 `--offscreen` 的冒烟会在用户的屏幕上弹窗口、抢键盘**，用户没说就不跑。startup、wayland、geometry、idle、long 这几项只能在真屏幕上测，所以同样要等用户说。功能检查一律用 `python3 docs/native/tools/smoke.py --offscreen <检查名>`。
- 跑完清理进程：`pgrep -af fake-agent`、`pgrep -x codeg-native` 应该什么都没有。用户自己开着的 codeg-native 不要动（离屏冒烟会把它记下、不去碰）。

### 仓库

- 只在分支 `native-rewrite` 上工作。提交用小的英文 conventional commit（`feat(native): …`、`fix(native): …`、`docs(native): …`），结尾加你自己的署名行。**不推送，不改写历史**（不 amend、不 rebase 已有提交、不 force）。
- 不删、不重写 `src/`（旧版前端，是对照的参照）。不为了「更干净」去重构核心里与任务无关的代码。不删 macOS / Windows 的代码。
- 上游文件（`src-tauri/` 里除 `native_api.rs` 以外的、仓库根的说明文件）尽量不改。必须改的，每一处都记进 `CORE_PATCHES.md`。需要核心里 `pub(crate)` 的东西，就在 `src-tauri/src/native_api.rs` 里加包装，不改原来的可见性。核心的错误类型是私有的，原生端用 `core.rs` 里的 `words!()`、`refused!()`、`failure!()` 转。
- 许可证：Zed 的应用代码是 GPL，**不能**抄进这个 Apache-2.0 的仓库。gpui-kit 本身可以用。
- **设置页、导入、MCP、账号、配置页的截图不进仓库**，它们会露出机器上的东西。离屏冒烟把这些截到 `.native-work/raw/native/`。冒烟跑完 `git checkout -- docs/native/evidence/offscreen`，别把无意中变了的截图提交上去。
- 大文件（构建产物、下载的东西）放 `/data` 下，不放 `/home` 和 `/tmp`。所有 cargo 命令前加 `CARGO_HOME=/data/Project/codeg/.native-work/cargo-home`（`check-core.sh` 自己会带）。
- **编译缓存**：用 `du -sh native/target src-tauri/target` 看一眼，某个 `target/debug` 超过约 60 GB 就整个删掉重编。`release` 和 `installed` 留着，冒烟和安装要用。删之前先确认没有 cargo 在跑。
- `install.sh` 或 `check-core.sh` 在跑的时候，不要改 `native/src`。

## 怎么干活

- **一项功能的流程**：
  1. 读旧版前端（`src/components/…`）和核心（`src-tauri/src/commands/…`），弄清它做什么、调哪些 `_core` 函数。
  2. 在 `native/src/` 写。设置页的新一栏照 `channels.rs`、`providers.rs` 的结构；`ui.rs` 里要接的地方照 `channels_view` 搜一遍，大约七处。
  3. 写单元测试，再在 `native/tests/` 里写整窗口测试。整窗口测试是 gpui 的无头窗口，真的点、真的打字，照 `tests/channels.rs`、`tests/forge.rs` 的写法；要连的外部服务在测试里自己起替身。
  4. 动了界面就在 `smoke.py` 里加一项离屏检查，或者扩已有的一项。
  5. 写文档。
- **「编译通过不算完成」**：功能要真的跑起来、真的被操作过，靠整窗口测试或离屏冒烟。没能验证的，在文档里明说。
- **每项的验收**：
  ```bash
  cd /data/Project/codeg/native
  export CARGO_HOME=/data/Project/codeg/.native-work/cargo-home
  cargo clippy --all-targets -- -D warnings      # 提交前必须干净
  cargo test                                     # 全量，约 5 分钟（第一次编译更久）
  ../docs/native/tools/build.sh                  # 动了界面时：release 版加伴生程序
  python3 ../docs/native/tools/smoke.py --offscreen <相关检查>
  ../docs/native/tools/check-core.sh --all       # 动了 src-tauri（包括 native_api.rs）时，12–15 分钟
  ```
- 改了 `native/Cargo.toml` 的依赖，一定跑一次离屏冒烟。曾经加了一个依赖以后测试全绿、程序却一启动就崩，见 `PROGRESS.md`「出过的岔子」。
- 界面文字：核心词库（`src/i18n/messages/`，原生端照样加载）里有现成的就用现成的；自己的放 `native/assets/messages/{zh-CN,en}.json` 的 `Native.<模块>` 下，两种语言都要有，并写一条测试确认词条都在。
- 粗体用 `FontWeight::BOLD`，不要用 `SEMIBOLD`：中文回退字体没有 600 的字重，会变成又细又灰。
- 长表单放在自己能滚动的区域里，按钮固定在下面，否则整窗口测试里会点不到（「not visible」）。
- 向用户汇报用中文。

## 什么时候停下来问用户

- 需要装系统包。
- 某个功能在 Wayland 下做不到和旧版一样。
- 要大改核心，或不得不破坏上游的构建。
- 推送或发布。
- 任务里没写、你又拿不准的取舍，尤其是会改用户真实文件、会花额度、会对外发东西的。

## 做完时必须留下

下一个接手的人靠这些接上：

1. 每项一个或几个提交；测试和 clippy 是绿的；`git status` 是空的。做到一半要停时，也要先把能提交的提交掉，并在第 4 条里写清楚停在哪。
2. `PARITY.md` 对应行改状态，写清做了什么、**没做什么**、**没验证什么**。
3. `PROGRESS.md`：更新「当前状态」；在「阶段 4 已做的」最上面加一段，照已有段落的格式写做了什么、怎么验证的、没验证的、没做的；只有用户本人能看的项加进「请用户检查」；新的疑问加进「未决问题」。
4. 本文件的「当前交接点」改成新的：起点提交号、做完了哪些、下一项是什么、做到一半的话停在哪个文件哪一步、踩过什么坑。
5. 「交接记录」末尾加一行。

## 交接记录

| 日期 | 谁 | 提交范围 | 做了什么 |
|---|---|---|---|
| 2026-10-14 | Claude Code（Opus 5.5） | 从头到本文件第一次提交 | 第 1 到第 9 组、第 12、13 组的大部分，安装（阶段 5），第 10 组聊天渠道；调试构建只留行号表；写本文件 |
| 2026-10-19 | Claude Code（Opus 5.5），交接后没人接手，自己接着做 | `e41780ed` 之后 | 6.2 的一大半：Codex 账号登录和开关、Codex 供应商的模型列表、CodeBuddy、DeepSeek、Grok、Cursor、Kimi Code 的表单；`smoke.py` 离屏时拒绝别的显示器 |
