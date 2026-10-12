# 实测留档

每个里程碑在真窗口里跑过之后留下的截图。只放**不含真实会话内容**的截图：用假 agent 跑出来的，或者专门为冒烟测试发的几句话。带真实会话标题的截图留在 `.native-work/raw/native/`，不进仓库。

这些图都由 `docs/native/tools/smoke.py` 生成，重跑会覆盖。

`phase3/` 和 `phase4/` 是在真显示器上截的（深色主题）。`offscreen/` 下同名的目录是 `smoke.py --offscreen` 在离屏合成器里截的（浅色主题，窗口 1600×1000 逻辑像素里居中的那一块），两边互不覆盖。

## offscreen/

2026-10-08 离屏跑 `guard instance session terminal changes files` 留下的。`phase3/` 和 `phase4/` 里 1 到 4 号图的内容和下面各节同名的图一样，只是主题是浅色，状态栏多了「文件」开关。只在这里有的：

| 图 | 内容 |
|---|---|
| `phase4/5-files-tree.png` | 会话右边的「文件」面板：目录在前，`src` 和它下面中文名的目录各点开一层，`.git` 不列 |
| `phase4/5-files-code.png` | 点了 `src/main.rs`：下半是只读的代码编辑器，Rust 着色、行号、缩进线；标题换成文件路径 |
| `phase4/5-files-picture.png` | 点了一张图片：直接显示 |
| `phase4/5-files-plain.png` | 点了 40000 行的日志：超出编辑器的量，退回带行号的纯文本列表 |
| `phase4/5-files-refused.png` | 点了二进制文件：一句「二进制文件 — 不显示内容」 |
| `phase4/6-fonts-in-use.png` | 同一次运行回到会话页：整个界面按 18 放大，右边的代码是 Source Code Pro 16，下面的终端是 16，汉字和英文的列对得上 |
| `phase4/6-fonts-restarted.png` | 关掉重开：还没按任何东西，界面已经是 18 |
| `phase4/7-question.png` | 假 agent 经伴生程序提问：输入框上方的卡片，第一题（单选），题号 1/2 |
| `phase4/7-question-several.png` | 第二题（多选）勾了两项，下面是「提交」；卡片上方是那次工具调用 |
| `phase4/7-question-answered.png` | 答完之后：卡片消失，agent 回了一句「回答：…」，里面是选的那几项 |
| `phase4/8-note.png` | 给干活中的 agent 留言：输入框上方的「实时反馈」里是那句话，标着「已收到」；agent 的回复里也有它 |
| `phase4/10-mention.png` | 输入框里打了「对照 @ma」：上方列出文件夹里匹配的文件，名字在前、所在目录在后，第一条高亮 |
| `phase4/10-attached.png` | 取了一个、又附了一个名字带空格和括号的：输入框上方两个文件标签 |
| `phase4/10-sent.png` | 发出去之后：消息里是两个文件标签和打的字，agent 回答收到了两个文件且都读得到 |
| `phase4/9-delegation.png` | 委托：`delegate_to_agent` 那次工具调用下面多一张子 agent 的卡片（谁在做、完成用时、任务、它最后说的话、「查看会话」）；侧栏仍是三条，子会话不在列表里 |

设置页的截图一张都不进仓库（用户 2026-10-08 的决定）：页面下半是 agent 列表，能看出这台机器上装了哪些 agent、什么版本。冒烟把它们存在 `.native-work/raw/native/`（`fonts-settings.png`、`tools-settings.png`、`agents-settings.png`）。

2026-10-08 加了字体设置之后又跑了一遍（`guard instance session terminal changes files fonts agents`），这里的图都是这一遍的。

## phase3/

阶段 3：一次完整的对话。数字见 `PROGRESS.md`。

### 假 agent（`smoke.py session`，可随时重跑，不花额度）

| 图 | 内容 |
|---|---|
| `1-new-conversation.png` | 点文件夹上的「+」之后：选 agent 的空白页，输入框已聚焦，会话已连上，模型选择器已经换成 Smart |
| `2-permission.png` | 发出第一句话后：用户消息、思考、流式文字、工具卡片、权限请求，发送键变成停止键 |
| `3-allowed.png` | 点「Allow」之后：工具卡片打勾并带输出，回合结束；思考过程折成了一行 |
| `4-streaming.png` | 长回答正在流式输出 |
| `5-stopped.png` | 点停止之后 |
| `5b-model.png` | 问它用的是哪个模型：答的是第一句话之前选的那个 |
| `5c-tools.png` | 四种工具的卡片：命令（输出截到 14 行）、读文件（只显示路径）、搜索、改文件（逐行对比） |
| `5d-code.png` | 回答里的两段代码（Rust、Python）按语言着色，各带一个「复制」按钮；行内代码 |
| `5e-attached.png` | 一张图片附在输入框上方，带移除按钮；状态行右边是选文件的回形针 |
| `5f-image.png` | 图片随「看图」发出去，显示在用户消息里；假 agent 回答它收到了一张 PNG |
| `6-reopened.png` | 关掉窗口重新启动，从历史里打开同一个会话。没有启动 agent 进程 |
| `5g-background.png`、`5h-background-stopped.png` | 后台任务条（离屏窗口里截的，在 `offscreen/phase3/`）：标题栏下面两行，一个 shell（`sleep 400`）和一个 workflow（带进度和 token 数），各有「停止」；第二张是停掉 shell 之后只剩 workflow |
| `6-usage.png` | Token 用量页（离屏窗口里截的，在 `offscreen/phase4/`）：数据是冒烟脚本在独立 home 目录下造的 24 个会话。五个数字、构成条、按天的柱状趋势、三列分布、最费的会话 |
| `5-files-markdown.png` | Markdown 预览（离屏窗口里截的，在 `offscreen/phase4/`）：`README.md` 按排版显示，标题行上「预览」是选中的，旁边是「编辑源码」「新建」「刷新」 |
| `5-files-editing.png` | 文件面板的编辑状态（离屏窗口里截的，在 `offscreen/phase4/`）：标题行右边是「保存」「关闭」「刷新」 |
| `5-palette.png` | 命令面板（离屏窗口里截的，在 `offscreen/phase4/`）：搜索框里打了 `main`，下面「文件」一组里剩 `src/main.rs` |
| `0-welcome.png` | 欢迎页（离屏窗口里截的，在 `offscreen/phase4/`）：没有打开会话时主区居中显示问候语、会话数、五个起步按钮和一条用法提示 |
| `7-tasks.png` | 待办任务看板（离屏窗口里截的，在 `offscreen/phase4/`）：四列，「待办」里一张卡片，「等你处理」里一张待验收的卡片（1 个文件 +1 −0）；右边是它的详情：合并、继续处理、完成、取消、查看会话，下面是改动的文件。侧栏里多了任务的 worktree 和它的会话 |
| `7-automations.png`、`7-automation-run.png` | 自动化页面（离屏窗口里截的，在 `offscreen/phase4/`）：第一张是两条自动化（一条手动、一条「工作日 09:00」）和选中那条的详情，运行历史为空；第二张是点了「立即运行」之后，历史里一行「成功」，下面是假 agent 的回答，右边有「查看会话」，侧栏里多了那次运行的会话 |
| `4-remotes.png` | 远程管理（离屏窗口里截的，在 `offscreen/phase4/`）：「变更」面板分支栏下面列着两个编造的远程，`backup` 的地址里密码显示成圆点；下面是名称、地址两个输入框和「添加」 |
| `5-said.png`、`5-said-gone.png` | 提示条（离屏窗口里截的，在 `offscreen/phase4/`）：第一张是侧栏底部按钮上方叠着两条（上面是红叉的失败提示，后面露出前一条的边）；第二张是 7 秒后，都消失了 |
| `5-folder-commands.png`、`5-folder-command-run.png` | 文件夹命令（离屏窗口里截的，在 `offscreen/phase4/`）：第一张是状态栏上方的添加行（名称、命令、保存、取消），状态栏右边多了「命令」；第二张是跑了第一条命令之后，下面新开的终端里是它在该文件夹下的输出 |
| `1b-terminal-selected.png` | 终端里选中了一行（离屏窗口里截的，在 `offscreen/phase4/`）：`ls` 输出的第二行底色变蓝 |
| `5k-picture.png` | 工具调用带回来的图片（离屏窗口里截的，在 `offscreen/phase3/`）：「Image generation」卡片下面是一张带格子的渐变图。`6-reopened.png` 是重新打开后从历史里读出来的同一张 |
| `5l-compaction.png` | 上下文压缩（离屏窗口里截的，在 `offscreen/phase3/`）：假 agent 报告一次压缩，对话里是一条横线，写着压缩前后的 token 数、用时和触发方式，而不是一张工具卡片 |
| `3-groups.png` | 文件夹分组（离屏窗口里截的，在 `offscreen/phase4/`）：四个文件夹，一个在顶层，两个在蓝色的分组「工作」里，一个在橙色的分组「文档」里；分组里的文件夹缩进一级 |
| `4-credentials.png` | Git 凭据询问（离屏窗口里截的，在 `offscreen/phase4/`）：对着一个一律要凭据的服务器抓取，变更面板里出现的不是报错，而是输入框：服务器地址、用户名、密码或令牌、「保存凭据以供后续操作使用」、认证和取消 |
| `4-changes-side-by-side.png` | 并排对比（离屏窗口里截的，在 `offscreen/phase4/`）：变更面板里同一个改动分左右两栏，删掉的两行和加上的三行逐行对齐，各带行号，多出来的那一行左边是空的 |
| `7-task-live.png` | 实时看一个正在跑的任务（离屏窗口里截的，在 `offscreen/phase4/`）：待办引擎正在让假 agent 慢慢数数，打开这个任务的会话，看到的是它的提示词和正在一个个冒出来的数字，下面是「思考中」和「停止」；侧栏里任务的工作树排在仓库下面 |
| `7d-tiled.png` | 平铺显示（离屏窗口里截的，在 `offscreen/phase3/`）：两个打开的会话在主区里左右各占一栏，各有自己的标题栏和输入框，最前面的那一栏顶上有一条深色线 |
| `5i-selected.png`、`5j-quoted.png` | 选中与引用（离屏窗口里截的，在 `offscreen/phase3/`）：一条回复被选中（蓝底），输入框上方一行是选中的内容和「引用」「复制文本」；第二张是点了引用之后，输入框里是 `> 四个工具都跑完了。` |
| `6d-details.png` | 会话详情面板（离屏窗口里截的，在 `offscreen/phase3/`）：右边列出标题、会话 ID、扩展 ID、智能体、状态、文件夹、路径（冒烟用的临时目录）、时间，下面「Token 用量」一节只有时长（假 agent 不报 token） |
| `6c-branched.png` | 分叉之后（离屏窗口里截的，在 `offscreen/phase3/`）：标签和标题变成「[Fork] 重构登录模块」，侧栏里另有一行原名的会话，标题栏右边是「分叉会话」按钮，输入框上方一行「会话分叉成功」 |
| `6b-connected.png` | 点「连接」之后：不发话也连上了，模型选择器是上次选的 Smart |
| `7-not-installed.png` | 在第二个标签里选了一个哪里都没装的 agent：话先留着，给出安装按钮 |
| `7b-tabs.png` | 切回第一个标签。第二个标签上的黄点表示它在等你处理 |
| `7c-list.png` | 侧栏：会话改名为「重构登录模块」并置顶，搜索框里打了「登录」，只剩匹配的这一条 |

`6-reopened.png` 里最后一个工具卡片可能没有打勾、少一句收尾的话。这是核心记录自定义 agent 历史时的已知行为，不是界面的问题，见 `CORE_PATCHES.md`「观察到的核心行为」。

## phase4/

阶段 4 里不属于「一次对话」的部分。

### 终端（`smoke.py terminal`）

用的是 `/bin/sh` 加一个只有 `$` 的提示符，画面里没有用户名和主机名。

| 图 | 内容 |
|---|---|
| `1-terminal.png` | 底部的终端面板：`ls --color` 的颜色，汉字和英文混排时竖线对齐 |
| `2-terminal-less.png` | 全屏程序 `less` 占着屏幕 |
| `3-terminal-closed.png` | 打 `exit` 之后面板自己关掉 |

### 变更面板（`smoke.py changes`）

| 图 | 内容 |
|---|---|
| `4-log.png` | 「提交」面板（离屏窗口里截的，在 `offscreen/phase4/`）：三个提交，中间那个点开着，下面是它的完整说明、改的两个文件（各带增减行数）和第一个文件的 diff。状态栏上「提交」是选中的 |
| `4-changes.png` | 会话右边的「变更」面板：一个改过的文件和一个新文件（各带一个勾），下面是选中文件的 diff，最底下是提交说明和「提交代码」按钮。侧栏顶上是「打开文件夹」，状态栏右边是「变更」「终端」两个开关 |

### 真实的 Claude Code（`smoke.py claude`，几句很短的话，会用订阅额度）

跑过两次：2026-10-07（阶段 3 结束时）和 2026-10-08（阶段 4 做了一批之后）。除了 `claude-1-not-installed.png` 是第一次的（那时本机还没装适配器），其余都是第二次的。

| 图 | 内容 |
|---|---|
| `claude-1-not-installed.png` | 本机当时没装 `claude-agent-acp` 适配器：给出安装按钮 |
| `claude-1b-selectors.png` | 新建会话后、发话之前：Claude Code 报上来的四个选择器（模式、模型、强度、快速模式） |
| `claude-2-answer.png` | 「Reply with exactly: ok」的回答 |
| `claude-3-permission.png` | 让它建一个文件：Claude Code 自己的权限选项 |
| `claude-4-tool-done.png` | 允许之后：文件写好，工具卡片显示路径和新增的内容 |
| `claude-4b-image.png` | 附上一张图标问「图里是什么」，它描述了图标的样子 |
| `claude-5-streaming.png`、`claude-6-stopped.png` | 让它从 1 数到 300，中途停止 |
| `claude-7-reopened.png` | 关掉重开：标签自己回来，历史来自 Claude Code 自己的会话文件，没有启动 agent |
| `claude-8-resumed.png` | 接着问「我第一句问的是什么」，它答得出来：恢复的是同一个会话 |

`claude-4b`、`claude-5`、`claude-6` 的输入框里有一个「-」，不是程序打的：那几分钟屏幕被我点亮着、窗口在最前面，是那时候键盘上按到的。
