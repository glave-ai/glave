//! A glave model provider for any API that speaks OpenAI's chat completions protocol:
//! OpenAI, OpenRouter, the Gemini API, Ollama, llama.cpp, vLLM and LM Studio.
//!
//! It translates glave's neutral request into the wire format, streams the response, forwards
//! live text and reasoning, and returns one finished answer with tool calls merged (each with
//! what it came with to send back, such as Gemini's thought signature), usage normalized to
//! inclusive totals, stop reasons mapped, and any reported cost kept exactly.

mod assemble;
mod client;
#[cfg(feature = "fake-server")]
pub mod fake;
mod images;
pub mod lists;
mod maker;
mod reasoning;
mod signatures;
mod wire;

pub use client::{Config, OpenAiCompatible};
pub use images::GEMINI;
