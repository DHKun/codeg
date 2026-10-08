//! Files handed to an agent along with a prompt, and finding the file a
//! half-typed `@name` means.
//!
//! A file goes to the agent as a link to it (`file://…`), not as its
//! content: the agent reads it with its own tools. The core shows such a
//! link back in the user's message as an inline Markdown link, the same
//! form the Tauri build's composer writes; [`split_references`] takes those
//! out again so the message shows what was typed, with the files beside it.

use std::path::{Path, PathBuf};

use codeg_lib::acp::types::PromptInputBlock;

/// A file as a prompt refers to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRef {
    /// What it is called on screen: its last path component.
    pub name: String,
    pub uri: String,
}

/// Characters a path segment keeps as they are in a uri: what JavaScript's
/// `encodeURIComponent` keeps, which is what the Tauri build encodes with.
fn kept(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte)
}

/// The `file://` uri of an absolute path: every segment percent-encoded, so
/// a space, `#`, `?` or `%` in a name cannot change what the uri means.
pub fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for (index, segment) in path.to_string_lossy().split('/').enumerate() {
        if index > 0 {
            uri.push('/');
        }
        for byte in segment.bytes() {
            if kept(byte) {
                uri.push(byte as char);
            } else {
                uri.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    uri
}

/// The path a `file://` uri names, percent-decoded. `None` for any other uri.
pub fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%').then(|| rest.get(at + 1..at + 3)).flatten().and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match hex {
            Some(byte) => {
                decoded.push(byte);
                at += 3;
            }
            None => {
                decoded.push(bytes[at]);
                at += 1;
            }
        }
    }
    Some(PathBuf::from(String::from_utf8_lossy(&decoded).into_owned()))
}

impl FileRef {
    pub fn of(path: &Path) -> FileRef {
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned());
        FileRef { name, uri: file_uri(path) }
    }

    /// The file as part of a prompt.
    pub fn to_block(&self) -> PromptInputBlock {
        PromptInputBlock::ResourceLink { uri: self.uri.clone(), name: self.name.clone(), mime_type: None, description: None }
    }
}

/// Whether the backslash at `at` escapes the character after it. A
/// backslash before white space escapes nothing (CommonMark).
fn escapes_next(text: &[char], at: usize) -> bool {
    text[at] == '\\' && text.get(at + 1).is_some_and(|next| !next.is_whitespace())
}

/// If `(destination)` starts at `start`, the index just past its `)` and
/// the destination itself, unwrapped and unescaped.
fn destination(text: &[char], start: usize) -> Option<(usize, String)> {
    if text.get(start) != Some(&'(') {
        return None;
    }
    let mut at = start + 1;
    let mut found = String::new();
    if text.get(at) == Some(&'<') {
        at += 1;
        while at < text.len() {
            if escapes_next(text, at) {
                found.push(text[at + 1]);
                at += 2;
                continue;
            }
            match text[at] {
                '>' => return (text.get(at + 1) == Some(&')')).then(|| (at + 2, found)),
                '<' | '\n' | '\r' => return None,
                other => found.push(other),
            }
            at += 1;
        }
        return None;
    }
    while at < text.len() {
        match text[at] {
            ')' => return (!found.is_empty()).then_some((at + 1, found)),
            other if other == '(' || other == '<' || other == '>' || other.is_whitespace() => return None,
            other => found.push(other),
        }
        at += 1;
    }
    None
}

/// A label as it was before it was escaped for Markdown.
fn unescaped(label: &[char]) -> String {
    let mut plain = String::new();
    let mut at = 0;
    while at < label.len() {
        if label[at] == '\\' && label.get(at + 1).is_some_and(|next| "\\`*_~[]()<>".contains(*next)) {
            plain.push(label[at + 1]);
            at += 2;
        } else {
            plain.push(label[at]);
            at += 1;
        }
    }
    plain
}

/// A user's message as the core shows it back, split into what was typed
/// and the files that went with it. The files are the `[name](file://…)`
/// links in it; any other link is part of what was typed and stays.
pub fn split_references(message: &str) -> (String, Vec<FileRef>) {
    let text: Vec<char> = message.chars().collect();
    let mut typed = String::new();
    let mut files = Vec::new();
    // Where the text not yet copied out starts, and the `[` not yet closed.
    let (mut copied, mut openers): (usize, Vec<usize>) = (0, Vec::new());
    let mut at = 0;
    while at < text.len() {
        if escapes_next(&text, at) {
            at += 2;
            continue;
        }
        match text[at] {
            '[' => openers.push(at),
            ']' => {
                if let Some(open) = openers.pop() {
                    let link = (at > open + 1).then(|| destination(&text, at + 1)).flatten();
                    if let Some((end, uri)) = link {
                        if uri.starts_with("file://") {
                            typed.extend(&text[copied..open]);
                            files.push(FileRef { name: unescaped(&text[open + 1..at]), uri });
                            copied = end;
                        }
                        openers.clear();
                        at = end;
                        continue;
                    }
                }
            }
            _ => {}
        }
        at += 1;
    }
    typed.extend(&text[copied..]);
    (typed.trim().to_string(), files)
}

/// The `@name` being typed just before the cursor: where its `@` is, and
/// what follows it. An `@` counts when it starts the text or follows white
/// space, and nothing after it up to the cursor is white space.
pub fn mention_at(text: &str, cursor: usize) -> Option<(usize, &str)> {
    let before = text.get(..cursor)?;
    let at = before.rfind('@')?;
    let query = &before[at + 1..];
    let starts_a_word = before[..at].chars().next_back().is_none_or(char::is_whitespace);
    (starts_a_word && !query.chars().any(char::is_whitespace)).then_some((at, query))
}

/// The `/name` being typed, when the text is nothing but that so far: what
/// follows the `/`, up to the cursor. A command is the first word of a
/// prompt, so a `/` later in the text, or one already followed by white
/// space, is not being typed as one.
pub fn command_at(text: &str, cursor: usize) -> Option<&str> {
    let typed = text.get(..cursor)?.strip_prefix('/')?;
    (!typed.chars().any(char::is_whitespace)).then_some(typed)
}

/// The files of a folder that `query` may mean, best first: a name that
/// begins with it, a name that has it inside, then a path that has it
/// inside; shorter paths before longer among equals. Letter case does not
/// matter. With nothing typed yet, the shortest paths.
pub fn matching<'a>(paths: &'a [String], query: &str, limit: usize) -> Vec<&'a str> {
    let query = query.to_lowercase();
    let mut ranked: Vec<(u8, usize, &str)> = paths
        .iter()
        .filter_map(|path| {
            let lower = path.to_lowercase();
            let name = lower.rsplit('/').next().unwrap_or(&lower);
            let rank = if query.is_empty() || name.starts_with(&query) {
                0
            } else if name.contains(&query) {
                1
            } else if lower.contains(&query) {
                2
            } else {
                return None;
            };
            Some((rank, path.len(), path.as_str()))
        })
        .collect();
    ranked.sort();
    ranked.truncate(limit);
    ranked.into_iter().map(|(_, _, path)| path).collect()
}

/// `text` as a Markdown quote for the composer: every line marked `> `.
/// The blank lines around it are dropped, the ones inside it kept inside
/// the quote (a bare `>`), and what trails a line cut off, so that two
/// spaces at an end do not become a line break. Empty when there is
/// nothing to see in `text`.
pub fn quote(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let Some(first) = lines.iter().position(|line| !line.trim().is_empty()) else { return String::new() };
    let last = lines.iter().rposition(|line| !line.trim().is_empty()).unwrap_or(first);
    lines[first..=last]
        .iter()
        .map(|line| match line.trim_end() {
            "" => ">".to_string(),
            line => format!("> {line}"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::{command_at, file_uri, matching, mention_at, path_of, split_references, FileRef};
    use codeg_lib::acp::types::PromptInputBlock;
    use std::path::Path;

    #[test]
    fn a_path_becomes_a_uri_the_way_the_other_build_writes_it_and_comes_back() {
        assert_eq!(file_uri(Path::new("/w/src/main.rs")), "file:///w/src/main.rs");
        // A space, a `#`, a `%`, and names that are not ASCII.
        let odd = Path::new("/home/u/我的 项目/a#1 (50%).md");
        let uri = file_uri(odd);
        assert_eq!(uri, "file:///home/u/%E6%88%91%E7%9A%84%20%E9%A1%B9%E7%9B%AE/a%231%20(50%25).md");
        assert_eq!(path_of(&uri).as_deref(), Some(odd));
        assert_eq!(path_of("https://example.com/a"), None);
        // A `%` that is not an escape is left as it is.
        assert_eq!(path_of("file:///a/100%").as_deref(), Some(Path::new("/a/100%")));

        let file = FileRef::of(odd);
        assert_eq!(file.name, "a#1 (50%).md");
        let PromptInputBlock::ResourceLink { uri: sent, name, .. } = file.to_block() else { panic!("a link") };
        assert_eq!((sent, name.as_str()), (uri, "a#1 (50%).md"));
    }

    #[test]
    fn the_files_of_a_message_are_told_from_what_was_typed() {
        // As the core writes them: the label escaped, an awkward destination in angle brackets.
        let message = "[main.rs](file:///w/src/main.rs)[b \\(1\\).ts](<file:///a/b (1).ts>)\n看一下这两个文件，参考 [文档](https://example.com/doc)。";
        let (typed, files) = split_references(message);
        assert_eq!(typed, "看一下这两个文件，参考 [文档](https://example.com/doc)。");
        assert_eq!(
            files,
            [
                FileRef { name: "main.rs".into(), uri: "file:///w/src/main.rs".into() },
                FileRef { name: "b (1).ts".into(), uri: "file:///a/b (1).ts".into() },
            ]
        );

        // Nothing but a file; and brackets that are no link at all.
        assert_eq!(split_references("[a.txt](file:///a.txt)"), (String::new(), vec![FileRef { name: "a.txt".into(), uri: "file:///a.txt".into() }]));
        let plain = "数组 a[0] 和 (括号)，还有 [没写完](file:///x";
        assert_eq!(split_references(plain), (plain.to_string(), Vec::new()));
        // A stray `[` before a real one does not hide it; an escaped one opens nothing.
        let (typed, files) = split_references("见 [oops [x.rs](file:///x.rs) 和 \\[y](file:///y)");
        assert_eq!((typed.as_str(), files.len()), ("见 [oops  和 \\[y](file:///y)", 1));
    }

    #[test]
    fn a_mention_is_the_word_after_an_at_sign_up_to_the_cursor() {
        assert_eq!(mention_at("@", 1), Some((0, "")));
        assert_eq!(mention_at("看 @src/ma", 11), Some((4, "src/ma")));
        assert_eq!(mention_at("看 @src/ma 然后", 11), Some((4, "src/ma")), "only up to the cursor");
        assert_eq!(mention_at("看 @src ma", 11), None, "a space ends it");
        assert_eq!(mention_at("a@b.com", 7), None, "an address is no mention");
        assert_eq!(mention_at("没有", 6), None);
        assert_eq!(mention_at("@文", 2), None, "a cursor inside a character is no place");
    }

    #[test]
    fn a_command_is_being_typed_while_the_text_is_one_word_after_a_slash() {
        assert_eq!(command_at("/", 1), Some(""));
        assert_eq!(command_at("/comp", 5), Some("comp"));
        assert_eq!(command_at("/compact now", 5), Some("comp"), "only up to the cursor");
        assert_eq!(command_at("/compact now", 12), None, "its argument is being typed, not its name");
        assert_eq!(command_at("see /compact", 12), None, "not the first word");
        assert_eq!(command_at("", 0), None);
    }

    #[test]
    fn the_files_offered_for_a_mention_put_names_before_paths() {
        let paths: Vec<String> =
            ["docs/main-notes.md", "src/main.rs", "src/domain/mod.rs", "README.md", "tests/remain.rs"].map(str::to_string).to_vec();
        // Begins with it, then has it in the name, then only in the path.
        assert_eq!(matching(&paths, "MAIN", 10), ["src/main.rs", "docs/main-notes.md", "tests/remain.rs", "src/domain/mod.rs"]);
        assert_eq!(matching(&paths, "src/", 10), ["src/main.rs", "src/domain/mod.rs"]);
        assert_eq!(matching(&paths, "", 2), ["README.md", "src/main.rs"]);
        assert!(matching(&paths, "nothing-like-it", 10).is_empty());
    }

    #[test]
    fn a_selection_is_quoted_line_by_line_as_one_quote() {
        use super::quote;
        assert_eq!(quote("第一行  \r\n\r\n第二行\n"), "> 第一行\n>\n> 第二行");
        assert_eq!(quote("\n\n  一句话\n\n"), ">   一句话");
        assert_eq!(quote("  \n\t\n"), "", "nothing to see, nothing to quote");
    }
}
