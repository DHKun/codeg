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
| 3 | `CLAUDE.md`、`AGENTS.md` | 在文件末尾各加了一节「原生桌面端（`native/`）」 | 任务说明要求补上原生端的构建和检查命令 | 加在最后，上游改前面的内容不会冲突。上游若在末尾也加了新节，两边都保留 |

## `native_api.rs` 里现在有什么

| 导出 | 包装的是 | 谁在用 |
|---|---|---|
| `list_all_conversations` 和 `ConversationFilter` | `commands::conversations::list_all_conversations_core` 和它的参数结构 | 侧栏会话列表 |
| `load_system_language_settings` | `commands::system_settings::load_system_language_settings` | 设置里的语言 |
| `SYSTEM_LANGUAGE_SETTINGS_KEY`、`LANGUAGE_SETTINGS_UPDATED_EVENT` | `commands::system_settings` 里同名的两个常量 | 写入语言设置并广播 |

## 没有改核心、而是在原生端绕过去的地方

这些地方核心里没有可以直接调用的东西，原生端自己照着做了一份。它们不算核心补丁，但合并上游时要留意上游那边的实现有没有变。

| 原生端的位置 | 对应的上游实现 | 说明 |
|---|---|---|
| `native/src/core.rs` 的 `APPEARANCE_MODE_KEY` | `commands/windows.rs` 的 `APPEARANCE_MODE_DB_KEY` | 那个文件只在 Tauri 构建里存在。键名 `appearance_mode` 和取值 `system` / `light` / `dark` 是照抄的 |
| `native/src/core.rs` 的 `set_language_settings` | `commands/system_settings.rs` 的 `update_system_language_settings` | 上游那个函数带 Tauri 参数。原生端写同一个键、发同一个事件 |
| `native/src/core.rs` 的 `Core::boot` | `src/bin/codeg_server.rs` 的 `async_main` | 启动顺序照抄到建路由之前。上游往启动流程里加东西时，这里要跟着看要不要加 |
