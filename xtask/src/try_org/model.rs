//! The model a throwaway glave talks to: a stand-in on this computer, at an address the system
//! gives it (glave-ports' fake HTTP server), that answers every chat with one short sentence
//! and says each answer cost a dime, as OpenRouter's `usage.cost` says what a call cost. So
//! chats answer, and receipts show a cost, with no account, network or cost. Told to [`ASK`],
//! it calls the service's tool that asks the person something, so a person can try that card;
//! told to [`DRAW`], it calls glave's own tool that makes an image, and to [`SKETCH`], the same
//! tool at its `low` tier, which Google's Nano Banana serves first; told to [`MAKE`], it makes a
//! spreadsheet with `glave doc` and a PDF, which show as files it made; told to [`LOOK_UP`], glave's
//! own web search, whose search service it stands in for too, at [`SEARCH`], answering every
//! query with one page as Brave's Search API would, so no key and no cost; told to [`REPEAT`],
//! glave's own `schedule`, setting up "check the build" every weekday at 8, so a person can try
//! the card that confirms it, and the schedule's chat after. Under [`OPENROUTER`] it
//! answers as OpenRouter too (`router.rs`), for an OpenRouter account connected with any key,
//! its image API with a picture of its own (`picture.rs`). Under [`OPENAI`] it answers as
//! OpenAI's own API, a maker's, for the server's own account there and an OpenAI account
//! connected with any key: its models, two of them in glave's price list and one not, its
//! Images API with the same picture, and answers that say what they used and no cost, as a
//! maker's do, so glave's list prices them. Under [`GOOGLE`] it answers as the Gemini API's
//! OpenAI-compatible endpoint the same way, its models listed as Google lists them, each id
//! after `models/`, and its `images/generations` with the same picture and nothing of what it
//! used, as Google's answers say nothing, so a glave that keeps credits charges it its hold.

use glave_ports::testing::{FakeHttp, Received};
use serde_json::json;

/// The model glave is told to use.
pub(crate) const MODEL: &str = "try-org";

/// What, said in a message, has it call [`ASKING_TOOL`].
pub(crate) const ASK: &str = "ask me";

/// The tool of [`SERVICE`] that asks the person something.
const ASKING_TOOL: &str = "mcp__Tracker__ask";

/// What, said in a message, has it call [`DRAWING_TOOL`].
pub(crate) const DRAW: &str = "draw me";

/// What, said in a message, has it call [`DRAWING_TOOL`] at its `low` tier.
pub(crate) const SKETCH: &str = "sketch me";

/// glave's own tool that makes an image.
const DRAWING_TOOL: &str = "image_generate";

/// What, said in a message, has it make a spreadsheet with `glave doc` and a PDF ([`making`]).
pub(crate) const MAKE: &str = "make me";

/// The command that makes the spreadsheet: a workbook of two sheets, written by glave itself.
const SHEET: &str = r#"glave doc write "Trip budget.xlsx" <<'EOF'
{"sheets": [
  {"name": "Budget", "header": true, "rows": [["Item", "Total"], ["Flights", 780], ["Hotel", 580], ["Total", "=SUM(B2:B3)"]]},
  {"name": "Flights", "header": true, "rows": [["Leg", "Price"], ["Out", 390], ["Back", 390]]}
]}
EOF"#;

/// A PDF of one page titled "Lisbon plan", line by line, byte for byte: its index (`xref`) says
/// where each of its objects starts, so its lines can't change.
const PLAN: [&str; 36] = [
    "%PDF-1.4",
    "1 0 obj",
    "<</Type/Catalog/Pages 2 0 R>>",
    "endobj",
    "2 0 obj",
    "<</Type/Pages/Kids[3 0 R]/Count 1>>",
    "endobj",
    "3 0 obj",
    "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 144]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>",
    "endobj",
    "4 0 obj",
    "<</Length 41>>",
    "stream",
    "BT /F1 24 Tf 40 60 Td (Lisbon plan) Tj ET",
    "endstream",
    "endobj",
    "5 0 obj",
    "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>",
    "endobj",
    "6 0 obj",
    "<</Title(Lisbon plan)>>",
    "endobj",
    "xref",
    "0 7",
    "0000000000 65535 f ",
    "0000000009 00000 n ",
    "0000000054 00000 n ",
    "0000000105 00000 n ",
    "0000000217 00000 n ",
    "0000000306 00000 n ",
    "0000000369 00000 n ",
    "trailer",
    "<</Size 7/Root 1 0 R/Info 6 0 R>>",
    "startxref",
    "408",
    "%%EOF",
];

/// The command it runs when told to [`MAKE`] something: the spreadsheet, then the PDF.
fn making() -> String {
    let lines: Vec<String> = PLAN.iter().map(|line| format!("'{line}'")).collect();
    format!(
        "{SHEET}\nprintf '%s\\n' {} > 'Lisbon plan.pdf'",
        lines.join(" ")
    )
}

/// glave's own tool that runs a command.
const RUNNING_TOOL: &str = "bash";

/// What, said in a message, has it call [`SEARCHING_TOOL`].
pub(crate) const LOOK_UP: &str = "look up";

/// glave's own tool that searches the web.
const SEARCHING_TOOL: &str = "web_search";

/// What, said in a message, has it call [`SCHEDULING_TOOL`]: "repeat this every weekday at 8".
pub(crate) const REPEAT: &str = "repeat this";

/// glave's own tool that sets up work that repeats.
const SCHEDULING_TOOL: &str = "schedule";

/// Where under the stand-in's address it answers as Brave's web search.
pub(crate) const SEARCH: &str = "/res/v1/web/search";

/// The name of the service it knows, as glave is told of it.
pub(crate) const SERVICE: &str = "Tracker";

/// The model a glave that keeps credits is told to use, one of OpenRouter's sample models, so
/// its catalog prices it (`router.rs`).
pub(crate) const PRICED_MODEL: &str = "deepseek/deepseek-v4.1-flash";

/// What every answer says.
const SAID: &str = "Hello from try-org's stand-in model: it answers every message with this.";

/// What every answer says it used, and that it cost a dime, as OpenRouter's `usage.cost` says.
const ROUTED: &str = r#"{"prompt_tokens":100,"completion_tokens":20,"cost":0.10}"#;

/// What every answer under [`OPENAI`] and [`GOOGLE`] says it used, and no cost, as a maker's
/// answers say none: 20,000 tokens read and 1,000 written, a few cents at the prices glave's
/// list gives.
const DIRECT: &str = r#"{"prompt_tokens":20000,"completion_tokens":1000}"#;

/// Where under the stand-in's address it answers as OpenRouter's API.
pub(crate) const OPENROUTER: &str = "/api/v1";

/// Where under the stand-in's address it answers as OpenAI's own API.
pub(crate) const OPENAI: &str = "/openai/v1";

/// The models it lists as OpenAI's: two glave's price list prices, then one it doesn't, which a
/// glave that keeps credits does not offer; then the GPT Image models glave's image tiers make
/// images with at OpenAI.
const OPENAI_MODELS: [&str; 6] = [
    "gpt-6.1-terra",
    "gpt-6-luna",
    "gpt-try-org-preview",
    "gpt-image-1-mini",
    "gpt-image-2.6-flare",
    "gpt-image-2.6-sunburst",
];

/// Where under the stand-in's address it answers as the Gemini API's OpenAI-compatible
/// endpoint.
pub(crate) const GOOGLE: &str = "/google/v1beta/openai";

/// The models it lists as Google's, as the Gemini API's list names them: two glave's price list
/// prices, then one it doesn't, which a glave that keeps credits does not offer; then the Nano
/// Banana glave's `low` image tier makes images with at Google.
const GOOGLE_MODELS: [&str; 4] = [
    "models/gemini-4-hydrogen",
    "models/gemini-4-neon",
    "models/gemini-try-org-preview",
    "models/gemini-nano-banana-2.1",
];

/// Starts the stand-in, answering until it is dropped: a chat anywhere, OpenRouter's lists
/// under [`OPENROUTER`], OpenAI's under [`OPENAI`], Google's under [`GOOGLE`].
pub(crate) fn start() -> Result<FakeHttp, String> {
    FakeHttp::answering_requests(move |request| {
        let (method, path) = (request.method.as_str(), request.path.as_str());
        let usage = if path.starts_with(OPENAI) || path.starts_with(GOOGLE) {
            DIRECT
        } else {
            ROUTED
        };
        let call = |tool: &str, arguments: &str| calling(tool, arguments, usage);
        let listed = if method == "GET" && path.starts_with(OPENROUTER) {
            super::router::answer(path)
        } else if method == "GET" && path == format!("{OPENAI}/models") {
            Some(makers_models(&OPENAI_MODELS, "openai"))
        } else if method == "GET" && path == format!("{GOOGLE}/models") {
            Some(makers_models(&GOOGLE_MODELS, "google"))
        } else if method == "POST" && path == format!("{OPENROUTER}/images") {
            Some(super::picture::answer())
        } else if method == "POST" && path.starts_with(&format!("{OPENAI}/images/")) {
            Some(super::picture::from_openai())
        } else if method == "POST" && path == format!("{GOOGLE}/images/generations") {
            Some(super::picture::from_google())
        } else if method == "GET" && path.starts_with(SEARCH) {
            Some(found())
        } else {
            None
        };
        match listed {
            Some(listed) => (200, listed.to_string()),
            None if method == "GET" => (404, r#"{"error":{"message":"not found"}}"#.to_owned()),
            None if told(request, ASK, ASKING_TOOL) => (200, call(ASKING_TOOL, "{}")),
            None if told(request, DRAW, DRAWING_TOOL) => {
                let drawn = json!({"prompt": "a checkerboard in two greys"}).to_string();
                (200, call(DRAWING_TOOL, &drawn))
            }
            None if told(request, SKETCH, DRAWING_TOOL) => {
                let sketched = json!({"prompt": "a checkerboard in two greys", "quality": "low"});
                (200, call(DRAWING_TOOL, &sketched.to_string()))
            }
            None if told(request, REPEAT, SCHEDULING_TOOL) => {
                let repeat = json!({"action": "create", "name": "Morning check",
                    "prompt": "Check the build and tell me what broke", "cron": "0 8 * * 1-5"});
                (200, call(SCHEDULING_TOOL, &repeat.to_string()))
            }
            None if told(request, MAKE, RUNNING_TOOL) => {
                let made = json!({"command": making()}).to_string();
                (200, call(RUNNING_TOOL, &made))
            }
            None if told(request, LOOK_UP, SEARCHING_TOOL) => {
                let asked = json!({"query": "glave release notes"}).to_string();
                (200, call(SEARCHING_TOOL, &asked))
            }
            None => (200, chat(usage)),
        }
    })
    .map_err(|err| format!("could not start the stand-in model: {err}"))
}

/// A maker's list of the models `ids`, owned by `owner`, as OpenAI's own API answers
/// `GET /v1/models`: ids, no prices. Made the same day, so glave keeps their order.
fn makers_models(ids: &[&str], owner: &str) -> serde_json::Value {
    let listed = ids.iter().map(
        |id| json!({"id": id, "object": "model", "created": 1_800_000_000, "owned_by": owner}),
    );
    json!({"object": "list", "data": listed.collect::<Vec<_>>()})
}

/// What every search finds, as Brave's web search answers.
fn found() -> serde_json::Value {
    json!({"type": "search", "web": {"type": "search", "results": [{
        "title": "Release notes - try-org's stand-in search",
        "url": "https://example.com/release-notes",
        "description": "Every search finds this page: no search service was asked.",
    }]}})
}

/// A streamed chat answer, as OpenAI's are, saying `usage`.
fn chat(usage: &str) -> String {
    let said = json!({"id": "gen-try-org", "model": MODEL,
        "choices": [{"index": 0, "delta": {"content": SAID}}]});
    let ended = format!(
        r#"{{"choices":[{{"index":0,"delta":{{}},"finish_reason":"stop"}}],"usage":{usage}}}"#
    );
    format!("data: {said}\n\ndata: {ended}\n\ndata: [DONE]\n\n")
}

/// Whether the last message of the chat in `request` is the person's, saying `words`, with
/// `tool` on offer.
fn told(request: &Received, words: &str, tool: &str) -> bool {
    let Ok(body) = serde_json::from_str::<serde_json::Value>(&request.body) else {
        return false;
    };
    let listed = |key: &str| body.get(key).and_then(serde_json::Value::as_array);
    let last = listed("messages").and_then(|all| all.last());
    let said = last.is_some_and(|last| {
        last.get("role").and_then(serde_json::Value::as_str) == Some("user")
            && last.to_string().to_lowercase().contains(words)
    });
    let named = |offered: &serde_json::Value| {
        let name = offered.pointer("/function/name");
        name.and_then(serde_json::Value::as_str) == Some(tool)
    };
    said && listed("tools").is_some_and(|tools| tools.iter().any(named))
}

/// A streamed chat answer that calls `tool` with `arguments`, as JSON text, saying `usage`.
fn calling(tool: &str, arguments: &str, usage: &str) -> String {
    let call = json!({"id": "gen-try-org", "model": MODEL, "choices": [{"index": 0, "delta": {
        "tool_calls": [{"index": 0, "id": "call_try_org", "type": "function",
            "function": {"name": tool, "arguments": arguments}}]
    }}]});
    let ended = format!(
        r#"{{"choices":[{{"index":0,"delta":{{}},"finish_reason":"tool_calls"}}],"usage":{usage}}}"#
    );
    format!("data: {call}\n\ndata: {ended}\n\ndata: [DONE]\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The events of a streamed answer.
    fn events(streamed: &str) -> Vec<serde_json::Value> {
        streamed
            .split("\n\n")
            .filter_map(|event| event.strip_prefix("data: "))
            .filter(|data| *data != "[DONE]")
            .map(|data| serde_json::from_str(data).unwrap())
            .collect()
    }

    #[test]
    fn an_answer_says_its_sentence_and_what_it_cost_or_as_a_maker_only_what_it_used() {
        let streamed = chat(ROUTED);
        let routed = events(&streamed);
        assert_eq!(routed[0]["choices"][0]["delta"]["content"], SAID);
        assert_eq!(routed[1]["usage"]["cost"], 0.1);
        assert!(streamed.ends_with("data: [DONE]\n\n"));
        let direct = events(&calling(ASKING_TOOL, "{}", DIRECT));
        assert_eq!(direct[1]["usage"]["prompt_tokens"], 20_000);
        assert_eq!(direct[1]["usage"].get("cost"), None, "a maker says no cost");
        let ids = |listed: &serde_json::Value| -> Vec<String> {
            let models = listed["data"].as_array().unwrap().iter();
            let ids = models.filter_map(|model| model["id"].as_str());
            ids.map(str::to_owned).collect()
        };
        assert_eq!(ids(&makers_models(&OPENAI_MODELS, "openai")), OPENAI_MODELS);
        assert_eq!(ids(&makers_models(&GOOGLE_MODELS, "google")), GOOGLE_MODELS);
    }

    fn sent(body: &serde_json::Value) -> Received {
        Received {
            method: "POST".to_owned(),
            path: "/v1/chat/completions".to_owned(),
            headers: std::collections::BTreeMap::new(),
            body: body.to_string(),
            bytes: body.to_string().into_bytes(),
        }
    }

    #[test]
    fn only_a_message_that_says_so_has_it_call_the_tool_that_asks() {
        let tools = json!([{"function": {"name": ASKING_TOOL}}]);
        let ask = json!({"role": "user", "content": "Please ask me something"});
        let hello = json!({"role": "user", "content": "hello"});
        let result = json!({"role": "tool", "content": "ask me"});
        let chat = |last: &serde_json::Value| json!({"messages": [last], "tools": tools});
        let told_to_ask = |body: &serde_json::Value| told(&sent(body), ASK, ASKING_TOOL);
        assert!(told_to_ask(&chat(&ask)));
        assert!(!told_to_ask(&chat(&hello)));
        assert!(!told_to_ask(&chat(&result)));
        assert!(!told_to_ask(&json!({"messages": [ask]})));
        assert!(calling(ASKING_TOOL, "{}", ROUTED).contains(ASKING_TOOL));
        let draw = json!({"role": "user", "content": "Draw me a fox"});
        let drawing = json!({"messages": [draw], "tools": [{"function": {"name": DRAWING_TOOL}}]});
        assert!(told(&sent(&drawing), DRAW, DRAWING_TOOL));
        let look = json!({"role": "user", "content": "Look up the release notes"});
        let looking =
            json!({"messages": [look], "tools": [{"function": {"name": SEARCHING_TOOL}}]});
        assert!(told(&sent(&looking), LOOK_UP, SEARCHING_TOOL));
        let make = json!({"role": "user", "content": "Make me a trip budget"});
        let making = json!({"messages": [make], "tools": [{"function": {"name": RUNNING_TOOL}}]});
        assert!(told(&sent(&making), MAKE, RUNNING_TOOL));
        assert_eq!(
            found()["web"]["results"][0]["url"],
            "https://example.com/release-notes"
        );
    }

    /// The PDF it makes is one a reader opens: each object starts where its index says.
    #[test]
    fn the_pdf_it_makes_starts_each_object_where_its_index_says() {
        let pdf = format!("{}\n", PLAN.join("\n"));
        let starts: Vec<usize> = pdf
            .match_indices(" 0 obj\n")
            .map(|(at, _)| {
                pdf.get(..at)
                    .unwrap()
                    .rfind('\n')
                    .map_or(0, |line| line + 1)
            })
            .collect();
        let indexed: Vec<usize> = PLAN
            .iter()
            .filter(|line| line.ends_with(" 00000 n "))
            .map(|line| line.get(..10).unwrap().parse().unwrap())
            .collect();
        assert_eq!(starts, indexed);
        let index = pdf.find("xref\n").unwrap();
        assert!(pdf.contains(&format!("startxref\n{index}\n")));
        assert!(making().ends_with("> 'Lisbon plan.pdf'"));
    }
}
