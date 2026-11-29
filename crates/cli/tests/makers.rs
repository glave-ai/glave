//! A server's own accounts at the makers, the real binary through the person's server, with
//! `[credits]` in its settings: with `GLAVE_ANTHROPIC_KEY` and `GLAVE_OPENAI_KEY` in its
//! environment, each maker a stand-in on this computer, both serve at once, read and offered as
//! a person's accounts are; only the models glave's price list prices are offered, and each
//! call is charged at the list's price, since the makers say no cost.

use glave_ports::testing::any_secret;
use glave_provider_anthropic::fake as messages;
use glave_provider_openai::fake::{self as chat, FakeServer};
use serde_json::{Value, json};

use crate::connected::Api;
use crate::http::serve_http_at;
use crate::support::*;

/// What each answer costs at glave's list, in nanos: both fakes say they read 100 tokens and
/// wrote 10, and Claude Sonnet 5.5 and GPT-6.1 Sol cost $2 a million tokens in and $10 out.
const EACH: i64 = 100 * 2_000 + 10 * 10_000;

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
    let openai_models = json!({"object": "list", "data": [
        {"id": "gpt-6.1-sol", "object": "model", "created": 2, "owned_by": "openai"},
        {"id": "gpt-unpriced-9", "object": "model", "created": 1, "owned_by": "openai"},
    ]});
    let claude = messages::FakeServer::start(vec![
        messages::Reply::Status(200, anthropic_models.to_string()),
        messages::Reply::text("From Claude."),
    ])
    .unwrap();
    let gpt = FakeServer::start(vec![
        chat::Reply::Status(200, openai_models.to_string()),
        chat::Reply::text("From GPT."),
    ])
    .unwrap();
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

    // No one connected an account, and the server's own are read all the same.
    let refreshed = api.call("provider/refresh", json!({}));
    assert_eq!(refreshed["result"]["providers"], json!([]), "{refreshed}");
    assert_eq!(offered(&api), ["claude-sonnet-5-5", "gpt-6.1-sol"]);
    let listed = api.call("model/list", json!({}));
    let services: Vec<&Value> = (listed["result"]["models"].as_array().unwrap().iter())
        .map(|model| &model["providers"])
        .collect();
    assert_eq!(services, [&json!(["Anthropic"]), &json!(["OpenAI"])]);

    // Each is charged at the list's price, and each maker's key goes to it alone.
    let dummy = FakeServer::start(Vec::new()).unwrap();
    let run = |words: &[&str]| {
        let output = glave(&place, &dummy, words, "");
        (output.status.success(), text(&output))
    };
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
