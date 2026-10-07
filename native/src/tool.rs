//! What a tool call is about, read out of what the agent sent: which kind
//! of tool it is, and the part of its input worth showing for that kind
//! (the command, the file, the change, the pattern).
//!
//! The kinds and the names that fall under them follow the web UI's
//! `src/lib/adapters/tool-kind-classifier.ts`, less the kinds this build
//! has no card of its own for yet (todo lists, sub-agents, memory), which
//! are shown as [`ToolInput::Other`].

use gpui_kit::SharedString;
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Command,
    Read,
    Edit,
    Search,
    Fetch,
    Other,
}

/// The kind of the tool an agent calls by this name.
pub fn classify(name: &str) -> ToolKind {
    match name.to_lowercase().trim() {
        "bash" | "exec_command" | "shell" | "powershell" | "execute_command" | "run_command" => ToolKind::Command,
        "read" | "read file" | "read_file" | "view" => ToolKind::Read,
        "edit" | "write" | "notebookedit" | "apply_patch" | "str_replace" | "create_file" | "write_to_file"
        | "replace_in_file" => ToolKind::Edit,
        "grep" | "glob" | "search" | "find" | "ls" | "list_files" | "list_code_definition_names" => ToolKind::Search,
        "webfetch" | "websearch" | "fetch" | "browser" | "browser_action" | "web_search" => ToolKind::Fetch,
        _ => ToolKind::Other,
    }
}

/// The kind of a live tool call. The protocol names a kind itself; where it
/// only says "other", the first word of the call's title is usually the
/// tool's name.
pub fn kind_of_live(protocol_kind: &str, title: &str) -> ToolKind {
    match protocol_kind {
        "execute" => ToolKind::Command,
        "read" => ToolKind::Read,
        "edit" | "delete" | "move" => ToolKind::Edit,
        "search" => ToolKind::Search,
        "fetch" => ToolKind::Fetch,
        _ => classify(title.split_whitespace().next().unwrap_or_default()),
    }
}

/// The part of a tool call's input that its card shows.
#[derive(Clone, Debug, PartialEq)]
pub enum ToolInput {
    Command(SharedString),
    Read { path: SharedString },
    /// A change to a file: what was there and what replaces it. Writing a
    /// whole file has nothing removed.
    Edit { path: SharedString, removed: SharedString, added: SharedString },
    Search { query: SharedString, scope: Option<SharedString> },
    Fetch(SharedString),
    /// The input's fields one to a line, in the agent's order; or, when it
    /// is not a JSON object, the text as it came.
    Other(SharedString),
}

const PATH_KEYS: [&str; 6] = ["file_path", "path", "filePath", "notebook_path", "target_file", "filename"];

/// Read a tool call's input for its kind. Input that lacks what the kind
/// needs (agents differ, and so do versions of one agent) falls back to
/// [`ToolInput::Other`], so nothing the agent sent is hidden.
pub fn parse_input(kind: ToolKind, raw: &str) -> ToolInput {
    let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(raw) else {
        let text: SharedString = raw.trim().to_string().into();
        return if kind == ToolKind::Command { ToolInput::Command(text) } else { ToolInput::Other(text) };
    };
    let text = |keys: &[&str]| -> Option<SharedString> {
        keys.iter().find_map(|key| match fields.get(*key)? {
            Value::String(text) if !text.is_empty() => Some(text.clone().into()),
            // `["bash", "-lc", "ls"]`
            Value::Array(parts) => {
                let words: Vec<&str> = parts.iter().filter_map(Value::as_str).collect();
                (!words.is_empty()).then(|| words.join(" ").into())
            }
            _ => None,
        })
    };
    let shown = match kind {
        ToolKind::Command => text(&["command", "cmd", "script"]).map(ToolInput::Command),
        ToolKind::Read => text(&PATH_KEYS).map(|path| ToolInput::Read { path }),
        ToolKind::Edit => text(&PATH_KEYS).map(|path| ToolInput::Edit {
            path,
            removed: text(&["old_string", "old_str", "oldText", "old_text"]).unwrap_or_default(),
            added: text(&["new_string", "new_str", "newText", "new_text", "content", "file_text"]).unwrap_or_default(),
        }),
        ToolKind::Search => text(&["pattern", "query", "regex", "glob"])
            .map(|query| ToolInput::Search { query, scope: text(&["path", "directory", "dir", "include"]) }),
        ToolKind::Fetch => text(&["url", "query"]).map(ToolInput::Fetch),
        ToolKind::Other => None,
    };
    shown.unwrap_or_else(|| ToolInput::Other(fields_text(&fields).into()))
}

fn fields_text(fields: &Map<String, Value>) -> String {
    let lines: Vec<String> = fields
        .iter()
        .filter(|(_, value)| !value.is_null())
        .map(|(key, value)| match value {
            Value::String(text) => format!("{key}: {}", text.trim_end()),
            other => format!("{key}: {other}"),
        })
        .collect();
    lines.join("\n")
}

/// One line of a change as shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffLine {
    Context(String),
    Removed(String),
    Added(String),
    /// Lines left out.
    Gap,
}

/// The change from `removed` to `added`, line by line: the lines both
/// start with and both end with are context (at most `context` of each
/// shown), what lies between is taken out and put in.
///
/// Agents send the two sides of a replacement, not a patch, and usually
/// include unchanged lines around the change to anchor it. Trimming those
/// is enough to show what changed; no line matching is done inside.
pub fn diff(removed: &str, added: &str, context: usize) -> Vec<DiffLine> {
    let (old, new): (Vec<&str>, Vec<&str>) = (removed.lines().collect(), added.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a == b).count();

    let mut lines = Vec::new();
    if head > context {
        lines.push(DiffLine::Gap);
    }
    lines.extend(old[head.saturating_sub(context)..head].iter().map(|line| DiffLine::Context(line.to_string())));
    lines.extend(old[head..old.len() - tail].iter().map(|line| DiffLine::Removed(line.to_string())));
    lines.extend(new[head..new.len() - tail].iter().map(|line| DiffLine::Added(line.to_string())));
    let after = &old[old.len() - tail..];
    lines.extend(after.iter().take(context).map(|line| DiffLine::Context(line.to_string())));
    if tail > context {
        lines.push(DiffLine::Gap);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_are_told_apart_by_name_and_live_calls_by_what_the_protocol_says() {
        assert_eq!(classify("Bash"), ToolKind::Command);
        assert_eq!(classify("Read"), ToolKind::Read);
        assert_eq!(classify(" Write "), ToolKind::Edit);
        assert_eq!(classify("Grep"), ToolKind::Search);
        assert_eq!(classify("WebFetch"), ToolKind::Fetch);
        assert_eq!(classify("TodoWrite"), ToolKind::Other);

        assert_eq!(kind_of_live("execute", "Run the tests"), ToolKind::Command);
        assert_eq!(kind_of_live("delete", "Remove a.txt"), ToolKind::Edit);
        // "other" says nothing; the title starts with the tool's name.
        assert_eq!(kind_of_live("other", "Grep TODO in src"), ToolKind::Search);
        assert_eq!(kind_of_live("other", ""), ToolKind::Other);
    }

    #[test]
    fn each_kind_shows_its_own_part_of_the_input() {
        assert_eq!(
            parse_input(ToolKind::Command, r#"{"command":"cargo test","description":"Run the tests"}"#),
            ToolInput::Command("cargo test".into())
        );
        assert_eq!(parse_input(ToolKind::Command, r#"{"cmd":["bash","-lc","ls"]}"#), ToolInput::Command("bash -lc ls".into()));
        assert_eq!(
            parse_input(ToolKind::Read, r#"{"file_path":"/w/a.rs","limit":20}"#),
            ToolInput::Read { path: "/w/a.rs".into() }
        );
        assert_eq!(
            parse_input(ToolKind::Edit, r#"{"file_path":"/w/a.rs","old_string":"a\nb","new_string":"a\nc"}"#),
            ToolInput::Edit { path: "/w/a.rs".into(), removed: "a\nb".into(), added: "a\nc".into() }
        );
        // Writing a whole file: nothing is removed.
        assert_eq!(
            parse_input(ToolKind::Edit, r#"{"file_path":"/w/a.txt","content":"hi\n"}"#),
            ToolInput::Edit { path: "/w/a.txt".into(), removed: "".into(), added: "hi\n".into() }
        );
        assert_eq!(
            parse_input(ToolKind::Search, r#"{"pattern":"TODO","path":"src"}"#),
            ToolInput::Search { query: "TODO".into(), scope: Some("src".into()) }
        );
        assert_eq!(parse_input(ToolKind::Fetch, r#"{"url":"https://example.com"}"#), ToolInput::Fetch("https://example.com".into()));
    }

    #[test]
    fn input_a_kind_cannot_read_is_shown_whole() {
        // In the agent's own order, nulls left out.
        assert_eq!(
            parse_input(ToolKind::Other, r#"{"file_path":"/w/a.txt","content":"hi\n","limit":3,"all":false,"cwd":null}"#),
            ToolInput::Other("file_path: /w/a.txt\ncontent: hi\nlimit: 3\nall: false".into())
        );
        // An edit with no file named: nothing is guessed.
        assert_eq!(
            parse_input(ToolKind::Edit, r#"{"patch":"*** Begin Patch"}"#),
            ToolInput::Other("patch: *** Begin Patch".into())
        );
        // Not JSON at all.
        assert_eq!(parse_input(ToolKind::Command, "ls -la\n"), ToolInput::Command("ls -la".into()));
        assert_eq!(parse_input(ToolKind::Read, "[1,2]"), ToolInput::Other("[1,2]".into()));
    }

    #[test]
    fn a_change_is_shown_between_the_lines_it_shares() {
        use DiffLine::{Added, Context, Gap, Removed};
        let line = |text: &str| text.to_string();
        let old = "fn main() {\n    let a = 1;\n    let b = 2;\n    old();\n    done();\n}";
        let new = "fn main() {\n    let a = 1;\n    let b = 2;\n    new();\n    newer();\n    done();\n}";
        assert_eq!(
            diff(old, new, 1),
            [
                Gap,
                Context(line("    let b = 2;")),
                Removed(line("    old();")),
                Added(line("    new();")),
                Added(line("    newer();")),
                Context(line("    done();")),
                Gap,
            ]
        );
        // A new file is all additions; nothing in common is nothing shown.
        assert_eq!(diff("", "a\nb", 2), [Added(line("a")), Added(line("b"))]);
        assert_eq!(diff("a", "b", 2), [Removed(line("a")), Added(line("b"))]);
        assert_eq!(diff("same\n", "same\n", 2), [Context(line("same"))]);
    }
}
