//! Codeg's native desktop shell: gpui over the codeg core, no webview.
//!
//! The binary (`main.rs`) is only the startup sequence; everything else
//! lives in this library so that tests under `tests/` can drive it from a
//! process of their own, with their own data directory.

pub mod accounts;
pub mod agent_config;
pub mod agent_env;
pub mod agent_forms;
pub mod agents;
pub mod antigravity;
pub mod asking;
pub mod attach;
pub mod automations;
pub mod autostart;
pub mod backup;
pub mod browser;
pub mod changes;
pub mod cline;
pub mod channels;
pub mod codex_models;
pub mod compaction;
pub mod conversation;
pub mod core;
pub mod credentials;
pub mod custom;
pub mod deepseek_models;
pub mod details;
pub mod diff;
pub mod files;
pub mod fonts;
pub mod forge;
pub mod gitlog;
pub mod groups;
pub mod guard;
pub mod hermes;
pub mod i18n;
pub mod importing;
pub mod instance;
pub mod keys;
pub mod kimi;
pub mod link;
pub mod live;
pub mod logs;
pub mod mcp;
pub mod notify;
pub mod openclaw;
pub mod packs;
pub mod pi;
pub mod picture;
pub mod pointer;
pub mod providers;
pub mod proxy;
pub mod quick;
pub mod shell_setting;
pub mod skills;
pub mod tabs;
pub mod tasks;
pub mod term;
pub mod terminal;
pub mod tool;
pub mod tray;
pub mod tools_setting;
pub mod ui;
pub mod usage;
pub mod window_state;
