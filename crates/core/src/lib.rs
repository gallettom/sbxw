//! sbxw's domain rules.
//!
//! Everything here is decided from data: names, the config, the three
//! human-in-the-loop state machines (relay, plans, code map runs), the hook
//! state of agent sessions, every text typed into an agent, and the parsers
//! for what `sbx` prints. No processes, no sockets — the daemon and the CLI
//! bring the world; this crate says what to do with it.

pub mod accounts;
pub mod agent_kind;
pub mod agents;
pub mod anonymise;
pub mod approvals;
pub mod board;
pub mod canvas;
#[cfg(test)]
mod cases;
pub mod artifacts;
pub mod carve;
pub mod codemap;
pub mod codex_usage;
pub mod diagram;
pub mod diff;
pub mod diff_review;
pub mod commands;
pub mod commits;
pub mod chrome;
pub mod config;
pub mod consent;
pub mod emphasis;
pub mod embed;
pub mod envexport;
pub mod envfile;
pub mod favourites;
pub mod history;
pub mod inbox;
pub mod hosts;
pub mod ids;
pub mod invisible;
pub mod jarvis;
pub mod kits;
pub mod lead_gate;
pub mod limits;
pub mod mac;
pub mod mcp;
pub mod messages;
pub mod typed;
pub mod models;
pub mod my_skills;
pub mod names;
pub mod plans;
pub mod policy;
pub mod power;
pub mod ports;
pub mod progress;
pub mod relay;
pub mod remote;
pub mod remote_access;
pub mod remote_hosts;
pub mod session;
pub mod spoken;
pub mod stats;
pub mod sysbin;
pub mod table;
pub mod templates;
pub mod terminal;
pub mod testq;
pub mod team;
pub mod tickets;
pub mod tracker;
pub mod tooling;
pub mod uploads;
pub mod usage;
pub mod voice;
pub mod volumes;

pub use names::{Effort, HostName, ModelId, SandboxName, SandboxRef, ThreadName};
