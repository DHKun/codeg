//! Where an agent let go of the early part of a conversation to make room,
//! keeping a summary of it: read out of what the agent says of such a
//! moment, to be drawn as a line across the conversation, not as a tool
//! call.
//!
//! It arrives as a tool call like any other, told apart by its `_meta`
//! (`src/lib/context-compaction.ts` is the web UI's reading of the same):
//!
//! - `contextCompaction: true`, the older marker, with the counts beside
//!   it (`tokensBefore`, `tokensAfter`) where the agent gives any;
//! - `contextCompaction: {version: 1, …}`, the newer, whose fields are all
//!   optional: `preTokens`, `postTokens`, `durationMs`, `trigger`, `error`.
//!
//! The call's output is the summary only where the core says so
//! (`codeg.compactionSummary: true`): the older shape puts other things on
//! that channel.

use serde_json::Value;

/// What an agent said of one compaction.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compaction {
    /// How much the conversation held before, and after, in tokens.
    pub before: Option<u64>,
    pub after: Option<u64>,
    pub took_ms: Option<u64>,
    /// What set it off, in the agent's word for it.
    pub trigger: Option<String>,
    pub error: Option<String>,
    /// Whether the call's output is the summary that was kept.
    pub has_summary: bool,
}

/// Why it happened, as the two words every agent uses for it; an agent's
/// own word for anything else is shown as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Manual,
    Automatic,
}

impl Compaction {
    /// What a tool call's `_meta` says, if it marks the call as a compaction.
    pub fn read(meta: Option<&Value>) -> Option<Compaction> {
        let meta = meta?.as_object()?;
        let payload = match meta.get("contextCompaction")? {
            Value::Bool(true) => None,
            Value::Object(payload) if payload.get("version").and_then(Value::as_u64).is_some_and(|version| version >= 1) => Some(payload),
            _ => return None,
        };
        let number = |beside: &str, inside: &str| meta.get(beside).and_then(Value::as_u64).or_else(|| payload?.get(inside)?.as_u64());
        let text = |key: &str| payload?.get(key)?.as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string);
        Some(Compaction {
            before: number("tokensBefore", "preTokens"),
            after: number("tokensAfter", "postTokens"),
            took_ms: payload.and_then(|payload| payload.get("durationMs")?.as_u64()).filter(|took| *took > 0),
            trigger: text("trigger"),
            error: text("error"),
            has_summary: meta.get("codeg.compactionSummary") == Some(&Value::Bool(true)),
        })
    }

    /// The counts, when they say the conversation really got smaller: an
    /// agent that reports the same number twice has reported nothing.
    pub fn shrank(&self) -> Option<(u64, u64)> {
        match (self.before, self.after) {
            (Some(before), Some(after)) if before != after => Some((before, after)),
            _ => None,
        }
    }

    pub fn trigger(&self) -> Option<Trigger> {
        match self.trigger.as_deref()?.to_lowercase().as_str() {
            "manual" => Some(Trigger::Manual),
            "auto" | "automatic" => Some(Trigger::Automatic),
            _ => None,
        }
    }

    /// How long it took, short: `3.2s`, `45s`.
    pub fn took(&self) -> Option<String> {
        let seconds = self.took_ms? as f64 / 1000.;
        Some(if seconds >= 10. { format!("{}s", seconds.round() as u64) } else { format!("{seconds:.1}s") })
    }
}

/// What a later word on the same call adds to its `_meta`: its keys over
/// the ones there were.
pub fn merged(meta: Option<&Value>, more: Option<&Value>) -> Option<Value> {
    match (meta, more) {
        (Some(Value::Object(meta)), Some(Value::Object(more))) => {
            let mut merged = meta.clone();
            merged.extend(more.iter().map(|(key, value)| (key.clone(), value.clone())));
            Some(Value::Object(merged))
        }
        (meta, more) => more.or(meta).cloned(),
    }
}

/// A count of tokens with its thousands apart: `152,340`.
pub fn grouped(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{grouped, merged, Compaction, Trigger};
    use serde_json::json;

    #[test]
    fn both_shapes_of_the_marker_are_read_and_nothing_else_is() {
        // The older: a bare marker, the counts beside it.
        let older = json!({ "contextCompaction": true, "tokensBefore": 152_340, "tokensAfter": 31_200 });
        let read = Compaction::read(Some(&older)).unwrap();
        assert_eq!((read.shrank(), read.took(), read.trigger(), read.has_summary), (Some((152_340, 31_200)), None, None, false));

        // The newer: everything inside, all of it optional.
        let bare = json!({ "contextCompaction": { "version": 1 } });
        assert_eq!(Compaction::read(Some(&bare)), Some(Compaction::default()));
        let full = json!({
            "contextCompaction": { "version": 1, "preTokens": 90_000, "postTokens": 12_000, "durationMs": 3_240, "trigger": "automatic" },
            "codeg.compactionSummary": true
        });
        let read = Compaction::read(Some(&full)).unwrap();
        assert_eq!((read.shrank(), read.took().as_deref(), read.trigger(), read.has_summary), (Some((90_000, 12_000)), Some("3.2s"), Some(Trigger::Automatic), true));
        let failed = json!({ "contextCompaction": { "version": 2, "error": " out of room ", "trigger": "Auto", "durationMs": 45_400 } });
        let read = Compaction::read(Some(&failed)).unwrap();
        assert_eq!((read.error.as_deref(), read.trigger(), read.took().as_deref()), (Some("out of room"), Some(Trigger::Automatic), Some("45s")));

        // Not one: no marker, a marker that says no, a version that is none.
        for other in [json!({}), json!({ "contextCompaction": false }), json!({ "contextCompaction": { "version": 0 } }), json!({ "contextCompaction": "yes" }), json!("contextCompaction")] {
            assert_eq!(Compaction::read(Some(&other)), None, "{other}");
        }
        assert_eq!(Compaction::read(None), None);
    }

    #[test]
    fn counts_that_say_nothing_changed_and_words_of_an_agents_own_are_left_alone() {
        let same = json!({ "contextCompaction": true, "tokensBefore": 500, "tokensAfter": 500 });
        assert_eq!(Compaction::read(Some(&same)).unwrap().shrank(), None);
        let own = json!({ "contextCompaction": { "version": 1, "trigger": "threshold", "durationMs": 0 } });
        let read = Compaction::read(Some(&own)).unwrap();
        assert_eq!((read.trigger(), read.trigger.as_deref(), read.took()), (None, Some("threshold"), None));
        let manual = json!({ "contextCompaction": { "version": 1, "trigger": "manual" } });
        assert_eq!(Compaction::read(Some(&manual)).unwrap().trigger(), Some(Trigger::Manual));
    }

    #[test]
    fn what_comes_later_is_laid_over_what_was_said_first() {
        let first = json!({ "contextCompaction": { "version": 1 }, "kept": 1 });
        let later = json!({ "contextCompaction": { "version": 1, "postTokens": 9 }, "codeg.compactionSummary": true });
        let both = merged(Some(&first), Some(&later)).unwrap();
        assert_eq!(both, json!({ "contextCompaction": { "version": 1, "postTokens": 9 }, "codeg.compactionSummary": true, "kept": 1 }));
        assert_eq!(merged(Some(&first), None), Some(first.clone()));
        assert_eq!(merged(None, Some(&later)), Some(later));
        assert_eq!(merged(None, None), None);
    }

    #[test]
    fn counts_are_written_with_their_thousands_apart() {
        assert_eq!([grouped(0), grouped(999), grouped(1_000), grouped(31_200), grouped(1_234_567)], ["0", "999", "1,000", "31,200", "1,234,567"]);
    }
}
