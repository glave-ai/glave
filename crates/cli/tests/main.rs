//! cli's integration tests, one program: each file is a module of it.

#![cfg(test)]

#[path = "support/http.rs"]
mod http;
#[path = "support/served.rs"]
mod served;
#[path = "support/binary.rs"]
mod support;

mod computer;
mod config;
mod connected;
mod connections;
mod credentials;
mod credits;
mod e2e;
mod folders;
mod https;
mod installed;
mod invited;
mod makers;
mod mcp;
mod memory;
mod onpath;
mod orphans;
mod postgres;
mod project;
mod projects;
mod providers;
mod reading;
mod remote;
mod search;
mod secrets;
mod serve;
mod server;
mod sessions;
mod settings;
mod signup;
mod skills;
mod starter;
mod subagents;
mod tasks;
mod telemetry;
mod terminals;
mod threads;
mod turns;
mod unanswered;
