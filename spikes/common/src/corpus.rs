//! The shared content, generated from a fixed seed so every prototype renders
//! byte-identical input.

/// xorshift64*: small, deterministic, good enough to shuffle sample text.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug)]
pub struct Message {
    pub id: u32,
    pub role: Role,
    pub markdown: String,
}

const ZH: &[&str] = &[
    "这个函数在流式输出期间会被高频调用，所以要避免在里面做任何分配。",
    "我先看了一下现有的实现，问题出在事件合并的时机上。",
    "下面是修改后的版本，主要改了三处：缓存键、失效策略和并发控制。",
    "测试已经全部通过，覆盖了空输入、超长输入和中英文混排三种情况。",
    "如果窗口被拖到另一块显示器上，缩放倍数会变，布局需要重新计算。",
    "建议把这部分逻辑挪到后台线程，界面线程只负责绘制。",
    "注意：宽字符在终端里占两列，光标位置要按显示宽度来算。",
    "这里有一个容易忽略的边界条件，列表为空时不应该触发滚动。",
];

const EN: &[&str] = &[
    "The virtual list only lays out the rows that intersect the viewport.",
    "Streaming appends arrive as small chunks and are coalesced once per frame.",
    "I ran the full test suite and everything passes, including the snapshot tests.",
    "This keeps the UI thread free while the parser walks the session file.",
    "The fix is small, but it changes when the cache is invalidated.",
    "Let me know if you want the alternative that avoids the extra allocation.",
];

const MIXED: &[&str] = &[
    "把 `EventEmitter` 换成 `WebOnly` 变体之后，ACP 事件走 `InternalEventBus`，延迟从 12 ms 降到 2 ms 左右 🚀",
    "`cargo check --no-default-features --lib` 通过了 ✅，但 `clippy` 还报了两个 warning ⚠️。",
    "在 Wayland 下用 `wp_fractional_scale_v1` 拿到的缩放是 1.25，对应 120/96 DPI。",
    "这个 PR 修了 #392：Windows 上的 `\\\\?\\C:\\` 前缀没有被去掉，导致路径解析出错 🐛。",
];

const EMOJI: &[&str] = &["🎉", "✅", "🚀", "🐛", "⚠️", "📦", "🔥", "👀", "🧪", "📝"];

const CODE: &[(&str, &str)] = &[
    (
        "rust",
        "pub async fn emit_with_state(\n    state: &Arc<RwLock<SessionState>>,\n    emitter: &EventEmitter,\n    payload: AcpEvent,\n) {\n    // 写锁内完成 apply + seq 分配\n    let mut s = state.write().await;\n    s.apply_event(&payload);\n    s.event_seq += 1;\n    let envelope = Arc::new(EventEnvelope { seq: s.event_seq, payload });\n    drop(s);\n    emitter.send(envelope);\n}",
    ),
    (
        "typescript",
        "export async function listConversations(params?: {\n  agent_type?: AgentType | null\n  search?: string | null\n}): Promise<ConversationSummary[]> {\n  // 走统一的 transport 抽象\n  return getTransport().call(\"list_conversations\", {\n    agentType: params?.agent_type ?? null,\n    search: params?.search ?? null,\n  })\n}",
    ),
    (
        "python",
        "def summarize(rows: list[dict]) -> dict:\n    \"\"\"按进程名汇总 PSS。\"\"\"\n    by_comm: dict[str, float] = {}\n    for row in rows:\n        by_comm[row[\"comm\"]] = by_comm.get(row[\"comm\"], 0.0) + row[\"pss_kb\"] / 1024\n    return {name: round(mb, 1) for name, mb in sorted(by_comm.items())}",
    ),
    (
        "bash",
        "# 不带 Tauri 编译核心\ncd src-tauri\ncargo check --no-default-features --lib\ncargo test --no-default-features --features server-bin --bin codeg-server --lib",
    ),
    (
        "json",
        "{\n  \"kind\": \"upsert\",\n  \"summary\": {\n    \"id\": 214,\n    \"title\": \"修复最大化后内容不重排\",\n    \"agent_type\": \"claude_code\",\n    \"status\": \"in_progress\"\n  }\n}",
    ),
];

const TABLE: &str = "| 检查项 | 结果 | 备注 |\n|---|---|---|\n| 原生 Wayland | ✅ | 不在 `xlsclients` 里 |\n| 分数缩放 1.25 | ✅ | 文字清晰 |\n| 中文输入 | ⚠️ | 候选窗位置偏了 4 px |\n| 5000 条消息滚动 | ✅ | p99 = 5.1 ms |";

fn paragraph(rng: &mut Rng, sentences: usize) -> String {
    let mut out = String::new();
    for i in 0..sentences {
        let sentence = match rng.below(5) {
            0 | 1 => *rng.pick(ZH),
            2 | 3 => *rng.pick(EN),
            _ => *rng.pick(MIXED),
        };
        if i > 0 && !out.ends_with(['。', '！', '？', ' ']) {
            out.push(' ');
        }
        out.push_str(sentence);
    }
    out
}

fn block(rng: &mut Rng) -> String {
    match rng.below(12) {
        0..=4 => {
            let sentences = 1 + rng.below(3);
            paragraph(rng, sentences)
        }
        5 => {
            let (lang, code) = *rng.pick(CODE);
            format!("```{lang}\n{code}\n```")
        }
        6 => (0..3 + rng.below(3))
            .map(|_| format!("- {}", rng.pick(ZH)))
            .collect::<Vec<_>>()
            .join("\n"),
        7 => (0..3 + rng.below(2))
            .map(|i| format!("{}. {}", i + 1, rng.pick(EN)))
            .collect::<Vec<_>>()
            .join("\n"),
        8 => TABLE.to_string(),
        9 => format!("> {}", rng.pick(MIXED)),
        10 => format!("### {} {}", rng.pick(EMOJI), rng.pick(&["修改说明", "Summary", "下一步", "Test plan"])),
        _ => format!(
            "**结论**：{} 详见 [文档](https://docs.codeg.app/zh/guide/tasks)。",
            rng.pick(ZH)
        ),
    }
}

fn assistant(rng: &mut Rng) -> String {
    // One message in fifteen is a long one.
    let blocks = if rng.below(15) == 0 { 8 + rng.below(5) } else { 1 + rng.below(4) };
    (0..blocks).map(|_| block(rng)).collect::<Vec<_>>().join("\n\n")
}

fn user(rng: &mut Rng) -> String {
    match rng.below(4) {
        0 => format!("{} 能再解释一下吗？", rng.pick(ZH)),
        1 => "帮我看看 `src-tauri/src/web/event_bridge.rs` 里的 `emit_event` 为什么会丢事件".to_string(),
        2 => format!("Can you add a test for this? {}", rng.pick(EMOJI)),
        _ => rng.pick(MIXED).to_string(),
    }
}

/// `count` alternating user / assistant messages.
pub fn messages(count: usize) -> Vec<Message> {
    let mut rng = Rng::new(0xC0DE_6);
    (0..count)
        .map(|i| {
            let role = if i % 2 == 0 { Role::User } else { Role::Assistant };
            let markdown = match role {
                Role::User => user(&mut rng),
                Role::Assistant => assistant(&mut rng),
            };
            Message { id: i as u32, role, markdown }
        })
        .collect()
}

/// The text streamed into the last message: about 6 KB of mixed Markdown.
pub fn stream_text() -> String {
    let mut rng = Rng::new(0x57_2EA4);
    let mut out = String::from("## 流式输出测试\n\n");
    while out.len() < 6_000 {
        out.push_str(&block(&mut rng));
        out.push_str("\n\n");
    }
    out
}

/// One fixed document for the Markdown rendering screenshot.
pub const SAMPLE_DOC: &str = r#"# Markdown 渲染检查 Rendering check

正文中英混排：The quick brown fox 跳过了那只懒狗。行内代码 `let x = 42;`，**粗体**，*斜体*，~~删除线~~，[链接](https://example.com)。

Emoji 回退：🎉 ✅ 🚀 🐛 ⚠️ 👨‍👩‍👧‍👦 🇨🇳 ❤️‍🔥，生僻字：𠮷 龘 㐀，全角符号：，。！？「」《》

## 列表

- 第一项 first item
  - 嵌套项 nested，带 `code`
  - 另一个嵌套项
- 第二项
1. 有序一
2. 有序二

> 引用：界面线程不能被后端阻塞。

## 表格

| 语言 | 行数 | 说明 |
|---|---:|---|
| Rust | 455665 | 后端核心 |
| TypeScript | 453677 | 网页前端 |
| 中文 | 6944 | 每个语言的文案行数 |

## 代码

```rust
fn main() {
    // 中文注释：打印问候
    let greeting = "你好，世界 🌏";
    println!("{greeting}");
}
```

```typescript
const scale: number = window.devicePixelRatio // 1.25
export const isFractional = (s: number) => !Number.isInteger(s)
```

```python
def fib(n: int) -> int:
    return n if n < 2 else fib(n - 1) + fib(n - 2)
```

```bash
cargo check --no-default-features --lib && echo "核心可以不带 Tauri 编译"
```

一行很长的文字用来检查换行：abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz0123456789 这是一段没有空格的中文长句用来检查中日韩文字在任意位置换行的行为是否正确以及标点是否会出现在行首。
"#;

/// Rust-looking source of about `lines` lines, for the code view.
pub fn code_file(lines: usize) -> String {
    let mut rng = Rng::new(0xF11E);
    let mut out = String::from("//! 生成的示例文件 generated sample\n\nuse std::collections::HashMap;\n\n");
    let mut count = 4;
    let mut index = 0;
    while count < lines {
        let body = format!(
            "/// 第 {index} 个函数：{doc}\npub fn handler_{index}(input: &str, cache: &mut HashMap<String, u64>) -> Option<u64> {{\n    let key = format!(\"{{}}-{index}\", input.trim());\n    if let Some(hit) = cache.get(&key) {{\n        return Some(*hit); // 命中缓存\n    }}\n    let value = input.bytes().fold({seed}u64, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u64));\n    cache.insert(key, value);\n    Some(value)\n}}\n\n",
            doc = rng.pick(ZH),
            seed = rng.below(10_000),
        );
        count += body.lines().count();
        out.push_str(&body);
        index += 1;
    }
    out
}

/// Two versions of one file, for the diff view.
pub fn diff_pair() -> (String, String) {
    let old = code_file(400);
    let new = old
        .lines()
        .enumerate()
        .filter_map(|(i, line)| match i % 37 {
            5 => None,
            11 => Some(format!("{line} // 修改过 changed")),
            20 => Some(format!("{line}\n    // 新增的一行 added line")),
            _ => Some(line.to_string()),
        })
        .collect::<Vec<_>>()
        .join("\n");
    (old, new)
}

/// [`diff_pair`] as unified diff text, for toolkits that only have a text
/// view to show it in.
pub fn unified_diff() -> String {
    let (old, new) = diff_pair();
    similar::TextDiff::from_lines(&old, &new)
        .unified_diff()
        .context_radius(3)
        .header("a/src/handlers.rs", "b/src/handlers.rs")
        .to_string()
}

#[derive(Clone, Debug)]
pub struct Node {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub title: String,
}

/// `count` nodes on a jittered grid, with edges to the right and downward.
pub fn canvas(count: usize) -> (Vec<Node>, Vec<(u32, u32)>) {
    let mut rng = Rng::new(0xCA_17A5);
    let columns = 25;
    let nodes: Vec<Node> = (0..count)
        .map(|i| Node {
            id: i as u32,
            x: (i % columns) as f32 * 300.0 + rng.below(60) as f32,
            y: (i / columns) as f32 * 190.0 + rng.below(40) as f32,
            w: 220.0,
            h: 120.0,
            title: format!("{} 会话 {i}", rng.pick(EMOJI)),
        })
        .collect();
    let mut edges = Vec::new();
    for i in 0..count {
        if i % columns + 1 < columns && i + 1 < count {
            edges.push((i as u32, (i + 1) as u32));
        }
        if i + columns < count && i % 3 == 0 {
            edges.push((i as u32, (i + columns) as u32));
        }
    }
    (nodes, edges)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_corpus_is_the_same_every_time() {
        let a = messages(200);
        let b = messages(200);
        assert_eq!(a.len(), 200);
        assert!(a.iter().zip(&b).all(|(x, y)| x.markdown == y.markdown));
        assert!(a.iter().any(|m| m.markdown.contains("```rust")));
        assert!(a.iter().any(|m| m.markdown.contains('|')));
    }

    #[test]
    fn the_stream_text_and_canvas_have_the_expected_size() {
        assert!(stream_text().len() >= 6_000);
        let (nodes, edges) = canvas(500);
        assert_eq!(nodes.len(), 500);
        assert!(edges.len() > 500);
        assert!(code_file(5_000).lines().count() >= 5_000);
        let diff = unified_diff();
        assert!(diff.starts_with("--- a/src/handlers.rs"));
        assert!(diff.lines().any(|line| line.starts_with('+') && line.contains("新增的一行")));
    }
}
