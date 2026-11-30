//! Listing an account's models: when the person adds it, so a key that does not work is
//! refused at once with what to do, and again whenever its catalog is refreshed. The models
//! glave offers come from the answer, each as the listing describes it: newest first, only
//! the language models it can talk with, at most a thousand, each by the id its service's
//! requests and glave's price list name it by.

use std::cmp::Reverse;
use std::time::Duration;

use glave_event::{CatalogModel, ProviderConnected, ProviderKind};
use glave_ports::ProviderError;
use serde_json::Value;

use super::card::modalities;
use super::services::{self, Listing};
use crate::config::Endpoint;
use crate::model::Model;

/// How long the check may take.
const CHECK: Duration = Duration::from_secs(20);

/// The most models one account offers.
const MOST: usize = 1_000;

/// The longest model id kept, in bytes, as the harness allows.
const LONGEST_ID: usize = 255;

/// What the Gemini API's list puts before each id ([`Listing::Gemini`]).
const GEMINI_PREFIX: &str = "models/";

/// Words in the ids of models that do not chat: speech, images, embeddings and the like. Only
/// for a listing that says nothing of what a model gives out, as OpenAI's own `/models`, the
/// Gemini API's and Ollama's: where a listing says (`language`), it is surer than a name, which
/// can mislead. Google's image models are its Nano Bananas.
const NOT_CHAT: &[&str] = &[
    "audio",
    "babbage",
    "banana",
    "dall-e",
    "davinci",
    "embed",
    "image",
    "moderation",
    "realtime",
    "search",
    "transcribe",
    "tts",
    "whisper",
];

/// The models `account` offers, asked at `endpoint` with its key: an error when the key does
/// not work there, or the service cannot be reached.
pub(super) async fn models(
    account: &ProviderConnected,
    endpoint: &Endpoint,
) -> Result<Vec<CatalogModel>, ProviderError> {
    let listed = listing(account.kind, endpoint).await?;
    Ok(offered(account.kind, account.url.as_deref(), &listed))
}

/// What the account at `endpoint` lists, its `/models` answer, asked with its key: an error
/// when the key does not work there, or the service cannot be reached.
pub(super) async fn listing(
    kind: ProviderKind,
    endpoint: &Endpoint,
) -> Result<Value, ProviderError> {
    let model = Model::for_endpoint(endpoint)?;
    let asked = async {
        // OpenRouter lists its models to anyone, so the key is checked on its own.
        if kind == ProviderKind::Openrouter {
            model.get("key").await?;
        }
        let path = match kind {
            ProviderKind::Anthropic => "models?limit=1000",
            _ => "models",
        };
        model.get(path).await
    };
    tokio::time::timeout(CHECK, asked)
        .await
        .map_err(|_| ProviderError::Timeout {
            seconds: CHECK.as_secs(),
        })?
}

/// The image models of `listing`, a `/models` answer, that glave's image tiers name at the
/// service of `kind` and `url`, a maker's own API whose list holds them beside its chat models
/// (`media.rs`): OpenAI's GPT Image, Google's Nano Banana; none at any other.
pub(super) fn images(kind: ProviderKind, url: Option<&str>, listing: &Value) -> Vec<CatalogModel> {
    let Some(service) = services::known(kind, url) else {
        return Vec::new();
    };
    let reads = services::listing(kind, url);
    let data = listing.get("data").and_then(Value::as_array);
    let listed = |id: &&str| {
        let ids = data.into_iter().flatten();
        let ids = ids.filter_map(|model| model.get("id")?.as_str());
        ids.map(|listed| own_id(reads, listed.trim()))
            .any(|listed| listed == *id)
    };
    let ids = super::media::made_at(service.name)
        .into_iter()
        .filter(listed);
    ids.map(CatalogModel::new).collect()
}

/// `id` as a list that reads as `reads` names it, by the id its service's requests take.
fn own_id(reads: Listing, id: &str) -> &str {
    match reads {
        Listing::Gemini => id.strip_prefix(GEMINI_PREFIX).unwrap_or(id),
        Listing::Plain => id,
    }
}

/// The models of `listing`, a `/models` answer, that glave offers for an account at `kind` and
/// `url`, each as the listing describes it, by its id without what that service's list puts
/// before it.
pub(super) fn offered(kind: ProviderKind, url: Option<&str>, listing: &Value) -> Vec<CatalogModel> {
    let Some(data) = listing.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let reads = services::listing(kind, url);
    let mut listed: Vec<(i64, &str, &Value)> = data
        .iter()
        .filter_map(|model| {
            let id = own_id(reads, model.get("id")?.as_str()?.trim());
            let printable = !id.chars().any(|c| c.is_control() || c.is_whitespace());
            let usable = !id.is_empty()
                && id.len() <= LONGEST_ID
                && printable
                && chats(kind, reads, id, model);
            usable.then(|| (created(model), id, model))
        })
        .collect();
    // Stable: models the service gives no date keep its order.
    listed.sort_by_key(|(created, _, _)| Reverse(*created));
    let mut models: Vec<CatalogModel> = Vec::new();
    for (_, id, model) in listed {
        if models.len() == MOST {
            break;
        }
        if !models.iter().any(|kept| kept.id == id) {
            models.push(super::card::described(id, model));
        }
    }
    models
}

/// Whether glave can talk with `id` at `kind`, whose list reads as `reads`, as far as the
/// listing tells: a language model (`language`), which at OpenRouter must say it takes tools,
/// at OpenAI is one of its chat models by its name's beginning, and at the Gemini API is a
/// Gemini by its name too (not Veo, Imagen or Gemma), other than one for the live API alone,
/// which chat completions don't serve.
fn chats(kind: ProviderKind, reads: Listing, id: &str, model: &Value) -> bool {
    let lower = id.to_ascii_lowercase();
    if !language(&lower, model) {
        return false;
    }
    match (kind, reads) {
        (ProviderKind::Openai, _) => {
            let reasoning =
                lower.starts_with('o') && lower.chars().nth(1).is_some_and(|c| c.is_ascii_digit());
            lower.starts_with("gpt-") || lower.starts_with("chatgpt-") || reasoning
        }
        (ProviderKind::Openrouter, _) => model
            .get("supported_parameters")
            .and_then(Value::as_array)
            .is_some_and(|parameters| parameters.iter().any(|p| p == "tools")),
        (_, Listing::Gemini) => {
            lower.starts_with("gemini-") && !lower.split('-').any(|word| word == "live")
        }
        (ProviderKind::Anthropic | ProviderKind::Compatible, Listing::Plain) => true,
    }
}

/// Whether the model is a language model, by what the listing says it takes in and gives out:
/// text in (images in too, which is how glave shows a model the screen), and text out and
/// nothing else, no image, speech or embedding beside it. A listing that says nothing of what
/// it gives out leaves it to the model's lowercased id, `lower` (`NOT_CHAT`).
fn language(lower: &str, model: &Value) -> bool {
    let takes_text = modalities(model, "input_modalities")
        .is_none_or(|input| input.iter().any(|modality| modality == "text"));
    let gives_text = match modalities(model, "output_modalities") {
        Some(output) => output.iter().all(|modality| modality == "text"),
        None => !NOT_CHAT.iter().any(|word| lower.contains(word)),
    };
    takes_text && gives_text
}

/// When the model was released, in seconds, as the listing says: `created` (OpenAI and
/// OpenRouter) or `created_at` (Anthropic); 0 when it does not.
fn created(model: &Value) -> i64 {
    if let Some(seconds) = model.get("created").and_then(Value::as_i64) {
        return seconds;
    }
    model
        .get("created_at")
        .and_then(Value::as_str)
        .and_then(|text| text.parse::<jiff::Timestamp>().ok())
        .map_or(0, jiff::Timestamp::as_second)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The ids `offered` gives.
    fn ids(kind: ProviderKind, listing: &Value) -> Vec<String> {
        offered(kind, None, listing)
            .into_iter()
            .map(|m| m.id)
            .collect()
    }

    #[test]
    fn openai_offers_its_chat_models_newest_first() {
        let listing = json!({"data": [
            {"id": "gpt-old", "created": 1},
            {"id": "text-embedding-3-large", "created": 9},
            {"id": "gpt-new", "created": 5},
            {"id": "o4-mini", "created": 3},
            {"id": "gpt-realtime", "created": 8},
            {"id": "whisper-1", "created": 7},
            {"id": "omni-moderation-latest", "created": 6},
        ]});
        assert_eq!(
            ids(ProviderKind::Openai, &listing),
            ["gpt-new", "o4-mini", "gpt-old"]
        );
    }

    #[test]
    fn openai_s_catalog_keeps_the_gpt_image_models_its_list_shows_that_the_tiers_name() {
        let listing = json!({"data": [
            {"id": "gpt-6-luna", "created": 3},
            {"id": "gpt-image-2.6-flare", "created": 2},
            {"id": "gpt-image-1.5", "created": 1},
        ]});
        let kept = |kind, url| images(kind, url, &listing).into_iter().map(|m| m.id);
        assert_eq!(
            kept(ProviderKind::Openai, None).collect::<Vec<_>>(),
            ["gpt-image-2.6-flare"]
        );
        assert_eq!(ids(ProviderKind::Openai, &listing), ["gpt-6-luna"]);
        assert_eq!(
            kept(ProviderKind::Compatible, None).count(),
            0,
            "a maker's alone"
        );
    }

    #[test]
    fn google_s_catalog_keeps_the_nano_banana_its_list_shows_by_its_bare_id() {
        let listing = json!({"data": [
            {"id": "models/gemini-4-hydrogen"},
            {"id": "models/gemini-nano-banana-2.1"},
            {"id": "models/gemini-3.1-flash-image"},
        ]});
        let gemini = Some("https://generativelanguage.googleapis.com/v1beta/openai");
        let kept = |url| -> Vec<String> {
            let kept = images(ProviderKind::Compatible, url, &listing).into_iter();
            kept.map(|m| m.id).collect()
        };
        assert_eq!(
            kept(gemini),
            ["gemini-nano-banana-2.1"],
            "the one its tier names"
        );
        let elsewhere = Some("https://api.deepinfra.com/v1/openai");
        assert_eq!(kept(elsewhere), Vec::<String>::new());
    }

    #[test]
    fn openrouter_offers_the_models_that_take_tools() {
        let listing = json!({"data": [
            {"id": "a/talks", "created": 2, "supported_parameters": ["tools", "temperature"]},
            {"id": "b/silent", "created": 3, "supported_parameters": ["temperature"]},
            {"id": "c/unknown", "created": 4},
        ]});
        assert_eq!(ids(ProviderKind::Openrouter, &listing), ["a/talks"]);
    }

    #[test]
    fn openrouter_offers_language_models_by_what_each_takes_in_and_gives_out() {
        // Listed as OpenRouter's `/models` lists models, cut to what decides.
        let model = |id: &str, input: &[&str], output: &[&str]| {
            json!({
                "id": id,
                "created": 1,
                "architecture": {"input_modalities": input, "output_modalities": output},
                "supported_parameters": ["tools", "tool_choice", "max_tokens"],
            })
        };
        let listing = json!({"data": [
            // Makes images, though it gives text too and takes tools: left out, whatever its
            // name says.
            model("google/gemini-2.5-flash-image", &["image", "text"], &["image", "text"]),
            model("acme/painter", &["text"], &["text", "image"]),
            // Speaks, or gives embeddings: left out.
            model("openai/gpt-4o-audio-preview", &["text", "audio"], &["text", "audio"]),
            model("openai/text-embedding-3-small", &["text"], &["embeddings"]),
            // Reads images and files and writes text: kept, even when its name says image.
            model("anthropic/claude-sonnet-4.5", &["text", "image", "file"], &["text"]),
            model("acme/image-describer", &["image", "text"], &["text"]),
            // Takes no text in.
            model("acme/listener", &["audio"], &["text"]),
        ]});
        assert_eq!(
            ids(ProviderKind::Openrouter, &listing),
            ["anthropic/claude-sonnet-4.5", "acme/image-describer"]
        );
        // A listing that says nothing of what a model gives out, or says it with an empty
        // list, leaves it to the name; what it says it takes in still counts.
        let unsaid = json!({"data": [
            {"id": "a/embed-small", "supported_parameters": ["tools"]},
            {"id": "a/chat", "supported_parameters": ["tools"]},
            {"id": "a/blank", "architecture": {"output_modalities": []}, "supported_parameters": ["tools"]},
            {"id": "a/hears", "architecture": {"input_modalities": ["audio"]}, "supported_parameters": ["tools"]},
        ]});
        assert_eq!(
            ids(ProviderKind::Openrouter, &unsaid),
            ["a/chat", "a/blank"]
        );
    }

    #[test]
    fn anthropic_and_other_servers_offer_every_model_once_in_order() {
        let listing = json!({"data": [
            {"id": "claude-new", "created_at": "2026-09-01T00:00:00Z"},
            {"id": "claude-old", "created_at": "2025-01-01T00:00:00Z"},
        ]});
        assert_eq!(
            ids(ProviderKind::Anthropic, &listing),
            ["claude-new", "claude-old"]
        );
        let ollama = json!({"data": [
            {"id": "gemma4:12b"}, {"id": "nomic-embed-text"}, {"id": "qwen3:8b"},
            {"id": "gemma4:12b"}, {"id": " "}, {"id": "two\nlines"},
        ]});
        assert_eq!(
            ids(ProviderKind::Compatible, &ollama),
            ["gemma4:12b", "qwen3:8b"]
        );
        let unlisted = offered(ProviderKind::Compatible, None, &json!({"models": []}));
        assert!(unlisted.is_empty(), "{unlisted:?}");
    }

    #[test]
    fn the_gemini_api_offers_its_chat_models_by_the_ids_its_requests_take() {
        // Each id after `models/`, as Google's own cookbook printed its list
        // (google-gemini/cookbook, 2025-02-25), and nothing said of what a model does.
        let model = |id: &str| json!({"id": id, "object": "model", "owned_by": "google"});
        let listing = json!({"object": "list", "data": [
            model("models/gemini-4-hydrogen"),
            // Video, answers from passages, images, a Nano Banana, the live API alone, and
            // embeddings: none chats.
            model("models/veo-3.1-generate-preview"),
            model("models/aqa"),
            model("models/imagen-4.0-generate-001"),
            model("models/gemini-nano-banana-2.1"),
            model("models/gemini-2.5-flash-live-preview"),
            model("models/gemini-embedding-001"),
            model("gemini-4-neon"),
            model("models/gemini-4-neon"),
        ]});
        let at = |url, listing: &Value| -> Vec<String> {
            let offered = offered(ProviderKind::Compatible, Some(url), listing);
            offered.into_iter().map(|model| model.id).collect()
        };
        let gemini = "https://generativelanguage.googleapis.com/v1beta/openai";
        let bare = at(gemini, &listing);
        assert_eq!(bare, ["gemini-4-hydrogen", "gemini-4-neon"], "each once");
        // Another server's id is its own, whatever it starts with.
        let vllm = json!({"data": [{"id": "models/llama-4"}]});
        assert_eq!(at("http://localhost:8000/v1", &vllm), ["models/llama-4"]);
    }

    #[test]
    fn an_account_offers_at_most_a_thousand_models() {
        let many: Vec<Value> = (0..1_500).map(|n| json!({"id": format!("m{n}")})).collect();
        let listing = json!({ "data": many });
        assert_eq!(
            offered(ProviderKind::Compatible, None, &listing).len(),
            MOST
        );
    }
}
