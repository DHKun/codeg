//! The command line every prototype accepts.
//!
//! ```text
//! spike-<toolkit> [--screen chat|markdown|term|code|canvas|overlay]
//!                 [--bench startup|idle|scroll|stream|scrollstream|canvas|frames]
//!                 [--report FILE] [--exit-after SECONDS] [--messages N]
//!                 [--settle SECONDS]
//!                 [--term-cmd "COMMAND"] [--term-keys "KEYS"]
//!                 [--overlay through|solid] [--paste] [--no-focus]
//! ```

use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Chat,
    Markdown,
    Term,
    Code,
    Canvas,
    Overlay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bench {
    /// Time to the first frame and to content, then exit.
    Startup,
    /// Sit still for a minute; count frames presented and CPU used.
    Idle,
    /// Scripted scrolling through the long conversation.
    Scroll,
    /// Stream into the last message while following the bottom.
    Stream,
    /// Scripted scrolling while a stream is appending.
    ScrollStream,
    /// Scripted pan and zoom over the node canvas.
    Canvas,
    /// Only record frames; something outside (a resize script) drives.
    Frames,
}

impl Bench {
    pub fn name(self) -> &'static str {
        match self {
            Bench::Startup => "startup",
            Bench::Idle => "idle",
            Bench::Scroll => "scroll",
            Bench::Stream => "stream",
            Bench::ScrollStream => "scrollstream",
            Bench::Canvas => "canvas",
            Bench::Frames => "frames",
        }
    }

    /// The screen the benchmark runs on.
    pub fn screen(self) -> Screen {
        match self {
            Bench::Canvas => Screen::Canvas,
            _ => Screen::Chat,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Args {
    pub screen: Screen,
    pub bench: Option<Bench>,
    pub report: Option<PathBuf>,
    pub exit_after: Option<f32>,
    pub messages: usize,
    /// Seconds to wait after the first frame before a benchmark measures.
    pub settle: f32,
    /// Program to run in the terminal screen instead of `$SHELL`.
    pub term_cmd: Option<String>,
    /// Bytes to type into the terminal one second after it starts. `\r`,
    /// `\e` and `\t` escapes are understood.
    pub term_keys: Option<String>,
    /// Open the overlay window at startup; `Some(true)` is click-through.
    pub overlay: Option<bool>,
    /// Read the clipboard shortly after startup and log what images it
    /// holds, as a paste into the composer would.
    pub paste: bool,
    /// Leave the composer unfocused, so no caret blinks: the idle benchmark
    /// then measures a window with nothing at all going on.
    pub no_focus: bool,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            screen: Screen::Chat,
            bench: None,
            report: None,
            exit_after: None,
            messages: 5000,
            settle: crate::script::SETTLE_SECONDS,
            term_cmd: None,
            term_keys: None,
            overlay: None,
            paste: false,
            no_focus: false,
        }
    }
}

pub fn parse() -> Args {
    parse_from(std::env::args().skip(1))
}

pub fn parse_from(args: impl IntoIterator<Item = String>) -> Args {
    let mut out = Args::default();
    let mut screen_given = false;
    let mut iter = args.into_iter();
    while let Some(flag) = iter.next() {
        let mut value = || iter.next().unwrap_or_default();
        match flag.as_str() {
            "--screen" => {
                screen_given = true;
                out.screen = match value().as_str() {
                    "markdown" | "md" => Screen::Markdown,
                    "term" | "terminal" => Screen::Term,
                    "code" | "diff" => Screen::Code,
                    "canvas" => Screen::Canvas,
                    "overlay" => Screen::Overlay,
                    _ => Screen::Chat,
                };
            }
            "--bench" => {
                out.bench = match value().as_str() {
                    "startup" => Some(Bench::Startup),
                    "idle" => Some(Bench::Idle),
                    "scroll" => Some(Bench::Scroll),
                    "stream" => Some(Bench::Stream),
                    "scrollstream" => Some(Bench::ScrollStream),
                    "canvas" => Some(Bench::Canvas),
                    "frames" => Some(Bench::Frames),
                    other => {
                        eprintln!("unknown benchmark {other:?}");
                        std::process::exit(2);
                    }
                };
            }
            "--report" => out.report = Some(PathBuf::from(value())),
            "--exit-after" => out.exit_after = value().parse().ok(),
            "--messages" => out.messages = value().parse().unwrap_or(out.messages),
            "--settle" => out.settle = value().parse().unwrap_or(out.settle),
            "--term-cmd" => out.term_cmd = Some(value()),
            "--term-keys" => out.term_keys = Some(unescape(&value())),
            "--overlay" => out.overlay = Some(value() != "solid"),
            "--paste" => out.paste = true,
            "--no-focus" => out.no_focus = true,
            "-h" | "--help" => {
                println!(
                    "usage: [--screen chat|markdown|term|code|canvas|overlay] \
                     [--bench startup|idle|scroll|stream|scrollstream|canvas|frames] \
                     [--report FILE] [--exit-after SECONDS] [--messages N] [--settle SECONDS] \
                     [--term-cmd COMMAND] [--term-keys KEYS] [--overlay through|solid] [--paste] [--no-focus]"
                );
                std::process::exit(0);
            }
            other => eprintln!("ignoring unknown argument {other:?}"),
        }
    }
    if let (Some(bench), false) = (out.bench, screen_given) {
        out.screen = bench.screen();
    }
    out
}

fn unescape(text: &str) -> String {
    text.replace("\\r", "\r")
        .replace("\\n", "\n")
        .replace("\\t", "\t")
        .replace("\\e", "\u{1b}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Args {
        parse_from(list.iter().map(|s| s.to_string()))
    }

    #[test]
    fn a_benchmark_picks_its_own_screen_unless_told_otherwise() {
        assert_eq!(args(&["--bench", "canvas"]).screen, Screen::Canvas);
        assert_eq!(args(&["--bench", "scroll"]).screen, Screen::Chat);
        assert_eq!(
            args(&["--bench", "frames", "--screen", "term"]).screen,
            Screen::Term
        );
    }

    #[test]
    fn terminal_keys_understand_escapes() {
        let parsed = args(&["--term-keys", "ihello\\e:q!\\r"]);
        assert_eq!(parsed.term_keys.as_deref(), Some("ihello\u{1b}:q!\r"));
        assert_eq!(parsed.messages, 5000);
    }
}
