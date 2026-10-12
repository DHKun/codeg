//! A change shown side by side: what was there on the left, what is there
//! now on the right, the lines that stand for each other on one row.
//!
//! It is laid out from the same lines the unified view shows (`git diff`'s
//! own, read by `changes::parse_diff`). Within a hunk, lines that were
//! taken out and the lines put in directly after them are set against each
//! other in order; whichever side has more goes on alone. Lines that did
//! not change are on both sides. Every line carries its number in its own
//! file, counted on from the hunk's header.
//!
//! Which of the two views is shown is one choice for the whole
//! application, kept in a global here and stored by the core.

use gpui_kit::component::{h_flex, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::changes::{DiffRow, LineKind};

/// Whether changes are shown side by side (else as one column).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SideBySide(pub bool);

impl Global for SideBySide {}

impl SideBySide {
    /// The choice in force. One column until something says otherwise.
    pub fn get(cx: &App) -> bool {
        cx.try_global::<SideBySide>().is_some_and(|chosen| chosen.0)
    }

    pub fn set(side_by_side: bool, cx: &mut App) {
        cx.set_global(SideBySide(side_by_side));
    }
}

/// One side of a row: the line's number in its file, and its text without
/// the mark `git diff` puts before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Side {
    pub number: u32,
    pub text: SharedString,
}

/// One row of the side-by-side view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Paired {
    /// A line about the change and not of it (which file, where in it):
    /// across both sides.
    Across { kind: LineKind, text: SharedString },
    /// A line that did not change.
    Same { left: Side, right: Side },
    /// What was taken out, against what was put in its place. One of them
    /// may be missing: a line only taken out, or only put in.
    Changed { left: Option<Side>, right: Option<Side> },
}

/// Where a hunk starts in the old file and the new one, from its header
/// (`@@ -12,7 +12,9 @@ fn main()`).
pub fn hunk_start(header: &str) -> Option<(u32, u32)> {
    let mut parts = header.strip_prefix("@@ ")?.split_whitespace();
    let start = |part: &str, mark: char| part.strip_prefix(mark)?.split(',').next()?.parse::<u32>().ok();
    Some((start(parts.next()?, '-')?, start(parts.next()?, '+')?))
}

/// The lines of a unified diff, set side by side.
pub fn side_by_side(rows: &[DiffRow]) -> Vec<Paired> {
    let unmarked = |row: &DiffRow| -> SharedString { row.text.get(1..).unwrap_or_default().to_string().into() };
    let mut out = Vec::with_capacity(rows.len());
    let (mut old, mut new) = (1u32, 1u32);
    let mut at = 0;
    while at < rows.len() {
        let row = &rows[at];
        match row.kind {
            LineKind::Meta | LineKind::Hunk => {
                if let Some((from, to)) = hunk_start(&row.text).filter(|_| row.kind == LineKind::Hunk) {
                    (old, new) = (from, to);
                }
                out.push(Paired::Across { kind: row.kind, text: row.text.clone() });
                at += 1;
            }
            LineKind::Context => {
                out.push(Paired::Same { left: Side { number: old, text: unmarked(row) }, right: Side { number: new, text: unmarked(row) } });
                (old, new) = (old + 1, new + 1);
                at += 1;
            }
            LineKind::Removed | LineKind::Added => {
                // What was taken out here, then what was put in after it.
                let removed = rows[at..].iter().take_while(|row| row.kind == LineKind::Removed).count();
                let added = rows[at + removed..].iter().take_while(|row| row.kind == LineKind::Added).count();
                for line in 0..removed.max(added) {
                    let left = (line < removed).then(|| Side { number: old + line as u32, text: unmarked(&rows[at + line]) });
                    let right = (line < added).then(|| Side { number: new + line as u32, text: unmarked(&rows[at + removed + line]) });
                    out.push(Paired::Changed { left, right });
                }
                (old, new) = (old + removed as u32, new + added as u32);
                at += removed + added;
            }
        }
    }
    out
}

/// One row of the side-by-side view as drawn: two halves, each with its
/// line's number in a gutter. Never wrapped; what does not fit is cut.
pub fn paired_row(row: &Paired, line_height: Pixels, theme: &Theme) -> AnyElement {
    let half = |side: Option<&Side>, colour: Hsla, tint: Option<Hsla>| {
        h_flex()
            .h(line_height)
            .w_1_2()
            .min_w_0()
            .overflow_hidden()
            .when_some(tint, |half, tint| half.bg(tint))
            // Nothing on this side: the ground shows that the other side stands alone.
            .when(side.is_none(), |half| half.bg(theme.muted.opacity(0.5)))
            .child(div().flex_none().w_10().pr_2().text_right().text_color(theme.muted_foreground).children(side.map(|side| side.number.to_string())))
            .child(div().flex_1().min_w_0().whitespace_nowrap().text_color(colour).children(side.map(|side| side.text.clone())))
    };
    match row {
        Paired::Across { kind, text } => {
            let colour = if *kind == LineKind::Hunk { theme.primary } else { theme.muted_foreground };
            div().h(line_height).w_full().px_3().whitespace_nowrap().overflow_hidden().text_color(colour).child(text.clone()).into_any_element()
        }
        Paired::Same { left, right } => h_flex().w_full().child(half(Some(left), theme.foreground, None)).child(half(Some(right), theme.foreground, None)).into_any_element(),
        Paired::Changed { left, right } => h_flex()
            .w_full()
            .child(half(left.as_ref(), theme.danger, left.as_ref().map(|_| theme.danger.opacity(0.12))))
            .child(half(right.as_ref(), theme.success, right.as_ref().map(|_| theme.success.opacity(0.12))))
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::{hunk_start, side_by_side, Paired, Side};
    use crate::changes::{parse_diff, LineKind};

    fn side(number: u32, text: &str) -> Side {
        Side { number, text: text.to_string().into() }
    }

    #[test]
    fn a_hunk_says_where_it_starts_in_each_file() {
        assert_eq!(hunk_start("@@ -12,7 +14,9 @@ fn main() {"), Some((12, 14)));
        assert_eq!(hunk_start("@@ -1 +1 @@"), Some((1, 1)));
        assert_eq!(hunk_start("@@ -0,0 +1,3 @@"), Some((0, 1)));
        for other in ["", "@@", "@@ x y @@", "diff --git a/x b/x", "+@@ -1 +1 @@"] {
            assert_eq!(hunk_start(other), None, "{other}");
        }
    }

    #[test]
    fn what_was_taken_out_stands_against_what_was_put_in() {
        let diff = "diff --git a/main.rs b/main.rs\nindex 1..2 100644\n--- a/main.rs\n+++ b/main.rs\n@@ -3,6 +3,7 @@ fn main() {\n     let a = 1;\n-    let name = \"world\";\n-    println!(\"hello\");\n+    let name = \"世界\";\n+    println!(\"你好\");\n+    done();\n     let b = 2;\n-    gone();\n     let c = 3;\n+    added();\n";
        let rows = side_by_side(&parse_diff(diff));
        let across: Vec<_> = rows.iter().filter_map(|row| match row { Paired::Across { kind, .. } => Some(*kind), _ => None }).collect();
        assert_eq!(across, [LineKind::Meta, LineKind::Meta, LineKind::Meta, LineKind::Meta, LineKind::Hunk]);
        assert_eq!(
            rows[5..],
            [
                Paired::Same { left: side(3, "    let a = 1;"), right: side(3, "    let a = 1;") },
                // Two out, three in: set against each other in order, the third in stands alone.
                Paired::Changed { left: Some(side(4, "    let name = \"world\";")), right: Some(side(4, "    let name = \"世界\";")) },
                Paired::Changed { left: Some(side(5, "    println!(\"hello\");")), right: Some(side(5, "    println!(\"你好\");")) },
                Paired::Changed { left: None, right: Some(side(6, "    done();")) },
                Paired::Same { left: side(6, "    let b = 2;"), right: side(7, "    let b = 2;") },
                // Only taken out; then, after a line that stayed, only put in.
                Paired::Changed { left: Some(side(7, "    gone();")), right: None },
                Paired::Same { left: side(8, "    let c = 3;"), right: side(8, "    let c = 3;") },
                Paired::Changed { left: None, right: Some(side(9, "    added();")) },
            ]
        );
    }

    #[test]
    fn each_hunk_counts_on_from_its_own_header_and_a_new_file_is_all_on_the_right() {
        let diff = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,2 @@\n-one\n+uno\n two\n@@ -40,2 +40,3 @@\n forty\n+more\n forty-one\n";
        let rows = side_by_side(&parse_diff(diff));
        assert_eq!(rows[4], Paired::Changed { left: Some(side(1, "one")), right: Some(side(1, "uno")) });
        assert_eq!(rows[7], Paired::Same { left: side(40, "forty"), right: side(40, "forty") });
        assert_eq!(rows[8], Paired::Changed { left: None, right: Some(side(41, "more")) });
        assert_eq!(rows[9], Paired::Same { left: side(41, "forty-one"), right: side(42, "forty-one") });

        // A file git does not know yet: its content as lines that are all new, numbered from one.
        let rows = side_by_side(&crate::changes::new_file_rows("first\n\nthird\n"));
        assert_eq!(
            rows,
            [
                Paired::Changed { left: None, right: Some(side(1, "first")) },
                Paired::Changed { left: None, right: Some(side(2, "")) },
                Paired::Changed { left: None, right: Some(side(3, "third")) },
            ]
        );
        assert!(side_by_side(&[]).is_empty());
    }
}
