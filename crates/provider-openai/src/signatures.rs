//! Each tool call's `extra_content`, kept exactly as it came and sent back on that call, on
//! every turn, only to the provider and model that produced it. The Gemini API's
//! OpenAI-compatible endpoint puts a call's thought signature there
//! (`extra_content.google.thought_signature`), and Gemini 3 and later refuse a request whose
//! current turn has a call without its signature (`specs/gateway.md`, "Fallback"). No other
//! server sends one, so no other is sent one.

use glave_event::{Opaque, Part};
use serde_json::value::RawValue;

/// The kind of [`Opaque`] that holds a response's calls' `extra_content`: a JSON array, one
/// entry for each call in order, `null` for a call that came with none.
pub(crate) const KIND: &str = "tool_calls.extra_content";

/// The `extra_content` of a response's `calls`, in order, as a part of its message for
/// `provider` and the `model` asked for; `None` when no call came with any.
pub(crate) fn kept(calls: &[Option<Box<RawValue>>], provider: &str, model: &str) -> Option<Part> {
    if calls.iter().all(Option::is_none) {
        return None;
    }
    let data = serde_json::to_string(calls).ok()?;
    Some(Part::Reasoning {
        text: None,
        opaque: Some(Opaque {
            provider: provider.to_owned(),
            model: model.to_owned(),
            kind: KIND.to_owned(),
            data,
        }),
    })
}

/// The `extra_content` each of a message's calls goes back with, in order, from its `parts`,
/// when `provider` and `model` produced it; none otherwise.
pub(crate) fn sent_back<'a>(
    parts: &'a [Part],
    provider: &str,
    model: &str,
) -> Vec<Option<&'a RawValue>> {
    parts
        .iter()
        .find_map(|part| match part {
            Part::Reasoning {
                opaque: Some(opaque),
                ..
            } if opaque.kind == KIND && opaque.provider == provider && opaque.model == model => {
                serde_json::from_str(&opaque.data).ok()
            }
            _ => None,
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
