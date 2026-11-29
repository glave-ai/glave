//! Gemini's thought signatures through the OpenAI-compatible provider, against a fake server
//! answering as the Gemini API's OpenAI-compatible endpoint does: each sent back on the call it
//! came with, as it came, on every call of the thread, through a resume from the log.

use glave_harness::{AllowAll, Permissions, Settings};
use glave_ports::auth::{Auth, IDLE_TIMEOUT};
use glave_ports::testing::any_secret;
use glave_ports::{EventLog, InMemoryLog};
use glave_provider_openai::fake::{FakeServer, Reply};
use glave_provider_openai::{Config, OpenAiCompatible};
use serde_json::{Value, json};

use crate::support::*;

const GEMINI: &str = "generativelanguage.googleapis.com";
const MODEL: &str = "gemini-4-hydrogen";

fn gemini(url: &str) -> OpenAiCompatible {
    OpenAiCompatible::new(Config {
        base_url: url.to_owned(),
        auth: Auth::bearer(Some(any_secret())),
        provider: GEMINI.into(),
        idle_timeout: IDLE_TIMEOUT,
    })
    .unwrap()
}

fn at_gemini() -> Settings {
    let mut settings = Settings::new(MODEL, GEMINI);
    settings.permissions = Permissions::FullAccess;
    settings
}

fn signature(text: &str) -> Value {
    json!({"google": {"thought_signature": text}})
}

/// A response that reads `paths` at once, only its first call carrying the response's
/// `signed` signature (Google's thought signatures docs, "Parallel function calling").
fn signed_reads(signed: &str, paths: &[&str]) -> Reply {
    let calls: Vec<Value> = (paths.iter().enumerate())
        .map(|(at, path)| {
            let mut call = json!({
                "function": {"arguments": json!({"path": path}).to_string(), "name": "read"},
                "id": format!("function-call-{at}"),
                "type": "function",
            });
            if at == 0 {
                call["extra_content"] = signature(signed);
            }
            call
        })
        .collect();
    Reply::Stream(vec![
        json!({"id": "resp-1", "model": MODEL, "choices": [{"index": 0,
            "delta": {"role": "assistant", "tool_calls": calls}}]}),
        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}],
            "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110}}),
    ])
}

/// What each assistant message's calls carried back, in order.
fn carried(body: &Value) -> Vec<Vec<Option<Value>>> {
    let messages = body["messages"].as_array().unwrap();
    (messages.iter())
        .filter(|message| message["role"] == "assistant")
        .map(|message| {
            let calls = message["tool_calls"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            (calls.iter())
                .map(|call| call.get("extra_content").cloned())
                .collect()
        })
        .collect()
}

#[test]
fn each_signature_goes_back_on_its_call_as_it_came_through_a_resume() {
    let dir = folder("signatures");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.join(name), "hi\n").unwrap();
    }
    let server = FakeServer::start(vec![
        signed_reads("sig-A", &["a.txt", "b.txt"]),
        signed_reads("sig-B", &["c.txt"]),
        Reply::text("Read all three."),
        Reply::text("Again."),
    ])
    .unwrap();
    block_on!(async {
        let first = (AllowAll, InMemoryLog::new());
        let harness = serving(
            workspace(&dir).await,
            gemini(server.url()),
            first,
            1,
            at_gemini(),
        );
        let mut thread = harness.start_thread(scope()).await.unwrap();
        turn(&harness, &mut thread, "read them").await;

        // As after a restart: another harness reads the thread from the log alone.
        let raw = harness
            .log()
            .read(&scope(), thread.id, None, usize::MAX)
            .await
            .unwrap();
        let log = InMemoryLog::new();
        log.append(&scope(), &raw).await.unwrap();
        let provider = gemini(server.url());
        let again = serving(
            workspace(&dir).await,
            provider,
            (AllowAll, log),
            1_000,
            at_gemini(),
        );
        let mut resumed = again.resume_thread(scope(), thread.id).await.unwrap();
        turn(&again, &mut resumed, "and again").await;
    });

    let asked: Vec<Value> = server.received().into_iter().map(|r| r.body).collect();
    assert_eq!(asked.len(), 4, "three calls, then one after the resume");
    let (a, b) = (signature("sig-A"), signature("sig-B"));
    assert_eq!(carried(&asked[1]), [vec![Some(a.clone()), None]]);
    let both = [vec![Some(a), None], vec![Some(b)]];
    assert_eq!(carried(&asked[2]), both);
    assert_eq!(
        carried(&asked[3]),
        [both[0].clone(), both[1].clone(), Vec::new()],
        "the last turn's too, after the resume"
    );
    let before = asked[2]["messages"].as_array().unwrap();
    let after = asked[3]["messages"].as_array().unwrap();
    assert_eq!(
        after.get(..before.len()),
        Some(before.as_slice()),
        "the same history as before the resume, so the cache holds"
    );
}
