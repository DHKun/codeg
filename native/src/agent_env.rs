//! The agents that are set up through their environment alone: what they
//! are started with names the key they sign in with and where they send
//! their requests. Their part of the config page (`agent_config.rs`) writes
//! those names into the environment the application keeps for them, and
//! leaves every other name in it as it is.
//!
//! - **CodeBuddy** (Tencent): `CODEBUDDY_API_KEY`, and which of its builds
//!   it is: the overseas one has `CODEBUDDY_INTERNET_ENVIRONMENT` unset (not
//!   empty), the one for China `internal`, iOA `ioa`; a deployment of one's
//!   own is reached at `CODEBUDDY_BASE_URL`, and then the other is unset.
//! - **DeepSeek** (through `deepseek-acp`): `DEEPSEEK_API_KEY` and
//!   `DEEPSEEK_BASE_URL`, empty meaning the adapter's own. A
//!   `DEEPSEEK_ACP_PROVIDER` that holds an address is taken out: an older
//!   form of the web front end wrote the address there, where it stops every
//!   session from starting.
//!
//! A field that is left empty takes its name out of the environment rather
//! than writing it empty: empty is not "the default" to these agents.

use std::collections::BTreeMap;

use codeg_lib::models::AgentType;

pub type Env = BTreeMap<String, String>;

pub const CODEBUDDY_KEY: &str = "CODEBUDDY_API_KEY";
pub const CODEBUDDY_REGION: &str = "CODEBUDDY_INTERNET_ENVIRONMENT";
pub const CODEBUDDY_ADDRESS: &str = "CODEBUDDY_BASE_URL";
pub const DEEPSEEK_KEY: &str = "DEEPSEEK_API_KEY";
pub const DEEPSEEK_ADDRESS: &str = "DEEPSEEK_BASE_URL";
const DEEPSEEK_ROUTE: &str = "DEEPSEEK_ACP_PROVIDER";
/// Where DeepSeek is reached when no address is given.
pub const DEEPSEEK_DEFAULT_ADDRESS: &str = "https://api.deepseek.com";

/// Which of CodeBuddy's builds is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Overseas,
    China,
    Ioa,
    /// A deployment of one's own, at an address.
    OwnServer,
}

impl Region {
    pub const ALL: [Region; 4] = [Region::Overseas, Region::China, Region::Ioa, Region::OwnServer];

    /// The catalog's name for it, under `AcpAgentSettings.codebuddy`.
    pub fn label(self) -> &'static str {
        match self {
            Region::Overseas => "envOverseas",
            Region::China => "envChina",
            Region::Ioa => "envIoa",
            Region::OwnServer => "envSelfHosted",
        }
    }
}

/// The agents whose part of the config page is a form over their environment.
pub fn env_form(agent: AgentType) -> bool {
    matches!(agent, AgentType::CodeBuddy | AgentType::DeepSeek)
}

fn given(env: &Env, name: &str) -> Option<String> {
    env.get(name).map(|value| value.trim().to_string()).filter(|value| !value.is_empty())
}

/// Which build CodeBuddy's environment names: an address of its own over
/// everything else.
pub fn region_of(env: &Env) -> Region {
    if given(env, CODEBUDDY_ADDRESS).is_some() {
        return Region::OwnServer;
    }
    match given(env, CODEBUDDY_REGION).map(|region| region.to_lowercase()).as_deref() {
        Some("internal") => Region::China,
        Some("ioa") => Region::Ioa,
        _ => Region::Overseas,
    }
}

/// The value, trimmed, or the name taken out when there is none.
pub fn set_or_remove(env: &mut Env, name: &str, value: &str) {
    match value.trim() {
        "" => drop(env.remove(name)),
        value => drop(env.insert(name.to_string(), value.to_string())),
    }
}

/// An address without the slashes at its end: the agents put their paths after it.
fn without_trailing_slash(address: &str) -> String {
    address.trim().trim_end_matches('/').to_string()
}

/// CodeBuddy's environment after the form: its key, and its build or the
/// address of one's own. Every other name is left as it was.
pub fn codebuddy_env(before: &Env, key: &str, region: Region, address: &str) -> Env {
    let mut env = before.clone();
    set_or_remove(&mut env, CODEBUDDY_KEY, key);
    match region {
        Region::OwnServer => {
            env.remove(CODEBUDDY_REGION);
            set_or_remove(&mut env, CODEBUDDY_ADDRESS, &without_trailing_slash(address));
        }
        Region::Overseas => {
            env.remove(CODEBUDDY_ADDRESS);
            env.remove(CODEBUDDY_REGION);
        }
        Region::China | Region::Ioa => {
            env.remove(CODEBUDDY_ADDRESS);
            env.insert(CODEBUDDY_REGION.to_string(), if region == Region::China { "internal" } else { "ioa" }.to_string());
        }
    }
    env
}

/// DeepSeek's environment after the form: its key and its address. Every
/// other name is left as it was, but for a route that holds an address.
pub fn deepseek_env(before: &Env, key: &str, address: &str) -> Env {
    let mut env = before.clone();
    if given(&env, DEEPSEEK_ROUTE).is_some_and(|route| route.to_lowercase().starts_with("http://") || route.to_lowercase().starts_with("https://")) {
        env.remove(DEEPSEEK_ROUTE);
    }
    set_or_remove(&mut env, DEEPSEEK_KEY, key);
    set_or_remove(&mut env, DEEPSEEK_ADDRESS, &without_trailing_slash(address));
    env
}

/// The part of an http(s) address after its scheme, where it has one.
fn after_scheme(address: &str) -> Option<&str> {
    let lower = address.to_ascii_lowercase();
    let scheme = ["https://", "http://"].into_iter().find(|scheme| lower.starts_with(scheme))?;
    Some(&address[scheme.len()..])
}

/// Whether this is an address CodeBuddy can be sent to: http(s), with a host.
pub fn codebuddy_address_ok(address: &str) -> bool {
    let address = address.trim();
    after_scheme(address).is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/') && !rest.contains(char::is_whitespace))
}

/// Whether DeepSeek can be sent to this address: empty (its own), or
/// http(s) with a host, no user in it, and no query or fragment (the
/// adapter puts its path after the address as text, where a `?` would take
/// it into the query).
pub fn deepseek_address_ok(address: &str) -> bool {
    let address = address.trim();
    if address.is_empty() {
        return true;
    }
    if address.contains(['?', '#']) {
        return false;
    }
    let Some(rest) = after_scheme(address) else { return false };
    let host = rest.split('/').next().unwrap_or_default();
    !host.is_empty() && !host.contains('@') && !rest.contains(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::{codebuddy_address_ok, codebuddy_env, deepseek_address_ok, deepseek_env, region_of, Env, Region};

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    #[test]
    fn codebuddys_build_is_read_from_its_environment_and_written_back() {
        assert_eq!(region_of(&env(&[])), Region::Overseas);
        assert_eq!(region_of(&env(&[("CODEBUDDY_INTERNET_ENVIRONMENT", " Internal ")])), Region::China);
        assert_eq!(region_of(&env(&[("CODEBUDDY_INTERNET_ENVIRONMENT", "ioa")])), Region::Ioa);
        assert_eq!(region_of(&env(&[("CODEBUDDY_INTERNET_ENVIRONMENT", "elsewhere")])), Region::Overseas);
        // An address of its own is the build, whatever else is set.
        assert_eq!(region_of(&env(&[("CODEBUDDY_BASE_URL", "https://cb.example"), ("CODEBUDDY_INTERNET_ENVIRONMENT", "internal")])), Region::OwnServer);

        let before = env(&[("CODEBUDDY_API_KEY", "old"), ("CODEBUDDY_BASE_URL", "https://old"), ("OTHER", "kept")]);
        // China: the build named, the address gone, the key replaced, the rest kept.
        assert_eq!(codebuddy_env(&before, " new-key ", Region::China, ""), env(&[("CODEBUDDY_API_KEY", "new-key"), ("CODEBUDDY_INTERNET_ENVIRONMENT", "internal"), ("OTHER", "kept")]));
        // Overseas: neither is set, not even empty. An empty key is no key.
        assert_eq!(codebuddy_env(&before, "", Region::Overseas, "https://ignored"), env(&[("OTHER", "kept")]));
        // A server of one's own: its address without the slash at its end, and no build named.
        let own = env(&[("CODEBUDDY_INTERNET_ENVIRONMENT", "ioa")]);
        assert_eq!(codebuddy_env(&own, "k", Region::OwnServer, " https://cb.example/// "), env(&[("CODEBUDDY_API_KEY", "k"), ("CODEBUDDY_BASE_URL", "https://cb.example")]));
        assert!(codebuddy_address_ok("https://cb.example") && codebuddy_address_ok("HTTP://10.0.0.1:8080/"));
        assert!(!codebuddy_address_ok("cb.example") && !codebuddy_address_ok("https://") && !codebuddy_address_ok("ftp://cb.example"));
    }

    #[test]
    fn deepseeks_key_and_address_are_written_and_what_broke_it_is_taken_out() {
        let before = env(&[("DEEPSEEK_ACP_PROVIDER", "https://api.deepseek.com"), ("DEEPSEEK_ACP_MODEL", "deepseek-v4")]);
        // The route that held an address goes; the model stays; the address loses its slash.
        assert_eq!(deepseek_env(&before, "sk-1", "https://gw.example/v1/"), env(&[("DEEPSEEK_ACP_MODEL", "deepseek-v4"), ("DEEPSEEK_API_KEY", "sk-1"), ("DEEPSEEK_BASE_URL", "https://gw.example/v1")]));
        // A real route is kept. Empty fields take their names out.
        let routed = env(&[("DEEPSEEK_ACP_PROVIDER", "deepseek-official"), ("DEEPSEEK_API_KEY", "old"), ("DEEPSEEK_BASE_URL", "https://old")]);
        assert_eq!(deepseek_env(&routed, " ", ""), env(&[("DEEPSEEK_ACP_PROVIDER", "deepseek-official")]));
        for ok in ["", " ", "https://api.deepseek.com", "http://127.0.0.1:8000/v1"] {
            assert!(deepseek_address_ok(ok), "{ok:?}");
        }
        for not in ["api.deepseek.com", "https://gw/v1?api-version=1", "https://gw/v1?", "https://gw#x", "https://user:pw@gw", "ftp://gw", "https://"] {
            assert!(!deepseek_address_ok(not), "{not:?}");
        }
    }

    #[test]
    fn the_words_are_there() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for region in Region::ALL {
            assert!(catalog.has(&format!("AcpAgentSettings.codebuddy.{}", region.label())), "{region:?}");
        }
        for key in [
            "codebuddy.configManagement", "codebuddy.configDescription", "codebuddy.apiKeyLabel", "codebuddy.apiKeyHint", "codebuddy.apiKeyHintSelfHosted", "codebuddy.environmentLabel", "codebuddy.environmentHint",
            "codebuddy.baseUrlLabel", "codebuddy.baseUrlPlaceholder", "codebuddy.baseUrlHint", "codebuddy.baseUrlInvalid", "codebuddy.loginHint", "deepseek.configManagement", "deepseek.configDescription",
            "deepseek.baseUrlLabel", "deepseek.baseUrlHint", "deepseek.baseUrlInvalid", "deepseek.apiKeyLabel", "deepseek.apiKeyHint", "toasts.codeBuddySaved", "toasts.saveCodeBuddyFailed", "toasts.saveDeepSeekFailed",
        ] {
            assert!(catalog.has(&format!("AcpAgentSettings.{key}")), "{key}");
        }
    }
}
