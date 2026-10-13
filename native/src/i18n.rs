//! The web UI's translations, used as they are.
//!
//! `src/i18n/messages/*.json` stays the source of every string the web UI
//! has: the files are compiled in, looked up by the same dotted keys the
//! web code uses, and formatted with the part of ICU MessageFormat they
//! actually contain (placeholders and plurals). Ten languages and whatever
//! upstream adds later come along for free.
//!
//! What this shell says that the web UI has no words for is in
//! `native/assets/messages/`, under `Native.*`, in English and Chinese;
//! the other languages read the English.

use std::collections::HashMap;

/// The languages the core knows (`codeg_lib::models::system::AppLocale`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Locale {
    En,
    ZhCn,
    ZhTw,
    Ja,
    Ko,
    Es,
    De,
    Fr,
    Pt,
    Ar,
}

impl Locale {
    pub const ALL: [Locale; 10] = [
        Locale::En,
        Locale::ZhCn,
        Locale::ZhTw,
        Locale::Ja,
        Locale::Ko,
        Locale::Es,
        Locale::De,
        Locale::Fr,
        Locale::Pt,
        Locale::Ar,
    ];

    /// The key under `Language.*` that names this language.
    pub fn name_key(self) -> &'static str {
        match self {
            Locale::En => "Language.english",
            Locale::ZhCn => "Language.simplifiedChinese",
            Locale::ZhTw => "Language.traditionalChinese",
            Locale::Ja => "Language.japanese",
            Locale::Ko => "Language.korean",
            Locale::Es => "Language.spanish",
            Locale::De => "Language.german",
            Locale::Fr => "Language.french",
            Locale::Pt => "Language.portuguese",
            Locale::Ar => "Language.arabic",
        }
    }

    /// The language's tag, as the web UI's files and the core's data name
    /// it: `en`, `zh-CN`.
    pub fn code(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::ZhCn => "zh-CN",
            Locale::ZhTw => "zh-TW",
            Locale::Ja => "ja",
            Locale::Ko => "ko",
            Locale::Es => "es",
            Locale::De => "de",
            Locale::Fr => "fr",
            Locale::Pt => "pt",
            Locale::Ar => "ar",
        }
    }

    /// This shell's own messages for the language: Chinese for the two
    /// Chinese ones, English for the rest.
    fn own_source(self) -> &'static str {
        match self {
            Locale::ZhCn | Locale::ZhTw => include_str!("../assets/messages/zh-CN.json"),
            _ => include_str!("../assets/messages/en.json"),
        }
    }

    fn source(self) -> &'static str {
        macro_rules! messages {
            ($file:literal) => {
                include_str!(concat!("../../src/i18n/messages/", $file, ".json"))
            };
        }
        match self {
            Locale::En => messages!("en"),
            Locale::ZhCn => messages!("zh-CN"),
            Locale::ZhTw => messages!("zh-TW"),
            Locale::Ja => messages!("ja"),
            Locale::Ko => messages!("ko"),
            Locale::Es => messages!("es"),
            Locale::De => messages!("de"),
            Locale::Fr => messages!("fr"),
            Locale::Pt => messages!("pt"),
            Locale::Ar => messages!("ar"),
        }
    }

    /// From a POSIX locale name such as `zh_CN.UTF-8`, as found in `LANG`.
    pub fn from_posix(name: &str) -> Option<Locale> {
        let name = name.split(['.', '@']).next()?.to_ascii_lowercase().replace('-', "_");
        let (language, region) = name.split_once('_').unwrap_or((&name, ""));
        Some(match (language, region) {
            ("zh", "tw" | "hk" | "mo") => Locale::ZhTw,
            ("zh", _) => Locale::ZhCn,
            ("en", _) => Locale::En,
            ("ja", _) => Locale::Ja,
            ("ko", _) => Locale::Ko,
            ("es", _) => Locale::Es,
            ("de", _) => Locale::De,
            ("fr", _) => Locale::Fr,
            ("pt", _) => Locale::Pt,
            ("ar", _) => Locale::Ar,
            _ => return None,
        })
    }

    /// What the session's environment asks for, English if it asks for
    /// something we do not have.
    pub fn from_environment() -> Locale {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|key| std::env::var(key).ok())
            .find(|value| !value.is_empty())
            .and_then(|value| Locale::from_posix(&value))
            .unwrap_or(Locale::En)
    }

    /// CLDR plural category of `n` for the cardinal forms the messages use.
    fn plural(self, n: f64) -> &'static str {
        let whole = n.fract() == 0.0;
        match self {
            Locale::ZhCn | Locale::ZhTw | Locale::Ja | Locale::Ko => "other",
            Locale::Fr | Locale::Pt if (0.0..2.0).contains(&n) => "one",
            Locale::En | Locale::De | Locale::Es if n == 1.0 => "one",
            Locale::Ar if whole => match (n as i64, (n as i64) % 100) {
                (0, _) => "zero",
                (1, _) => "one",
                (2, _) => "two",
                (_, 3..=10) => "few",
                (_, 11..=99) => "many",
                _ => "other",
            },
            _ => "other",
        }
    }
}

/// A value for a `{placeholder}`.
#[derive(Clone, Debug)]
pub enum Arg {
    Text(String),
    Number(f64),
}

impl From<&str> for Arg {
    fn from(value: &str) -> Self {
        Arg::Text(value.to_string())
    }
}
impl From<String> for Arg {
    fn from(value: String) -> Self {
        Arg::Text(value)
    }
}
impl From<usize> for Arg {
    fn from(value: usize) -> Self {
        Arg::Number(value as f64)
    }
}
impl From<u32> for Arg {
    fn from(value: u32) -> Self {
        Arg::Number(value as f64)
    }
}

impl Arg {
    fn text(&self) -> String {
        match self {
            Arg::Text(text) => text.clone(),
            Arg::Number(n) if n.fract() == 0.0 => format!("{}", *n as i64),
            Arg::Number(n) => n.to_string(),
        }
    }
}

/// One language's messages, with English behind it for anything missing.
pub struct Catalog {
    locale: Locale,
    messages: HashMap<String, String>,
    english: HashMap<String, String>,
}

impl Catalog {
    pub fn load(locale: Locale) -> Self {
        let read = |locale: Locale| {
            let mut messages = flatten(locale.source());
            messages.extend(flatten(locale.own_source()));
            messages
        };
        Self { locale, messages: read(locale), english: if locale == Locale::En { HashMap::new() } else { read(Locale::En) } }
    }

    pub fn locale(&self) -> Locale {
        self.locale
    }

    fn pattern(&self, key: &str) -> Option<&str> {
        self.messages.get(key).or_else(|| self.english.get(key)).map(String::as_str)
    }

    /// Whether there is a message for `key` at all.
    pub fn has(&self, key: &str) -> bool {
        self.pattern(key).is_some()
    }

    /// The message for `key`. A key nobody translated shows as the key
    /// itself, which is ugly on purpose: it gets noticed.
    pub fn t(&self, key: &str) -> String {
        self.tf(key, &[])
    }

    /// The message for `key` with its placeholders filled in.
    pub fn tf(&self, key: &str, args: &[(&str, Arg)]) -> String {
        match self.pattern(key) {
            Some(pattern) => format(pattern, args, self.locale),
            None => key.to_string(),
        }
    }
}

fn flatten(source: &str) -> HashMap<String, String> {
    fn walk(value: &serde_json::Value, prefix: &str, out: &mut HashMap<String, String>) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, child) in map {
                    let path = if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") };
                    walk(child, &path, out);
                }
            }
            serde_json::Value::String(text) => {
                out.insert(prefix.to_string(), text.clone());
            }
            _ => {}
        }
    }
    let mut out = HashMap::new();
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(source) {
        walk(&value, "", &mut out);
    }
    out
}

/// Format an ICU MessageFormat `pattern`: `{name}`, and
/// `{name, plural, =0 {…} one {…} other {…}}` with `#` for the number.
/// Markup tags such as `<code>` are dropped, keeping their text.
pub fn format(pattern: &str, args: &[(&str, Arg)], locale: Locale) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    render(&chars, &mut 0, args, locale, None, &mut out);
    strip_tags(&out)
}

/// Render until the end of input or the `}` closing the current block.
fn render(chars: &[char], at: &mut usize, args: &[(&str, Arg)], locale: Locale, number: Option<&str>, out: &mut String) {
    while *at < chars.len() {
        let c = chars[*at];
        match c {
            '}' => return,
            '\'' => {
                let next = chars.get(*at + 1).copied();
                if next == Some('\'') {
                    out.push('\'');
                    *at += 2;
                } else if matches!(next, Some('{' | '}' | '#')) {
                    // A quoted stretch: literal text up to the closing quote.
                    *at += 1;
                    while *at < chars.len() && chars[*at] != '\'' {
                        out.push(chars[*at]);
                        *at += 1;
                    }
                    *at += 1;
                } else {
                    out.push('\'');
                    *at += 1;
                }
            }
            '#' if number.is_some() => {
                out.push_str(number.unwrap_or_default());
                *at += 1;
            }
            '{' => {
                *at += 1;
                argument(chars, at, args, locale, out);
            }
            _ => {
                out.push(c);
                *at += 1;
            }
        }
    }
}

/// Just past a `{`: a plain placeholder or a plural block.
fn argument(chars: &[char], at: &mut usize, args: &[(&str, Arg)], locale: Locale, out: &mut String) {
    let name = take_while(chars, at, |c| c != ',' && c != '}');
    let name = name.trim();
    let value = args.iter().find(|(key, _)| *key == name).map(|(_, value)| value);
    if chars.get(*at) == Some(&'}') {
        *at += 1;
        match value {
            Some(value) => out.push_str(&value.text()),
            // Left visible, like a missing key.
            None => out.push_str(&format!("{{{name}}}")),
        }
        return;
    }
    *at += 1; // the comma
    let kind = take_while(chars, at, |c| c != ',' && c != '}');
    if chars.get(*at) == Some(&',') {
        *at += 1;
    }
    let n = match value {
        Some(Arg::Number(n)) => *n,
        Some(Arg::Text(text)) => text.parse().unwrap_or(0.0),
        None => 0.0,
    };
    let shown = value.map(Arg::text).unwrap_or_default();
    let exact = format!("={shown}");
    let category = if kind.trim() == "plural" { locale.plural(n) } else { shown.as_str() };

    // Read every `selector {message}` option, keeping the best match: an
    // exact `=N`, else the plural category (or select key), else `other`.
    let mut best: Option<(u8, String)> = None;
    loop {
        let selector = take_while(chars, at, |c| c != '{' && c != '}');
        let selector = selector.trim().to_string();
        if chars.get(*at) != Some(&'{') {
            break;
        }
        *at += 1;
        let mut text = String::new();
        render(chars, at, args, locale, Some(&shown), &mut text);
        *at += 1; // the option's closing brace
        let rank = match selector.as_str() {
            s if s == exact => 3,
            s if s == category => 2,
            "other" => 1,
            _ => 0,
        };
        if rank > 0 && best.as_ref().is_none_or(|(held, _)| rank > *held) {
            best = Some((rank, text));
        }
    }
    if chars.get(*at) == Some(&'}') {
        *at += 1;
    }
    if let Some((_, text)) = best {
        out.push_str(&text);
    }
}

fn take_while(chars: &[char], at: &mut usize, keep: impl Fn(char) -> bool) -> String {
    let start = *at;
    while *at < chars.len() && keep(chars[*at]) {
        *at += 1;
    }
    chars[start..*at].iter().collect()
}

/// `<code>x</code>` becomes `x`. A `<` that does not open a tag is kept.
fn strip_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let name = after.trim_start_matches('/');
        let tag_like = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
        match after.find('>') {
            Some(close) if tag_like && after[..close].chars().all(|c| c.is_ascii_alphanumeric() || c == '/') => {
                rest = &after[close + 1..];
            }
            _ => {
                out.push('<');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_file_loads_with_the_same_keys() {
        let english = Catalog::load(Locale::En).messages;
        assert!(english.len() > 5000, "the catalogue should be the full web one");
        for locale in Locale::ALL {
            let catalog = Catalog::load(locale);
            assert_eq!(catalog.messages.len(), english.len(), "{locale:?} is missing keys");
            assert_ne!(catalog.t(locale.name_key()), locale.name_key());
        }
    }

    /// What the web UI has no words for is said in this shell's own: the
    /// same keys in both of its languages, found by every language, and
    /// never under a key the web UI's files use.
    #[test]
    fn the_shells_own_messages_are_there_in_every_language() {
        let (english, chinese) = (flatten(Locale::En.own_source()), flatten(Locale::ZhCn.own_source()));
        assert!(!english.is_empty());
        let keys = |messages: &HashMap<String, String>| {
            let mut keys: Vec<String> = messages.keys().cloned().collect();
            keys.sort();
            keys
        };
        assert_eq!(keys(&english), keys(&chinese));
        let web = flatten(Locale::En.source());
        for key in english.keys() {
            assert!(key.starts_with("Native."), "{key}");
            assert!(!web.contains_key(key), "{key} is the web UI's");
        }
        assert_eq!(Catalog::load(Locale::ZhCn).t("Native.browser.install"), "安装");
        assert_eq!(Catalog::load(Locale::ZhTw).t("Native.browser.install"), "安装");
        assert_eq!(Catalog::load(Locale::Ja).t("Native.browser.install"), "Install");
        assert_eq!(Catalog::load(Locale::En).tf("Native.browser.found", &[("version", "0.3.0".into())]), "bsk 0.3.0");
    }

    #[test]
    fn real_messages_format_as_the_web_ui_formats_them() {
        let zh = Catalog::load(Locale::ZhCn);
        assert_eq!(zh.t("Folder.sidebar.newConversation"), "新建会话");
        assert_eq!(
            zh.tf("AppearanceSettings.currentTheme", &[("theme", "深色".into())]),
            "当前生效主题：深色"
        );
        assert_eq!(zh.tf("AppearanceSettings.customStyle.summaryTokens", &[("count", 3usize.into())]), "3 项覆盖");

        let en = Catalog::load(Locale::En);
        let key = "AppearanceSettings.customStyle.summaryTokens";
        assert_eq!(en.tf(key, &[("count", 1usize.into())]), "1 override");
        assert_eq!(en.tf(key, &[("count", 2usize.into())]), "2 overrides");
    }

    #[test]
    fn the_format_handles_exact_matches_quotes_and_markup() {
        let en = Locale::En;
        let pattern = "{n, plural, =0 {none} one {# file} other {# files}} in {dir}";
        let args = |n: usize| vec![("n", Arg::from(n)), ("dir", Arg::from("src"))];
        assert_eq!(format(pattern, &args(0), en), "none in src");
        assert_eq!(format(pattern, &args(1), en), "1 file in src");
        assert_eq!(format(pattern, &args(12), en), "12 files in src");
        // Apostrophes are literal unless they quote syntax characters.
        assert_eq!(format("仅允许 '-' 和 '_'", &[], Locale::ZhCn), "仅允许 '-' 和 '_'");
        assert_eq!(format("a '{literal}' b", &[], en), "a {literal} b");
        assert_eq!(format("it''s", &[], en), "it's");
        // Markup is dropped, text kept; a bare `<` survives.
        assert_eq!(format("用 <code>,</code> 分隔，1 < 2", &[], Locale::ZhCn), "用 , 分隔，1 < 2");
        // A placeholder nobody filled stays visible.
        assert_eq!(format("Hi {name}", &[], en), "Hi {name}");
    }

    #[test]
    fn posix_locale_names_map_to_languages() {
        assert_eq!(Locale::from_posix("zh_CN.UTF-8"), Some(Locale::ZhCn));
        assert_eq!(Locale::from_posix("zh_TW"), Some(Locale::ZhTw));
        assert_eq!(Locale::from_posix("en_US.UTF-8"), Some(Locale::En));
        assert_eq!(Locale::from_posix("pt_BR.UTF-8@euro"), Some(Locale::Pt));
        assert_eq!(Locale::from_posix("C"), None);
    }

    #[test]
    fn arabic_uses_all_six_plural_forms() {
        let ar = Locale::Ar;
        let forms: Vec<&str> = [0.0, 1.0, 2.0, 5.0, 11.0, 100.0].iter().map(|n| ar.plural(*n)).collect();
        assert_eq!(forms, ["zero", "one", "two", "few", "many", "other"]);
    }
}
