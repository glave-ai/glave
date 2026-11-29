//! harness's integration tests, one program: each file is a module of it.

#![cfg(test)]

#[path = "support/script.rs"]
mod support;

#[path = "support/wire.rs"]
mod wire;

mod actors;
mod approvals;
mod background;
mod blobs;
mod cancel;
mod checks;
mod compaction;
mod compaction_asked;
mod computers;
mod connection_places;
mod faults;
mod files;
mod homes;
mod hooks;
mod install;
mod instructions;
mod judge;
mod judge_typed;
mod log_failures;
mod made;
mod media;
mod modes;
mod moved;
mod network;
mod outside_sandbox;
mod plan;
mod prefix;
mod prefix_kept;
mod project_folders;
mod purposes;
mod reading;
mod repeating;
mod retry;
mod service;
mod signatures;
mod skills;
mod sources;
mod steer;
mod step_limit;
mod subagents;
mod summaries;
mod too_long;
mod tool_search;
mod turn;
mod untrusted;
mod untrusted_after;
mod walled_again;
mod web_search;
mod worktrees;
