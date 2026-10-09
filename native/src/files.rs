//! The files of a folder: a tree that opens one directory at a time, and
//! under it what is in the file that was picked.
//!
//! For looking at what is there and what an agent wrote. The tree asks the
//! core for one directory when that directory is opened, so a large
//! repository costs what is looked at and no more.
//!
//! A text file is shown in the toolkit's code editor, set to read only:
//! coloured by its language, numbered, and its text can be selected,
//! copied and searched. A file that is too much for the editor (very long,
//! or with a line that is) is shown as plain lines instead. Editing is not
//! here.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::resizable::{resizable_panel, v_resizable};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;
use crate::picture;

/// The height of a line of the tree, at the interface's usual size; it
/// grows with the interface's font.
const ROW_HEIGHT: f32 = 24.0;
/// What is shown of one line. A file with everything on one line (a
/// minified script) would otherwise be laid out whole for one row.
const LINE_CHARS: usize = 2000;
/// What the editor is given at most. The toolkit says it is good for about
/// fifty thousand lines; what is over these is shown as plain lines.
const EDITOR_BYTES: usize = 1024 * 1024;
const EDITOR_LINES: usize = 30_000;

/// The language a file is coloured as, by the end of its name. Only the
/// languages this build carries a grammar for; anything else is plain text.
pub fn language_of(path: &str) -> &'static str {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    match name.rsplit_once('.').map(|(_, end)| end).unwrap_or(name.as_str()) {
        "rs" => "rust",
        "py" | "pyi" => "python",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "json" | "jsonc" => "json",
        "md" | "mdx" | "markdown" => "markdown",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "sh" | "bash" | "zsh" => "bash",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" => "cpp",
        "css" | "scss" => "css",
        "html" | "htm" => "html",
        "go" => "go",
        "java" => "java",
        "sql" => "sql",
        "diff" | "patch" => "diff",
        _ => "text",
    }
}

/// Whether the editor takes this text, or it is shown as plain lines.
pub fn fits_editor(text: &str) -> bool {
    text.len() <= EDITOR_BYTES
        && text.lines().count() <= EDITOR_LINES
        && text.lines().all(|line| line.len() <= LINE_CHARS || line.chars().count() <= LINE_CHARS)
}

/// One thing in a directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
}

/// One line of the tree as shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub depth: usize,
    pub name: String,
    /// From the folder's root, `/`-separated.
    pub path: String,
    pub dir: bool,
    pub opened: bool,
}

/// Which directories are known and which are open. Paths are relative to
/// the folder's root; the root itself is the empty path.
#[derive(Default)]
pub struct Tree {
    children: HashMap<String, Vec<Entry>>,
    opened: HashSet<String>,
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

impl Tree {
    /// What is in `dir`: directories first, then files, each by name
    /// without regard to case.
    pub fn set_children(&mut self, dir: &str, mut entries: Vec<Entry>) {
        entries.sort_by_key(|entry| (!entry.dir, entry.name.to_lowercase()));
        self.children.insert(dir.to_string(), entries);
    }

    pub fn is_loaded(&self, dir: &str) -> bool {
        self.children.contains_key(dir)
    }

    /// Open a closed directory or close an open one. Returns whether it is
    /// open now.
    pub fn toggle(&mut self, dir: &str) -> bool {
        if self.opened.remove(dir) {
            false
        } else {
            self.opened.insert(dir.to_string());
            true
        }
    }

    /// The directories whose content is on screen: the root and every open
    /// directory under open directories. These are what a refresh re-reads.
    pub fn shown_dirs(&self) -> Vec<String> {
        let mut dirs = vec![String::new()];
        dirs.extend(self.rows().into_iter().filter(|row| row.dir && row.opened).map(|row| row.path));
        dirs
    }

    /// The tree as lines, top to bottom.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        self.push_rows("", 0, &mut rows);
        rows
    }

    fn push_rows(&self, dir: &str, depth: usize, rows: &mut Vec<Row>) {
        for entry in self.children.get(dir).into_iter().flatten() {
            let path = join(dir, &entry.name);
            let opened = entry.dir && self.opened.contains(&path);
            rows.push(Row { depth, name: entry.name.clone(), path: path.clone(), dir: entry.dir, opened });
            if opened {
                self.push_rows(&path, depth + 1, rows);
            }
        }
    }

    /// Forget directories that are no longer there (their parent was read
    /// again and does not list them).
    fn prune(&mut self) {
        let listed: HashSet<String> = std::iter::once(String::new())
            .chain(self.children.iter().flat_map(|(dir, entries)| {
                entries.iter().filter(|entry| entry.dir).map(move |entry| join(dir, &entry.name))
            }))
            .collect();
        self.children.retain(|dir, _| listed.contains(dir));
        self.opened.retain(|dir| listed.contains(dir));
    }
}

/// What is shown of the file that was picked.
#[derive(Clone)]
pub enum Preview {
    Nothing,
    Loading,
    /// In the editor, coloured as this language.
    Code(&'static str),
    /// Too much for the editor: plain lines, long ones cut.
    Plain(Vec<SharedString>),
    Image(Arc<Image>),
    /// Not text and not a picture this build shows.
    Binary,
    /// Why there is nothing to show, in the core's words: too large,
    /// unreadable.
    Unavailable(SharedString),
}

/// Whether a file that starts with these bytes is something other than
/// text: the core's own rule, a zero byte near the start.
pub fn looks_binary(start: &[u8]) -> bool {
    start.contains(&0)
}

/// The lines of a file as the preview shows them.
pub fn lines_of(text: &str) -> Vec<SharedString> {
    text.lines()
        .map(|line| match line.char_indices().nth(LINE_CHARS) {
            Some((end, _)) => format!("{}…", &line[..end]).into(),
            None => line.to_string().into(),
        })
        .collect()
}

/// A file as it came off the disk, before it is put on screen.
enum Loaded {
    Code(String),
    Plain(Vec<SharedString>),
    Image(Arc<Image>),
    Binary,
    Failed(String),
}

/// What a file is before it is read as text: a picture, or not text at all.
fn look(full: &Path) -> Option<Loaded> {
    use std::io::Read as _;
    if let Some(image) = picture::from_file(full) {
        return Some(Loaded::Image(image));
    }
    let mut start = Vec::new();
    std::fs::File::open(full).ok()?.take(2048).read_to_end(&mut start).ok()?;
    looks_binary(&start).then_some(Loaded::Binary)
}

pub struct FilesView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    /// The window, for giving the editor its text when no frame is being
    /// drawn (a file comes off the disk whenever it comes).
    window: AnyWindowHandle,
    editor: Entity<EditorState>,
    root: Option<String>,
    tree: Tree,
    rows: Vec<Row>,
    selected: Option<String>,
    preview: Preview,
    /// Counts the previews asked for, so that one that comes back after a
    /// later one was asked for is dropped.
    asked: u64,
    /// Bumped when the folder changes, so that directory listings that were
    /// asked of the old one are dropped.
    generation: u64,
    tree_scroll: UniformListScrollHandle,
    preview_scroll: UniformListScrollHandle,
    /// The file in the editor is being changed, not only looked at.
    editing: Option<Editing>,
    /// Something to tell about the file shown: saved, or why not.
    said: Option<(SharedString, bool)>,
    /// A name is being typed: for something new, or for something there.
    naming: Option<Naming>,
    /// The line that asks whether it is really to be deleted.
    deleting: Option<String>,
    /// A Markdown file is shown as what it says, not as its source.
    rendered: bool,
}

/// What the panel asks of the window around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilesEvent {
    /// A terminal in this directory.
    Terminal(String),
    /// This file or directory, in Visual Studio Code.
    Code(String),
}

impl EventEmitter<FilesEvent> for FilesView {}

/// What a name being typed is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameFor {
    /// A new file or directory in this directory (the root is empty).
    New { parent: String, dir: bool },
    /// Another name for what is at this path.
    Rename { path: String, dir: bool },
}

struct Naming {
    what: NameFor,
    input: Entity<InputState>,
    since: std::time::Instant,
}

/// A file being edited.
struct Editing {
    path: String,
    /// What the core gave with the text: what it compares the file on
    /// disk against when asked to write.
    etag: String,
    /// The file's lines end in CR LF; the editor's do not.
    crlf: bool,
    /// The editor's text as it was read or last saved.
    saved: String,
    saving: bool,
    /// The file on disk is no longer what was read: saving asks first.
    conflict: bool,
}

impl FilesView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            core,
            catalog,
            window: window.window_handle(),
            editor: cx.new(|cx| EditorState::new(window, cx).line_number(true).soft_wrap(false)),
            root: None,
            tree: Tree::default(),
            rows: Vec::new(),
            selected: None,
            preview: Preview::Nothing,
            asked: 0,
            generation: 0,
            tree_scroll: UniformListScrollHandle::new(),
            preview_scroll: UniformListScrollHandle::new(),
            editing: None,
            said: None,
            naming: None,
            deleting: None,
            rendered: false,
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn root(&self) -> Option<&str> {
        self.root.as_deref()
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn preview(&self) -> &Preview {
        &self.preview
    }

    /// The text of the file that is shown, as shown: the editor's, or the
    /// plain lines. `None` while there is no text on screen.
    pub fn shown_text(&self, cx: &App) -> Option<String> {
        match &self.preview {
            Preview::Code(_) => Some(self.editor.read(cx).value().to_string()),
            Preview::Plain(lines) => Some(lines.join("\n")),
            _ => None,
        }
    }

    /// Look at another folder (or none).
    pub fn set_root(&mut self, root: Option<String>, cx: &mut Context<Self>) {
        // With changes not saved the panel stays where they are, whatever
        // conversation comes to the front.
        if self.root != root && self.is_dirty(cx) {
            return;
        }
        if self.root != root {
            self.editing = None;
            self.said = None;
            self.root = root;
            self.generation += 1;
            self.tree = Tree::default();
            self.rows.clear();
            self.selected = None;
            self.preview = Preview::Nothing;
            self.load(String::new(), cx);
            cx.notify();
        }
    }

    /// Read again every directory that is on screen: files an agent made
    /// appear, files it removed go.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        for dir in self.tree.shown_dirs() {
            self.load(dir, cx);
        }
    }

    fn load(&mut self, dir: String, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else { return };
        let (core, generation) = (self.core.clone(), self.generation);
        cx.spawn(async move |this, cx| {
            let listed = core.spawn({
                let (core, dir) = (core.clone(), dir.clone());
                async move { core.directory(Path::new(&root).join(&dir).to_string_lossy().into_owned()).await }
            });
            let entries = match listed.await {
                Ok(Ok(entries)) => entries,
                // A directory that cannot be read is shown empty.
                _ => Vec::new(),
            };
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                let entries = entries.into_iter().map(|(name, dir)| Entry { name, dir }).collect();
                this.tree.set_children(&dir, entries);
                this.tree.prune();
                this.rows = this.tree.rows();
                tracing::info!("[native] files rows={}", this.rows.len());
                cx.notify();
            });
        })
        .detach();
    }

    /// Put the path of a line on the clipboard: as it is under the folder,
    /// or from the root of the disk.
    pub fn copy_path(&self, path: &str, absolute: bool, cx: &mut App) {
        let text = match (&self.root, absolute) {
            (Some(root), true) => Path::new(root).join(path).to_string_lossy().into_owned(),
            _ => path.to_string(),
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// A line's place on disk; for a file with `dir`, the directory it is in.
    fn place(&self, path: &str, dir: bool) -> Option<String> {
        let full = Path::new(self.root.as_ref()?).join(path);
        let full = match dir && !full.is_dir() {
            true => full.parent()?.to_path_buf(),
            false => full,
        };
        Some(full.to_string_lossy().into_owned())
    }

    /// Open a line's file with whatever the desktop opens such files with.
    pub fn open_with_default(&self, path: &str, cx: &mut App) {
        if let Some(full) = self.place(path, false) {
            cx.open_with_system(Path::new(&full));
        }
    }

    /// Show a line's file in the desktop's file manager.
    pub fn reveal(&self, path: &str, cx: &mut App) {
        if let Some(root) = &self.root {
            cx.reveal_path(&Path::new(root).join(path));
        }
    }

    /// Show a file of the folder by its path, wherever the tree is open to.
    pub fn open(&mut self, path: &str, cx: &mut Context<Self>) {
        self.show(path.to_string(), cx);
        cx.notify();
    }

    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    /// Whether the file shown is Markdown shown as what it says.
    pub fn is_rendered(&self) -> bool {
        self.rendered && matches!(self.preview, Preview::Code("markdown")) && self.editing.is_none()
    }

    /// Show a Markdown file as what it says, or as its source again.
    pub fn toggle_rendered(&mut self, cx: &mut Context<Self>) {
        self.rendered = !self.rendered;
        cx.notify();
    }

    /// What a name is being typed for, if one is.
    pub fn naming(&self) -> Option<NameFor> {
        self.naming.as_ref().map(|naming| naming.what.clone())
    }

    /// Ask for the name of a new file or directory in `parent`, or for
    /// another name for what is there. Enter does it; leaving the box
    /// gives it up.
    pub fn begin_naming(&mut self, what: NameFor, window: &mut Window, cx: &mut Context<Self>) {
        let (now, placeholder) = match &what {
            NameFor::New { dir, .. } => {
                (String::new(), if *dir { "Folder.fileTreeTab.createDialog.placeholderDirectory" } else { "Folder.fileTreeTab.createDialog.placeholderFile" })
            }
            NameFor::Rename { path, dir } => (
                path.rsplit('/').next().unwrap_or(path).to_string(),
                if *dir { "Folder.fileTreeTab.renameDialog.placeholderDirectory" } else { "Folder.fileTreeTab.renameDialog.placeholderFile" },
            ),
        };
        let placeholder = self.catalog.t(placeholder);
        let input = cx.new(|cx| InputState::new(window, cx).default_value(now).placeholder(placeholder));
        input.update(cx, |state, cx| state.focus(window, cx));
        cx.subscribe(&input, |this, input, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => {
                let name = input.read(cx).value().to_string();
                this.finish_naming(name, cx);
            }
            // Not in the first moments: the menu it was chosen from hands
            // the focus about as it closes.
            InputEvent::Blur if this.naming.as_ref().is_some_and(|naming| naming.since.elapsed() > std::time::Duration::from_millis(300)) => {
                this.naming = None;
                cx.notify();
            }
            _ => {}
        })
        .detach();
        self.deleting = None;
        self.said = None;
        self.naming = Some(Naming { what, input, since: std::time::Instant::now() });
        cx.notify();
    }

    /// Do what the name was asked for, with `name`. An empty one does nothing.
    pub fn finish_naming(&mut self, name: String, cx: &mut Context<Self>) {
        let (Some(naming), Some(root)) = (self.naming.take(), self.root.clone()) else { return };
        let name = name.trim().to_string();
        if name.is_empty() {
            cx.notify();
            return;
        }
        // A file that is being changed keeps its name until that is settled.
        if let NameFor::Rename { path, .. } = &naming.what {
            if self.touches_unsaved(path, cx) {
                return;
            }
        }
        let core = self.core.clone();
        let what = naming.what.clone();
        cx.spawn(async move |this, cx| {
            let done = core.spawn({
                let (core, what) = (core.clone(), what.clone());
                async move {
                    match what {
                        NameFor::New { parent, dir } => core.create_entry(root, parent, name, dir).await,
                        NameFor::Rename { path, .. } => core.rename_entry(root, path, name).await,
                    }
                }
            });
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match (result, what) {
                    (Ok(made), NameFor::New { parent, dir }) => {
                        tracing::info!("[native] file tree: made a {}", if dir { "directory" } else { "file" });
                        // The directory it went into is open to show it.
                        if !parent.is_empty() && !this.tree.shown_dirs().contains(&parent) {
                            this.tree.toggle(&parent);
                        }
                        this.refresh(cx);
                        if !dir {
                            this.show(made, cx);
                        }
                    }
                    (Ok(now), NameFor::Rename { path, .. }) => {
                        tracing::info!("[native] file tree: renamed an entry");
                        // What is shown goes by its new name.
                        if let Some(selected) = this.selected.clone() {
                            if selected == path {
                                this.selected = Some(now.clone());
                            } else if let Some(rest) = selected.strip_prefix(&format!("{path}/")) {
                                this.selected = Some(format!("{now}/{rest}"));
                            }
                            if let Some(editing) = this.editing.as_mut() {
                                editing.path = this.selected.clone().unwrap_or_default();
                            }
                        }
                        this.refresh(cx);
                    }
                    (Err(error), NameFor::New { .. }) => {
                        this.said = Some((format!("{}: {error}", this.catalog.t("Folder.fileTreeTab.toasts.createFailed")).into(), true));
                    }
                    (Err(error), NameFor::Rename { .. }) => {
                        this.said = Some((format!("{}: {error}", this.catalog.t("Folder.fileTreeTab.toasts.renameFailed")).into(), true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Whether `path`, or something under it, is in the editor with
    /// changes not saved; said when so.
    fn touches_unsaved(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        let under = self.selected.as_deref().is_some_and(|selected| selected == path || selected.starts_with(&format!("{path}/")));
        if under && self.is_dirty(cx) {
            let unsaved = self.catalog.t("AcpAgentSettings.kimiCode.statusDirty");
            self.said = Some((unsaved.into(), true));
            cx.notify();
            return true;
        }
        false
    }

    /// Have a line ask whether it is really to be deleted.
    pub fn ask_delete(&mut self, path: &str, cx: &mut Context<Self>) {
        self.naming = None;
        self.deleting = Some(path.to_string());
        cx.notify();
    }

    /// The path of the line that is asking, if one is.
    pub fn asking_to_delete(&self) -> Option<&str> {
        self.deleting.as_deref()
    }

    /// Delete a file, or a directory with all that is in it. It does not
    /// go to the wastebasket.
    pub fn delete(&mut self, path: String, cx: &mut Context<Self>) {
        self.deleting = None;
        let Some(root) = self.root.clone() else { return };
        if self.touches_unsaved(&path, cx) {
            return;
        }
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let done = core.spawn({
                let (core, path) = (core.clone(), path.clone());
                async move { core.delete_entry(root, path).await }
            });
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        tracing::info!("[native] file tree: deleted an entry");
                        let gone = this.selected.as_deref().is_some_and(|selected| selected == path || selected.starts_with(&format!("{path}/")));
                        if gone {
                            this.selected = None;
                            this.editing = None;
                            this.preview = Preview::Nothing;
                        }
                        this.refresh(cx);
                    }
                    Err(error) => {
                        this.said = Some((format!("{}: {error}", this.catalog.t("Folder.fileTreeTab.toasts.deleteFailed")).into(), true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Whether the editor holds changes that are not on disk.
    pub fn is_dirty(&self, cx: &App) -> bool {
        self.editing.as_ref().is_some_and(|editing| self.editor.read(cx).value().as_ref() != editing.saved)
    }

    /// Whether the file was found changed on disk when it was to be saved.
    pub fn is_in_conflict(&self) -> bool {
        self.editing.as_ref().is_some_and(|editing| editing.conflict)
    }

    /// What was last said about the file shown.
    pub fn said(&self) -> Option<SharedString> {
        self.said.as_ref().map(|(said, _)| said.clone())
    }

    /// Make the file in the editor one that can be changed: read again
    /// through the core, which gives with it what it needs back to tell
    /// whether the file changed before it is saved.
    pub fn begin_edit(&mut self, cx: &mut Context<Self>) {
        let (Some(root), Some(path), Preview::Code(_), None) = (self.root.clone(), self.selected.clone(), &self.preview, &self.editing) else { return };
        self.said = None;
        self.asked += 1;
        let (asked, core, window) = (self.asked, self.core.clone(), self.window);
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let (core, path) = (core.clone(), path.clone());
                async move { core.file_for_edit(root, path).await }
            });
            let result = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.asked != asked {
                        return;
                    }
                    match result {
                        Ok(file) if file.readonly => this.said = Some(("File is read-only".into(), true)),
                        Ok(file) => {
                            let text = file.text.replace("\r\n", "\n");
                            this.editor.update(cx, |editor, cx| editor.set_value(text.clone(), window, cx));
                            this.editing = Some(Editing { path, etag: file.etag, crlf: file.crlf, saved: text, saving: false, conflict: false });
                        }
                        Err(error) => this.said = Some((error.into(), true)),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Write the editor's text to the file. Unless `overwrite`, only if
    /// the file on disk is still what was read: something else having
    /// written it meanwhile is said, and asked about.
    pub fn save(&mut self, overwrite: bool, cx: &mut Context<Self>) {
        let (Some(root), Some(editing)) = (self.root.clone(), self.editing.as_mut()) else { return };
        if editing.saving {
            return;
        }
        editing.saving = true;
        let text = self.editor.read(cx).value().to_string();
        let on_disk = if editing.crlf { text.replace('\n', "\r\n") } else { text.clone() };
        let (path, expected, core) = (editing.path.clone(), (!overwrite).then(|| editing.etag.clone()), self.core.clone());
        let bytes = on_disk.len();
        cx.spawn(async move |this, cx| {
            let written = core.spawn({
                let core = core.clone();
                async move { core.save_file(root, path, on_disk, expected).await }
            });
            let result = written.await.unwrap_or_else(|error| Err(crate::core::SaveError::Other(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                let saved = this.catalog.t("McpSettings.toasts.saveSuccess");
                let Some(editing) = this.editing.as_mut() else { return };
                editing.saving = false;
                match result {
                    Ok(etag) => {
                        tracing::info!("[native] file saved bytes={bytes}");
                        editing.etag = etag;
                        editing.saved = text;
                        editing.conflict = false;
                        this.said = Some((saved.into(), false));
                    }
                    Err(crate::core::SaveError::ChangedOnDisk) => {
                        tracing::info!("[native] file not saved: changed on disk");
                        editing.conflict = true;
                        this.said = None;
                    }
                    Err(crate::core::SaveError::Other(error)) => this.said = Some((error.into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Give up what was changed: the file is shown again as it is on disk.
    pub fn discard(&mut self, cx: &mut Context<Self>) {
        if let Some(editing) = self.editing.take() {
            self.said = None;
            self.show(editing.path, cx);
            cx.notify();
        }
    }

    /// Click a line: a directory opens or closes, a file is shown.
    pub fn pick(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(row) = self.rows.iter().find(|row| row.path == path).cloned() else { return };
        if row.dir {
            if self.tree.toggle(path) && !self.tree.is_loaded(path) {
                self.load(path.to_string(), cx);
            }
            self.rows = self.tree.rows();
        } else {
            self.show(path.to_string(), cx);
        }
        cx.notify();
    }

    fn show(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else { return };
        // Another file would take the editor, and the changes in it with it.
        if self.is_dirty(cx) {
            let unsaved = self.catalog.t("AcpAgentSettings.kimiCode.statusDirty");
            self.said = Some((unsaved.into(), true));
            cx.notify();
            return;
        }
        self.editing = None;
        self.said = None;
        self.selected = Some(path.clone());
        self.preview = Preview::Loading;
        self.asked += 1;
        let (asked, core, window) = (self.asked, self.core.clone(), self.window);
        let language = language_of(&path);
        cx.spawn(async move |this, cx| {
            let loaded = core.spawn({
                let core = core.clone();
                async move {
                    let full = Path::new(&root).join(&path);
                    if let Ok(Some(seen)) = tokio::task::spawn_blocking(move || look(&full)).await {
                        return seen;
                    }
                    match core.file_text(root, path).await {
                        Ok(text) if fits_editor(&text) => Loaded::Code(text),
                        Ok(text) => Loaded::Plain(lines_of(&text)),
                        Err(error) => Loaded::Failed(error),
                    }
                }
            });
            let loaded = loaded.await.unwrap_or_else(|error| Loaded::Failed(error.to_string()));
            // Through the window: the editor takes its text with one.
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.asked != asked {
                        return;
                    }
                    this.preview = match loaded {
                        Loaded::Code(text) => {
                            this.editor.update(cx, |editor, cx| {
                                editor.set_highlighter(language, cx);
                                editor.set_value(text, window, cx);
                            });
                            Preview::Code(language)
                        }
                        Loaded::Plain(lines) => {
                            this.preview_scroll.scroll_to_item(0, ScrollStrategy::Top);
                            Preview::Plain(lines)
                        }
                        Loaded::Image(image) => Preview::Image(image),
                        Loaded::Binary => Preview::Binary,
                        Loaded::Failed(why) => Preview::Unavailable(why.into()),
                    };
                    // What kind and how much, never which file or what is in it.
                    match &this.preview {
                        Preview::Code(language) => {
                            let lines = this.editor.read(cx).value().lines().count();
                            tracing::info!("[native] file shown kind=code language={language} lines={lines}");
                        }
                        Preview::Plain(lines) => tracing::info!("[native] file shown kind=plain lines={}", lines.len()),
                        Preview::Image(image) => tracing::info!("[native] file shown kind=image bytes={}", image.bytes.len()),
                        Preview::Binary => tracing::info!("[native] file shown kind=binary"),
                        _ => tracing::info!("[native] file shown kind=unavailable"),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn render_rows(&mut self, range: std::ops::Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let view = cx.entity().downgrade();
        let copy = self.catalog.t("Folder.fileTreeTab.copyPath");
        let labels = [
            (false, format!("{copy} · {}", self.catalog.t("Folder.fileTreeTab.copyRelativePath"))),
            (true, format!("{copy} · {}", self.catalog.t("Folder.fileTreeTab.copyAbsolutePath"))),
        ];
        let open_in = |where_: &str| format!("{} · {}", self.catalog.t("Folder.fileTreeTab.openIn"), self.catalog.t(where_));
        let reveal_label = open_in("Folder.fileTreeTab.openInFileManager");
        let open_labels =
            [open_in("Folder.fileTreeTab.openInTerminal"), open_in("Folder.fileTreeTab.openInCode"), open_in("GeneralSettings.terminalSystemDefault")];
        let new = self.catalog.t("Folder.fileTreeTab.new");
        let change_labels = [
            format!("{new} · {}", self.catalog.t("Folder.fileTreeTab.newFile")),
            format!("{new} · {}", self.catalog.t("Folder.fileTreeTab.newDirectory")),
            self.catalog.t("Folder.conversationCard.rename"),
            self.catalog.t("Folder.conversationCard.delete"),
        ];
        let (confirm, cancel) = (self.catalog.t("Folder.fileTreeTab.deleteConfirm.title"), self.catalog.t("Folder.conversationCard.cancel"));
        range
            .filter_map(|index| {
                let row = self.rows.get(index)?;
                let path = row.path.clone();
                let (view, labels, menu_path) = (view.clone(), labels.clone(), row.path.clone());
                let reveal_label = reveal_label.clone();
                let (change_labels, dir) = (change_labels.clone(), row.dir);
                let open_labels = open_labels.clone();
                // Asked whether to delete it: the line says so and waits.
                if self.deleting.as_deref() == Some(row.path.as_str()) {
                    let doomed = row.path.clone();
                    return Some(
                        h_flex()
                            .h(rems(ROW_HEIGHT / 16.))
                            .w_full()
                            .pl(px(8. + 14. * row.depth as f32))
                            .pr_2()
                            .gap_2()
                            .items_center()
                            .text_sm()
                            .bg(theme.accent)
                            .child(div().flex_1().min_w_0().truncate().child(row.name.clone()))
                            .child(
                                div().id("file-delete-confirm").test_support().flex_none().child(
                                    Button::new(("file-delete-confirm-button", index))
                                        .danger()
                                        .xsmall()
                                        .label(confirm.clone())
                                        .on_click(cx.listener(move |this, _, _, cx| this.delete(doomed.clone(), cx))),
                                ),
                            )
                            .child(Button::new(("file-delete-cancel", index)).ghost().xsmall().label(cancel.clone()).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.deleting = None;
                                    cx.notify();
                                },
                            )))
                            .into_any_element(),
                    );
                }
                let mark = match (row.dir, row.opened) {
                    (true, true) => "▾",
                    (true, false) => "▸",
                    (false, _) => "",
                };
                Some(
                    h_flex()
                        .id(SharedString::from(format!("file-{}", row.path)))
                        .test_support()
                        .h(rems(ROW_HEIGHT / 16.))
                        .w_full()
                        .pl(px(8. + 14. * row.depth as f32))
                        .pr_3()
                        .gap_1()
                        .items_center()
                        .text_sm()
                        .cursor_pointer()
                        .when(self.selected.as_deref() == Some(row.path.as_str()), |line| line.bg(theme.accent))
                        .hover(|style| style.bg(theme.accent))
                        .on_click(cx.listener(move |this, _, _, cx| this.pick(&path, cx)))
                        .child(div().flex_none().w_4().text_color(theme.muted_foreground).child(mark))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .when(row.dir, |name| name.font_weight(FontWeight::MEDIUM))
                                .child(row.name.clone()),
                        )
                        .context_menu(move |mut menu, _, _| {
                            for (absolute, label) in labels.clone() {
                                let (view, path) = (view.clone(), menu_path.clone());
                                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |view, cx| view.copy_path(&path, absolute, cx));
                                }));
                            }
                            let (revealed, path) = (view.clone(), menu_path.clone());
                            menu = menu.separator().item(PopupMenuItem::new(reveal_label.clone()).on_click(move |_, _, cx| {
                                let _ = revealed.update(cx, |view, cx| view.reveal(&path, cx));
                            }));
                            // A terminal there, the editor, or what the desktop opens it with.
                            let [in_terminal, in_code, with_default] = open_labels.clone();
                            let (terminal, code, default) = (view.clone(), view.clone(), view.clone());
                            let (for_terminal, for_code, for_default) = (menu_path.clone(), menu_path.clone(), menu_path.clone());
                            menu = menu
                                .item(PopupMenuItem::new(in_terminal).on_click(move |_, _, cx| {
                                    let _ = terminal.update(cx, |view, cx| {
                                        if let Some(place) = view.place(&for_terminal, true) {
                                            cx.emit(FilesEvent::Terminal(place));
                                        }
                                    });
                                }))
                                .item(PopupMenuItem::new(in_code).on_click(move |_, _, cx| {
                                    let _ = code.update(cx, |view, cx| {
                                        if let Some(place) = view.place(&for_code, false) {
                                            cx.emit(FilesEvent::Code(place));
                                        }
                                    });
                                }));
                            if !dir {
                                menu = menu.item(PopupMenuItem::new(with_default).on_click(move |_, _, cx| {
                                    let _ = default.update(cx, |view, cx| view.open_with_default(&for_default, cx));
                                }));
                            }
                            // New things go into a directory; next to a file, into the one it is in.
                            let parent = match dir {
                                true => menu_path.clone(),
                                false => menu_path.rsplit_once('/').map(|(parent, _)| parent.to_string()).unwrap_or_default(),
                            };
                            let [new_file, new_dir, rename, delete] = change_labels.clone();
                            let name = |what: NameFor| {
                                let view = view.clone();
                                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                                    // Once the menu has closed: it takes the focus back as it goes.
                                    let (view, what) = (view.clone(), what.clone());
                                    window.defer(cx, move |window, cx| {
                                        let _ = view.update(cx, |view, cx| view.begin_naming(what, window, cx));
                                    });
                                }
                            };
                            let (asked, doomed) = (view.clone(), menu_path.clone());
                            menu.separator()
                                .item(PopupMenuItem::new(new_file).on_click(name(NameFor::New { parent: parent.clone(), dir: false })))
                                .item(PopupMenuItem::new(new_dir).on_click(name(NameFor::New { parent, dir: true })))
                                .item(PopupMenuItem::new(rename).on_click(name(NameFor::Rename { path: menu_path.clone(), dir })))
                                .separator()
                                .item(PopupMenuItem::new(delete).on_click(move |_, _, cx| {
                                    let _ = asked.update(cx, |view, cx| view.ask_delete(&doomed, cx));
                                }))
                        })
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn render_lines(&mut self, range: std::ops::Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let line_height = crate::fonts::code_line_height(cx);
        let theme = cx.theme();
        let Preview::Plain(lines) = &self.preview else { return Vec::new() };
        // Wide enough for the last line's number.
        let digits = lines.len().to_string().len().max(2) as f32;
        let digit = f32::from(theme.mono_font_size) * 0.62;
        range
            .filter_map(|index| {
                let line = lines.get(index)?;
                Some(
                    h_flex()
                        .h(line_height)
                        .w_full()
                        .gap_3()
                        .px_2()
                        .whitespace_nowrap()
                        .child(
                            h_flex()
                                .flex_none()
                                .w(px(digit * digits))
                                .justify_end()
                                .text_color(theme.muted_foreground)
                                .child((index + 1).to_string()),
                        )
                        .child(div().flex_none().child(line.clone()))
                        .into_any_element(),
                )
            })
            .collect()
    }
}

impl Render for FilesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let header = h_flex()
            .flex_none()
            .h_9()
            .px_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(
                match &self.selected {
                    Some(path) => SharedString::from(path.clone()),
                    None => t("Folder.auxPanel.tabs.files"),
                },
            ))
            // Markdown can be read as what it says.
            .when(matches!(self.preview, Preview::Code("markdown")) && self.editing.is_none(), |header| {
                header.child(
                    div().id("files-render").test_support().flex_none().child(
                        Button::new("files-render-button")
                            .ghost()
                            .xsmall()
                            .selected(self.rendered)
                            .label(t("Folder.fileWorkspace.preview"))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_rendered(cx))),
                    ),
                )
            })
            // A file in the editor can be changed; while it is, the ways
            // to keep the changes and to give them up.
            .when(matches!(self.preview, Preview::Code(_)) && self.editing.is_none(), |header| {
                header.child(
                    div().id("files-edit").test_support().flex_none().child(
                        Button::new("files-edit-button")
                            .ghost()
                            .xsmall()
                            .label(t("Folder.fileWorkspace.editSource"))
                            .on_click(cx.listener(|this, _, _, cx| this.begin_edit(cx))),
                    ),
                )
            })
            .when_some(self.editing.as_ref(), |header, editing| {
                let dirty = self.is_dirty(cx);
                header
                    .when(dirty, |header| {
                        header.child(div().flex_none().text_xs().text_color(cx.theme().warning).child(t("Folder.fileWorkspacePanel.unsaved")))
                    })
                    .child(
                        div().id("files-save").test_support().flex_none().child(
                            Button::new("files-save-button")
                                .xsmall()
                                .when(dirty, |button| button.primary())
                                .when(!dirty, |button| button.ghost())
                                .label(t("Folder.conversationCard.save"))
                                .loading(editing.saving)
                                .on_click(cx.listener(|this, _, _, cx| this.save(false, cx))),
                        ),
                    )
                    .child(
                        div().id("files-discard").test_support().flex_none().child(
                            Button::new("files-discard-button")
                                .ghost()
                                .xsmall()
                                .label(t(if dirty { "Folder.workspaceDialog.discardPending" } else { "Folder.fileWorkspace.close" }))
                                .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
                        ),
                    )
            })
            .when(self.root.is_some(), |header| {
                // Something new at the top of the folder; in a directory, from its line's menu.
                let view = cx.entity().downgrade();
                let (file, directory) = (t("Folder.fileTreeTab.newFile"), t("Folder.fileTreeTab.newDirectory"));
                header.child(div().id("files-new").test_support().flex_none().child(
                    Button::new("files-new-button").ghost().xsmall().label(t("Folder.fileTreeTab.new")).dropdown_menu(move |menu, _, _| {
                        let name = |dir: bool| {
                            let view = view.clone();
                            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                                let view = view.clone();
                                window.defer(cx, move |window, cx| {
                                    let _ = view.update(cx, |view, cx| view.begin_naming(NameFor::New { parent: String::new(), dir }, window, cx));
                                });
                            }
                        };
                        menu.item(PopupMenuItem::new(file.clone()).on_click(name(false))).item(PopupMenuItem::new(directory.clone()).on_click(name(true)))
                    }),
                ))
            })
            .child(
                div().id("files-refresh").test_support().child(
                    Button::new("files-refresh-button")
                        .ghost()
                        .xsmall()
                        .label(t("Folder.gitChangesTab.actions.refresh"))
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                ),
            );
        // A name being typed: what it is for, and the box.
        let naming = self.naming.as_ref().map(|naming| {
            let (title, place) = match &naming.what {
                NameFor::New { parent, dir: false } => ("Folder.fileTreeTab.createDialog.newFile", parent.clone()),
                NameFor::New { parent, dir: true } => ("Folder.fileTreeTab.createDialog.newDirectory", parent.clone()),
                NameFor::Rename { path, dir: false } => ("Folder.fileTreeTab.renameDialog.renameFile", path.clone()),
                NameFor::Rename { path, dir: true } => ("Folder.fileTreeTab.renameDialog.renameDirectory", path.clone()),
            };
            h_flex()
                .flex_none()
                .px_3()
                .py_1()
                .gap_2()
                .items_center()
                .text_xs()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(div().flex_none().max_w_1_2().truncate().text_color(cx.theme().muted_foreground).child(match place.is_empty() {
                    true => t(title),
                    false => format!("{} · {place}", t(title)).into(),
                }))
                .child(div().id("files-name").test_support().flex_1().min_w_0().child(Input::new(&naming.input).small()))
        });
        // Under the header: what was said about the file, or, when it was
        // found changed on disk, the question of what to do about it.
        let word = if self.is_in_conflict() {
            let path = self.selected.clone().unwrap_or_default();
            let changed = self.catalog.tf("Folder.fileTreeTab.externalConflictDialog.descriptionWithPath", &[("path", path.as_str().into())]);
            Some(
                h_flex()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().flex_1().min_w_0().text_color(cx.theme().warning).child(changed))
                    .child(
                        div().id("files-reload").test_support().flex_none().child(
                            Button::new("files-reload-button")
                                .outline()
                                .xsmall()
                                .label(t("Folder.fileTreeTab.reloadFromDisk"))
                                .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
                        ),
                    )
                    .child(
                        div().id("files-overwrite").test_support().flex_none().child(
                            Button::new("files-overwrite-button")
                                .danger()
                                .xsmall()
                                .label(t("BackupSettings.restore.external.forceOverwrite"))
                                .on_click(cx.listener(|this, _, _, cx| this.save(true, cx))),
                        ),
                    )
                    .into_any_element(),
            )
        } else {
            self.said.clone().map(|(said, grave)| {
                let colour = if grave { cx.theme().danger } else { cx.theme().muted_foreground };
                div().flex_none().px_3().py_1().text_xs().text_color(colour).child(said).into_any_element()
            })
        };
        let note = |text: SharedString, cx: &mut Context<Self>| {
            div().flex_1().p_4().text_sm().text_color(cx.theme().muted_foreground).child(text).into_any_element()
        };
        if self.root.is_none() {
            let nothing = note(t("Folder.terminal.openFolderFirst"), cx);
            return v_flex().size_full().border_l_1().border_color(cx.theme().border).child(header).child(nothing);
        }
        let tree = uniform_list("file-tree", self.rows.len(), cx.processor(Self::render_rows))
            .track_scroll(&self.tree_scroll)
            .size_full();
        let preview = match &self.preview {
            Preview::Nothing => None,
            Preview::Loading => Some(note(t("SystemSettings.loading"), cx)),
            Preview::Binary => Some(note(t("Folder.diffPreview.binaryFile"), cx)),
            Preview::Unavailable(why) => Some(note(why.clone(), cx)),
            Preview::Image(image) => Some(
                div()
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .overflow_hidden()
                    .child(img(image.clone()).max_w_full().max_h_full())
                    .into_any_element(),
            ),
            Preview::Code(_) if self.is_rendered() => Some(
                div()
                    .id("file-rendered")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .child(TextView::markdown("file-markdown", self.editor.read(cx).value()).selectable(true))
                    .into_any_element(),
            ),
            Preview::Code(_) => Some(
                div()
                    .id("file-editor")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    // Ctrl+S with the keyboard in the editor saves.
                    .key_context(crate::keys::FILE_EDITOR)
                    .on_action(cx.listener(|this, _: &crate::keys::SaveFile, _, cx| this.save(false, cx)))
                    .child(Editor::new(&self.editor).readonly(self.editing.is_none()).appearance(false).bordered(false).h_full())
                    .into_any_element(),
            ),
            Preview::Plain(lines) => Some(
                uniform_list("file-lines", lines.len(), cx.processor(Self::render_lines))
                    .track_scroll(&self.preview_scroll)
                    .flex_1()
                    .min_h_0()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(cx.theme().mono_font_size)
                    .into_any_element(),
            ),
        };
        // With a file picked the tree is above it, the line between them
        // movable; without one the tree has the panel.
        let body = match preview {
            Some(preview) => v_resizable("files-split")
                .child(resizable_panel().size(px(220.)).size_range(px(ROW_HEIGHT * 3.)..px(4000.)).child(tree))
                .child(resizable_panel().child(v_flex().size_full().overflow_hidden().child(preview)))
                .into_any_element(),
            None => tree.into_any_element(),
        };
        v_flex()
            .size_full()
            .border_l_1()
            .border_color(cx.theme().border)
            .child(header)
            .children(naming)
            .children(word)
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::{fits_editor, language_of, lines_of, Entry, Tree, EDITOR_BYTES, EDITOR_LINES, LINE_CHARS};

    fn entry(name: &str, dir: bool) -> Entry {
        Entry { name: name.into(), dir }
    }

    fn shown(tree: &Tree) -> Vec<String> {
        tree.rows().iter().map(|row| format!("{}{}{}", "  ".repeat(row.depth), row.name, if row.dir { "/" } else { "" })).collect()
    }

    #[test]
    fn directories_come_first_and_open_one_at_a_time() {
        let mut tree = Tree::default();
        tree.set_children("", vec![entry("b.rs", false), entry("src", true), entry("A.md", false), entry("docs", true)]);
        assert_eq!(shown(&tree), ["docs/", "src/", "A.md", "b.rs"]);

        // Opened before its content is known: nothing under it yet.
        assert!(tree.toggle("src"));
        assert!(!tree.is_loaded("src"));
        assert_eq!(shown(&tree), ["docs/", "src/", "A.md", "b.rs"]);
        tree.set_children("src", vec![entry("main.rs", false), entry("内部", true)]);
        tree.toggle("src/内部");
        tree.set_children("src/内部", vec![entry("笔记.txt", false)]);
        assert_eq!(shown(&tree), ["docs/", "src/", "  内部/", "    笔记.txt", "  main.rs", "A.md", "b.rs"]);
        assert_eq!(tree.rows()[3].path, "src/内部/笔记.txt");
        // What a refresh reads again: the root and what is open under it.
        assert_eq!(tree.shown_dirs(), ["", "src", "src/内部"]);

        // Closing hides what is under it, and keeps it for next time.
        assert!(!tree.toggle("src"));
        assert_eq!(shown(&tree), ["docs/", "src/", "A.md", "b.rs"]);
        assert_eq!(tree.shown_dirs(), [""]);
        assert!(tree.toggle("src"));
        assert_eq!(shown(&tree).len(), 7);
    }

    #[test]
    fn a_line_too_long_to_lay_out_is_cut() {
        let long = "汉".repeat(LINE_CHARS + 5);
        let lines = lines_of(&format!("short\n\n{long}\nlast"));
        assert_eq!(lines.len(), 4);
        assert_eq!((lines[0].as_ref(), lines[1].as_ref(), lines[3].as_ref()), ("short", "", "last"));
        assert_eq!(lines[2].chars().count(), LINE_CHARS + 1);
        assert!(lines[2].ends_with('…'));
        // Exactly at the limit: whole.
        assert_eq!(lines_of(&"a".repeat(LINE_CHARS))[0].len(), LINE_CHARS);
    }

    #[test]
    fn a_file_is_coloured_by_the_end_of_its_name() {
        assert_eq!(language_of("src/main.rs"), "rust");
        assert_eq!(language_of("docs/说明.MD"), "markdown");
        assert_eq!(language_of("a.b/c.test.tsx"), "tsx");
        assert_eq!(language_of("pnpm-lock.yaml"), "yaml");
        // No ending, an ending not known, and a directory with a dot in it.
        assert_eq!(language_of("Makefile"), "text");
        assert_eq!(language_of("photo.xcf"), "text");
        assert_eq!(language_of("v1.rs/notes"), "text");
    }

    #[test]
    fn the_editor_is_not_given_what_is_too_much_for_it() {
        assert!(fits_editor(""));
        assert!(fits_editor("fn main() {}\n"));
        assert!(fits_editor(&"汉".repeat(LINE_CHARS)));
        assert!(!fits_editor(&"汉".repeat(LINE_CHARS + 1)), "a line too long");
        assert!(fits_editor(&"x\n".repeat(EDITOR_LINES)));
        assert!(!fits_editor(&"x\n".repeat(EDITOR_LINES + 1)), "too many lines");
        let line = format!("{}\n", "a".repeat(999));
        assert!(!fits_editor(&line.repeat(EDITOR_BYTES / 1000 + 1)), "too many bytes");
    }

    #[test]
    fn a_directory_that_is_gone_takes_what_was_under_it() {
        let mut tree = Tree::default();
        tree.set_children("", vec![entry("src", true)]);
        tree.toggle("src");
        tree.set_children("src", vec![entry("old", true)]);
        tree.toggle("src/old");
        tree.set_children("src/old", vec![entry("a.txt", false)]);
        assert_eq!(shown(&tree).len(), 3);

        // Read again: `old` was deleted, `new` appeared.
        tree.set_children("src", vec![entry("new", true)]);
        tree.prune();
        assert_eq!(shown(&tree), ["src/", "  new/"]);
        assert!(!tree.is_loaded("src/old"));
        assert_eq!(tree.shown_dirs(), ["", "src"]);
    }
}
