//! What came with each call kept as it came, and sent back on that call alone, to the provider
//! and model that produced it, with chunks shaped as the Gemini API's OpenAI-compatible
//! endpoint sends them.

use super::*;
use crate::assemble::Assembler;
use crate::wire::chat_request;
use crate::wire::tests::{asking, result_of, user};
use glave_event::CallId;
use glave_ports::{Completion, Message, ModelRequest, ToolCall};
use serde_json::{Value, json};

const GEMINI: &str = "generativelanguage.googleapis.com";
const MODEL: &str = "gemini-4-hydrogen";

/// The first of two parallel calls carries the response's signature, written as the server
/// wrote it; the second carries none (Google's thought signatures docs, "Parallel function
/// calling").
const SIGNED: &str = r#"{"google": {"thought_signature": "<Signature A>"}}"#;

fn answered(provider: &str, chunks: &[String]) -> Completion {
    let mut assembler = Assembler::new(provider, MODEL);
    for chunk in chunks {
        assembler.apply(chunk, &mut |_| {}).unwrap();
    }
    assembler.finish().unwrap()
}

/// A response that reads two files at once, its first call signed with `extra`.
fn two_reads(extra: &str) -> Vec<String> {
    vec![
        format!(
            r#"{{"id":"resp-1","model":"{MODEL}","choices":[{{"index":0,"delta":{{"role":"assistant","tool_calls":[{{"extra_content":{extra},"function":{{"arguments":"{{\"path\":\"a.txt\"}}","name":"read"}},"id":"function-call-1","type":"function"}},{{"function":{{"arguments":"{{\"path\":\"b.txt\"}}","name":"read"}},"id":"function-call-2","type":"function"}}]}}}}]}}"#
        ),
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":40,"completion_tokens":12,"total_tokens":52}}"#.to_owned(),
    ]
}

/// The response's message as the conversation holds it, its calls under glave's ids.
fn message_of(completion: &Completion) -> Message {
    let tool_calls = (completion.tool_calls.iter().enumerate())
        .map(|(at, call)| ToolCall {
            call_id: CallId::new(format!("call_{at}")).unwrap(),
            tool: call.tool.clone(),
            arguments: call.arguments.clone(),
        })
        .collect();
    Message::Assistant {
        parts: completion.parts.clone(),
        tool_calls,
    }
}

/// The body sent to `provider` for `model` with `messages`, read back and as its text.
fn sent(provider: &str, model: &str, messages: &[Message]) -> (Value, String) {
    let request = ModelRequest {
        model: model.into(),
        ..asking(messages.to_vec(), Vec::new())
    };
    let wire = chat_request(&request, provider);
    let text = serde_json::to_string(&wire).unwrap();
    (serde_json::from_str(&text).unwrap(), text)
}

#[test]
fn each_call_keeps_what_came_with_it_as_it_came_and_in_order() {
    let completion = answered(GEMINI, &two_reads(SIGNED));
    assert_eq!(completion.tool_calls.len(), 2);
    let [
        Part::Reasoning {
            text: None,
            opaque: Some(opaque),
        },
    ] = completion.parts.as_slice()
    else {
        panic!(
            "one part holds what came with the calls: {:?}",
            completion.parts
        );
    };
    assert_eq!(
        (
            opaque.provider.as_str(),
            opaque.model.as_str(),
            opaque.kind.as_str()
        ),
        (GEMINI, MODEL, KIND)
    );
    assert_eq!(opaque.data, format!("[{SIGNED},null]"), "byte for byte");

    let unsigned = answered("openai", &two_reads("null"));
    assert!(unsigned.parts.is_empty(), "nothing came, nothing is kept");
}

#[test]
fn what_came_with_a_call_goes_back_on_it_every_turn_to_its_provider_and_model_alone() {
    let messages = [
        user("read both"),
        message_of(&answered(GEMINI, &two_reads(SIGNED))),
        result_of("call_0"),
        result_of("call_1"),
        user("again"),
    ];
    let (body, text) = sent(GEMINI, MODEL, &messages);
    let calls = &body["messages"][1]["tool_calls"];
    assert_eq!(
        calls[0]["extra_content"],
        json!({"google": {"thought_signature": "<Signature A>"}}),
        "an earlier turn's too, so the history sent is the same on every call"
    );
    assert!(calls[1].get("extra_content").is_none(), "{calls}");
    assert!(
        text.contains(&format!(r#""extra_content":{SIGNED}"#)),
        "{text}"
    );

    for (provider, model) in [("openrouter", MODEL), (GEMINI, "gemini-3.5-flash-lite")] {
        let (_, text) = sent(provider, model, &messages);
        assert!(
            !text.contains("extra_content"),
            "{provider} {model}: {text}"
        );
    }
}

#[test]
fn reasoning_still_goes_back_beside_what_came_with_the_calls() {
    let mut chunks = vec![
        r#"{"choices":[{"index":0,"delta":{"reasoning_content":"Both at once."}}]}"#.to_owned(),
    ];
    chunks.extend(two_reads(SIGNED));
    let message = message_of(&answered(GEMINI, &chunks));
    let (body, _) = sent(
        GEMINI,
        MODEL,
        &[user("read both"), message, result_of("call_0")],
    );
    let assistant = &body["messages"][1];
    assert_eq!(assistant["reasoning_content"], "Both at once.");
    assert_eq!(
        assistant["tool_calls"][0]["extra_content"]["google"]["thought_signature"],
        "<Signature A>"
    );
}
