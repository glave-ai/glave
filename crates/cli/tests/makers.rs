//! A server's own accounts at the makers, the real binary through the person's server, with
//! `[credits]` in its settings: with `GLAVE_ANTHROPIC_KEY` and `GLAVE_OPENAI_KEY` in its
//! environment, each maker a stand-in on this computer, both serve at once, read and offered as
//! a person's accounts are; only the models glave's price list prices are offered, and each
//! call is charged at the list's price, since the makers say no cost. Google's, with
//! `GLAVE_GOOGLE_KEY`, is offered, asked and priced by the ids its list names after `models/`.
//! Each maker's own makes images: OpenAI's at the list's price of its tokens, Google's at its hold.

use glave_ports::testing::{Running, any_secret};
use glave_provider_anthropic::fake as messages;
use glave_provider_openai::fake::{self as chat, FakeServer};
use serde_json::{Value, json};

use crate::connected::Api;
use crate::credits::at_the_terminal;
use crate::http::serve_http_at;
use crate::support::*;

/// What each answer costs at glave's list, in nanos: both fakes say they read 100 tokens and
/// wrote 10, and Claude Sonnet 5.5 and GPT-6.1 Sol cost $2 a million tokens in and $10 out.
const EACH: i64 = 100 * 2_000 + 10 * 10_000;

/// OpenAI's list of models, as its API answers `GET /v1/models`: one glave's price list prices,
/// one it doesn't.
fn openai_models() -> chat::Reply {
    let listed = json!({"object": "list", "data": [
        {"id": "gpt-6.1-sol", "object": "model", "created": 2, "owned_by": "openai"},
        {"id": "gpt-unpriced-9", "object": "model", "created": 1, "owned_by": "openai"},
    ]});
    chat::Reply::Status(200, listed.to_string())
}

/// What each answer of Gemini 4 Hydrogen costs at glave's list, in nanos: the fake says it read
/// 100 tokens and wrote 10, at $1.50 a million tokens in and $7.50 out.
const HYDROGEN: i64 = 100 * 1_500 + 10 * 7_500;

/// The Gemini API's list of models, as its OpenAI-compatible `GET /models` answers: each id after
/// `models/`, as Google's own cookbook printed it; one glave's price list prices, one it doesn't,
/// an image model it prices too, and one that doesn't chat.
fn gemini_models() -> chat::Reply {
    let listed = json!({"object": "list", "data": [
        {"id": "models/gemini-4-hydrogen", "object": "model", "owned_by": "google"},
        {"id": "models/gemini-unpriced-9", "object": "model", "owned_by": "google"},
        {"id": "models/gemini-nano-banana-2.1", "object": "model", "owned_by": "google"},
        {"id": "models/text-embedding-004", "object": "model", "owned_by": "google"},
    ]});
    chat::Reply::Status(200, listed.to_string())
}

/// The ids `model/list` offers.
fn offered(api: &Api) -> Vec<String> {
    let listed = api.call("model/list", json!({}));
    let models = listed["result"]["models"].as_array().unwrap();
    let ids = models.iter().filter_map(|model| model["id"].as_str());
    ids.map(str::to_owned).collect()
}

#[test]
fn two_makers_serve_at_once_and_where_credits_are_kept_only_priced_models_are_offered() {
    let place = place("makers");
    std::fs::create_dir_all(&place.home).unwrap();
    let settings = "[credits]\nmonthly_limit_usd = 10\n";
    std::fs::write(place.home.join("config.toml"), settings).unwrap();
    // Each lists one model glave's price list prices, and one it doesn't.
    let anthropic_models = json!({"data": [
        {"id": "claude-sonnet-5-5", "type": "model", "created_at": "2026-11-01T00:00:00Z"},
        {"id": "claude-unpriced-9", "type": "model", "created_at": "2026-10-01T00:00:00Z"},
    ], "has_more": false});
    let claude = messages::FakeServer::start(vec![
        messages::Reply::Status(200, anthropic_models.to_string()),
        messages::Reply::text("From Claude."),
    ])
    .unwrap();
    let gpt = FakeServer::start(vec![openai_models(), chat::Reply::text("From GPT.")]).unwrap();
    let (anthropic_key, openai_key) = (any_secret(), any_secret());
    let env = [
        ("GLAVE_ANTHROPIC_KEY", anthropic_key.as_str()),
        ("GLAVE_ANTHROPIC_URL", claude.url()),
        ("GLAVE_OPENAI_KEY", openai_key.as_str()),
        ("GLAVE_OPENAI_URL", gpt.url()),
    ];
    // No model chosen, so `GLAVE_BASE_URL` names nothing used: the discard port.
    let (_served, url, _) = serve_http_at(&place, "http://127.0.0.1:9/v1", &[], &env);
    let api = Api::new(&place, &url);

    // No one connected an account, and the server's own were listed as it started, so its
    // first `model/list` offers them.
    assert_eq!(offered(&api), ["claude-sonnet-5-5", "gpt-6.1-sol"]);
    let providers = api.call("provider/list", json!({}));
    assert_eq!(providers["result"]["providers"], json!([]), "{providers}");
    let listed = api.call("model/list", json!({}));
    let services: Vec<&Value> = (listed["result"]["models"].as_array().unwrap().iter())
        .map(|model| &model["providers"])
        .collect();
    assert_eq!(services, [&json!(["Anthropic"]), &json!(["OpenAI"])]);

    // Each is charged at the list's price, and each maker's key goes to it alone.
    let run = at_the_terminal(&place);
    let (added, said) = run(&["credits", "add", "1", "--reference", "order-1"]);
    assert!(added, "{said}");
    let (sent, said) = run(&["--model", "claude-sonnet-5-5", "hello"]);
    assert!(sent && said.contains("From Claude."), "{said}");
    let (sent, said) = run(&["--model", "gpt-6.1-sol", "hello"]);
    assert!(sent && said.contains("From GPT."), "{said}");
    let credits = api.call("credits/get", json!({}));
    let balance = &credits["result"]["credits"]["account"]["balance"]["nanos"];
    assert_eq!(balance, &json!(1_000_000_000 - 2 * EACH), "{credits}");

    let asked = claude.received();
    assert_eq!(asked.len(), 2, "its models, then one call");
    assert_eq!(asked[1].path, "/v1/messages", "Anthropic's Messages API");
    assert!(
        asked
            .iter()
            .all(|request| request.api_key.as_deref() == Some(&anthropic_key)),
        "Anthropic's key, in x-api-key, on every request"
    );
    let asked = gpt.received();
    assert_eq!(asked.len(), 2, "its models, then one call");
    assert_eq!(asked[1].body["model"], "gpt-6.1-sol");
    let bearer = format!("Bearer {openai_key}");
    assert!(
        asked
            .iter()
            .all(|request| request.authorization.as_deref() == Some(&bearer)),
        "OpenAI's key on every request"
    );
}

#[test]
fn a_person_s_account_at_the_same_maker_never_takes_the_place_of_the_server_s_own() {
    let place = place("makers-precedence");
    let replies = vec![
        openai_models(),
        openai_models(),
        chat::Reply::text("From GPT."),
    ];
    let gpt = FakeServer::start(replies).unwrap();
    let (server_key, their_key) = (any_secret(), any_secret());
    let env = [
        ("GLAVE_OPENAI_KEY", server_key.as_str()),
        ("GLAVE_OPENAI_URL", gpt.url()),
    ];
    let (_served, url, _) = serve_http_at(&place, "http://127.0.0.1:9/v1", &[], &env);
    let api = Api::new(&place, &url);
    // The person on this computer connects their own account at the same maker.
    let connected = api.call(
        "provider/connect",
        json!({"kind": "openai", "key": their_key}),
    );
    assert!(connected.get("result").is_some(), "{connected}");
    let run = at_the_terminal(&place);
    let (sent, said) = run(&["--model", "gpt-6.1-sol", "hello"]);
    assert!(sent && said.contains("From GPT."), "{said}");
    let asked = gpt.received();
    assert_eq!(
        asked.len(),
        3,
        "the server's listing, the person's check, then one call"
    );
    let bearer = |key: &str| Some(format!("Bearer {key}"));
    assert!(
        asked[1].authorization == bearer(&their_key),
        "their key, checked as they connected it"
    );
    assert!(
        asked[2].authorization == bearer(&server_key),
        "the server's own account serves the model"
    );
}

#[test]
fn a_maker_that_can_t_be_reached_as_the_server_starts_keeps_none_of_the_others_from_it() {
    let place = place("makers-unreachable");
    let gpt = FakeServer::start(vec![openai_models()]).unwrap();
    let (anthropic_key, openai_key) = (any_secret(), any_secret());
    let env = [
        ("GLAVE_ANTHROPIC_KEY", anthropic_key.as_str()),
        // Nothing listens on the discard port: refused at once.
        ("GLAVE_ANTHROPIC_URL", "http://127.0.0.1:9"),
        ("GLAVE_OPENAI_KEY", openai_key.as_str()),
        ("GLAVE_OPENAI_URL", gpt.url()),
    ];
    let (_served, url, _) = serve_http_at(&place, "http://127.0.0.1:9/v1", &[], &env);
    let api = Api::new(&place, &url);
    assert_eq!(offered(&api), ["gpt-6.1-sol", "gpt-unpriced-9"]);
}

/// The person's server at `place`, its own account at Google the stand-in `gemini`, asked with
/// `key`, and its session API. Its key alone is the account: the one chat model the list
/// prices, by the id its requests take, and never the image model the list prices too.
fn served_at_google(place: &Place, gemini: &FakeServer, key: &str) -> (Running, Api) {
    let env = [
        ("GLAVE_GOOGLE_KEY", key),
        ("GLAVE_GOOGLE_URL", gemini.url()),
    ];
    let (served, url, _) = serve_http_at(place, "http://127.0.0.1:9/v1", &[], &env);
    let api = Api::new(place, &url);
    assert_eq!(offered(&api), ["gemini-4-hydrogen"]);
    (served, api)
}

#[test]
fn google_is_offered_asked_and_charged_by_the_ids_its_list_names_after_models() {
    let place = place("makers-google");
    std::fs::create_dir_all(&place.home).unwrap();
    let settings = "[credits]\nmonthly_limit_usd = 10\n";
    std::fs::write(place.home.join("config.toml"), settings).unwrap();
    let replies = vec![gemini_models(), chat::Reply::text("From Gemini.")];
    let gemini = FakeServer::start(replies).unwrap();
    let key = any_secret();
    let (_served, api) = served_at_google(&place, &gemini, &key);
    let listed = api.call("model/list", json!({}));
    let services = &listed["result"]["models"][0]["providers"];
    assert_eq!(services, &json!(["Google"]), "{listed}");

    let run = at_the_terminal(&place);
    let (added, said) = run(&["credits", "add", "1", "--reference", "order-1"]);
    assert!(added, "{said}");
    let (sent, said) = run(&["--model", "gemini-4-hydrogen", "hello"]);
    assert!(sent && said.contains("From Gemini."), "{said}");
    let credits = api.call("credits/get", json!({}));
    let balance = &credits["result"]["credits"]["account"]["balance"]["nanos"];
    assert_eq!(balance, &json!(1_000_000_000 - HYDROGEN), "{credits}");

    let asked = gemini.received();
    assert_eq!(asked.len(), 2, "its models, then one call");
    assert!(asked[0].line.ends_with("/models"), "{}", asked[0].line);
    assert!(
        asked[1].line.ends_with("/chat/completions"),
        "{}",
        asked[1].line
    );
    assert_eq!(asked[1].body["model"], "gemini-4-hydrogen");
    let bearer = format!("Bearer {key}");
    assert!(
        asked
            .iter()
            .all(|request| request.authorization.as_deref() == Some(&bearer)),
        "Google's key, as a bearer token, on every request"
    );
}

/// A one-pixel PNG, as an image model sends it, in base64.
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

#[test]
fn the_server_s_own_openai_makes_images_through_its_images_api_at_the_list_s_price() {
    let place = place("makers-images");
    std::fs::create_dir_all(&place.home).unwrap();
    let settings = "[credits]\nmonthly_limit_usd = 10\n";
    std::fs::write(place.home.join("config.toml"), settings).unwrap();
    choose(&place, "permissions", "\"full-access\"");
    choose(&place, "project_memory", "\"off\"");
    // OpenAI's own answer: what it read and made, as its Images API counts them, and no cost.
    let drawn = json!({"created": 1, "data": [{"b64_json": PIXEL}], "output_format": "png",
        "usage": {"input_tokens": 50, "output_tokens": 6_240,
            "input_tokens_details": {"text_tokens": 50, "image_tokens": 0}}});
    let asked = json!({"prompt": "a red circle"});
    // OpenAI's list of models, GPT Image among them, which its image tiers are offered by.
    let listed = json!({"object": "list", "data": [
        {"id": "gpt-6.1-sol", "object": "model", "created": 2, "owned_by": "openai"},
        {"id": "gpt-image-2.6-flare", "object": "model", "created": 1, "owned_by": "system"},
    ]});
    let gpt = FakeServer::start(vec![
        chat::Reply::Status(200, listed.to_string()),
        chat::Reply::tool_call("call_1", "image_generate", &asked),
        chat::Reply::Status(200, drawn.to_string()),
        chat::Reply::text("Drawn."),
    ])
    .unwrap();
    let key = any_secret();
    let env = [
        ("GLAVE_OPENAI_KEY", key.as_str()),
        ("GLAVE_OPENAI_URL", gpt.url()),
    ];
    let (_served, url, _) = serve_http_at(&place, "http://127.0.0.1:9/v1", &[], &env);
    let api = Api::new(&place, &url);
    assert_eq!(offered(&api), ["gpt-6.1-sol"]);
    let (added, said) = at_the_terminal(&place)(&["credits", "add", "1", "--reference", "o-1"]);
    assert!(added, "{said}");

    let thread = api.call("thread/start", json!({}))["result"]["thread"]["id"].clone();
    let said = api.turn(&thread, "draw me a red circle").concat();
    assert!(said.contains("Drawn."), "{said}");
    // Two answers of GPT-6.1 Sol, and the image at GPT Image 2.6 Flare's: 50 tokens of words at
    // $5 a million and 6,240 made at $30.
    let image = 50 * 5_000 + 6_240 * 30_000;
    let credits = api.call("credits/get", json!({}));
    let balance = &credits["result"]["credits"]["account"]["balance"]["nanos"];
    assert_eq!(
        balance,
        &json!(1_000_000_000 - 2 * EACH - image),
        "{credits}"
    );
    let asked = gpt.received();
    assert_eq!(asked[2].line, "POST /v1/images/generations");
    let sent = &asked[2].body;
    assert_eq!(
        (&sent["model"], &sent["quality"], &sent["size"]),
        (
            &json!("gpt-image-2.6-flare"),
            &json!("high"),
            &json!("1024x1024")
        )
    );
    let bearer = format!("Bearer {key}");
    assert!(
        asked[2].authorization.as_deref() == Some(bearer.as_str()),
        "OpenAI's key"
    );
}

#[test]
fn the_server_s_own_google_makes_a_low_image_from_words_alone_charged_its_hold() {
    let place = place("makers-gemini-images");
    std::fs::create_dir_all(&place.home).unwrap();
    let settings = "[credits]\nmonthly_limit_usd = 10\n";
    std::fs::write(place.home.join("config.toml"), settings).unwrap();
    choose(&place, "permissions", "\"full-access\"");
    choose(&place, "project_memory", "\"off\"");
    // The Gemini API's answer: the image and its model, and nothing of what it used.
    let drawn = json!({"data": [{"b64_json": PIXEL}], "model": "gemini-nano-banana-2.1"});
    let asked = json!({"prompt": "a red circle", "quality": "low"});
    let gemini = FakeServer::start(vec![
        gemini_models(),
        chat::Reply::tool_call("call_1", "image_generate", &asked),
        chat::Reply::Status(200, drawn.to_string()),
        chat::Reply::text("Sketched."),
    ])
    .unwrap();
    let key = any_secret();
    let (_served, api) = served_at_google(&place, &gemini, &key);
    let (added, said) = at_the_terminal(&place)(&["credits", "add", "1", "--reference", "o-1"]);
    assert!(added, "{said}");

    let thread = api.call("thread/start", json!({}))["result"]["thread"]["id"].clone();
    let said = api.turn(&thread, "sketch me a red circle").concat();
    assert!(said.contains("Sketched."), "{said}");
    // Two answers of Gemini 4 Hydrogen, and the image at its hold, since Google's answer counts
    // no tokens: the tier's 4,096 tokens made at $30 a million, and its few words at $1.50.
    let credits = api.call("credits/get", json!({}));
    let balance = &credits["result"]["credits"]["account"]["balance"]["nanos"];
    let image = 1_000_000_000 - 2 * HYDROGEN - balance.as_i64().unwrap();
    let made = 4_096 * 30_000;
    assert!(
        (made..made + 1_000 * 1_500).contains(&image),
        "{image}: {credits}"
    );
    let asked = gemini.received();
    assert!(
        asked[2].line.ends_with("/images/generations"),
        "{}",
        asked[2].line
    );
    let sent = &asked[2].body;
    assert_eq!(
        (&sent["model"], &sent["response_format"]),
        (&json!("gemini-nano-banana-2.1"), &json!("b64_json"))
    );
    let bearer = format!("Bearer {key}");
    assert!(
        asked[2].authorization.as_deref() == Some(bearer.as_str()),
        "Google's key"
    );
}
