//! OpenAI's own Images API, for glave's image tools at OpenAI itself (`specs/gateway.md`,
//! "Prices"): `POST {base}/images/generations` for an image from a prompt alone, and `POST
//! {base}/images/edits` for one that sends images in (an edit's image, then its references),
//! each a `data:` URL in `images`, as its JSON body takes them; the shape asked for as a
//! `size`, a transparent background as a PNG, what the server's settings add for the model (its
//! `quality`), and the person the call works for as `safety_identifier`. Its answer says what
//! the call read, images apart from text, and what it made, and no cost: the gateway prices it
//! from glave's list. (OpenAI's API reference, read 2026-11-29:
//! <https://developers.openai.com/api/reference/resources/images/methods/generate>,
//! <https://developers.openai.com/api/reference/resources/images/methods/edit>.)

use glave_event::{Cost, TokenCounts, Usage};
use glave_ports::auth::not_encoded;
use glave_ports::{EndUser, Failure, MediaAsk, ModelRequest, ProviderError};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use super::prompt_and_images;

/// The size asked for each shape the image tools take, `auto` leaving an edit its image's own:
/// for a model the API reference says takes any `WIDTHxHEIGHT` whose sides are multiples of 16
/// ([`any_size`]), OpenAI's own sizes for a square and for 3:2 either way, else 1536 pixels on the
/// long side, as theirs, the short side the nearest multiple of 16; for any other, the nearest of
/// the standard sizes every GPT Image takes, 1024x1024, 1536x1024 and 1024x1536.
const SIZES: [(&str, &str, &str); 9] = [
    ("auto", "auto", "auto"),
    ("1:1", "1024x1024", "1024x1024"),
    ("3:2", "1536x1024", "1536x1024"),
    ("2:3", "1024x1536", "1024x1536"),
    ("4:3", "1536x1152", "1536x1024"),
    ("3:4", "1152x1536", "1024x1536"),
    ("16:9", "1536x864", "1536x1024"),
    ("9:16", "864x1536", "1024x1536"),
    ("21:9", "1536x656", "1536x1024"),
];

/// Whether OpenAI's API reference says `model` takes a size of any width and height: GPT Image
/// 2 and 2.5, their snapshots too. Where the reference and the image guide disagree (the guide
/// says GPT Image 2.6 does too), the reference wins, until a real call shows otherwise
/// (`specs/gateway.md`, "Media tools").
fn any_size(model: &str) -> bool {
    model == "gpt-image-2"
        || model.starts_with("gpt-image-2-")
        || model.starts_with("gpt-image-2.5-")
}

/// The request, as the Images API takes it, for an image made or edited: one at a time.
#[derive(Debug, Serialize)]
struct OwnRequest<'a> {
    model: &'a str,
    prompt: String,
    n: u8,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    images: Vec<SentImage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    background: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_format: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    safety_identifier: Option<&'a str>,
    /// What the server's settings add for the model, as the API names it.
    #[serde(flatten)]
    settings: &'a Map<String, Value>,
}

/// An image sent in, as a `data:` URL.
#[derive(Debug, Serialize)]
struct SentImage {
    image_url: String,
}

/// What the Images API says a call used: the tokens it read, of them the images', and the
/// tokens it made.
#[derive(Debug, Deserialize)]
struct OwnUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    input_tokens_details: Option<InputDetails>,
}

#[derive(Debug, Default, Deserialize)]
struct InputDetails {
    #[serde(default)]
    image_tokens: u64,
}

/// Where `request`, `ask` beside it, goes under `base`, and its body: the edits endpoint when
/// it sends images in, else the generations endpoint.
pub(super) fn request(
    base: &str,
    request: &ModelRequest,
    ask: &MediaAsk,
) -> Result<(String, Vec<u8>), ProviderError> {
    let sent = own_request(request, ask)?;
    let endpoint = if sent.images.is_empty() {
        "generations"
    } else {
        "edits"
    };
    let body = serde_json::to_vec(&sent).map_err(|e| not_encoded(&e))?;
    Ok((format!("{base}/images/{endpoint}"), body))
}

/// `request` as the Images API takes it: the text of its message as the prompt, and its images
/// sent in, in order.
fn own_request<'a>(
    request: &'a ModelRequest,
    ask: &'a MediaAsk,
) -> Result<OwnRequest<'a>, ProviderError> {
    let (prompt, images) = prompt_and_images(request)?;
    let images = images.into_iter().map(|file| SentImage {
        image_url: file.data_url(),
    });
    Ok(OwnRequest {
        model: &request.model,
        prompt,
        n: 1,
        images: images.collect(),
        size: (ask.aspect_ratio.as_deref())
            .map(|ratio| size(&request.model, ratio))
            .transpose()?,
        background: ask.transparent.then_some("transparent"),
        output_format: ask.transparent.then_some("png"),
        safety_identifier: request.end_user.as_ref().map(EndUser::as_str),
        settings: &ask.settings,
    })
}

/// The size the Images API is asked for an image of shape `ratio` from `model`; refused for a
/// shape the image tools don't take.
fn size(model: &str, ratio: &str) -> Result<&'static str, ProviderError> {
    let found = SIZES.iter().find(|(shape, _, _)| *shape == ratio);
    let any = any_size(model);
    found
        .map(|(_, custom, standard)| if any { *custom } else { *standard })
        .ok_or_else(|| ProviderError::Unserved {
            failure: Failure::Rejected,
            reason: format!("OpenAI's image models make no image of shape {ratio}"),
        })
}

/// What the answer's `raw` usage says the call read, and of it the images sent in, and made;
/// no cost, which the Images API doesn't say. An answer that says none used nothing it knows of,
/// so its counts are estimated, as a model call's are.
pub(super) fn usage(raw: Option<&RawValue>) -> Result<(Usage, Option<Cost>, u64), ProviderError> {
    let invalid = |e: String| ProviderError::Protocol(format!("unreadable usage: {e}"));
    let Some(raw) = raw else {
        let usage = Usage::new(TokenCounts::default(), true, None);
        return Ok((usage.map_err(|e| invalid(e.to_string()))?, None, 0));
    };
    let wire: OwnUsage = serde_json::from_str(raw.get()).map_err(|e| invalid(e.to_string()))?;
    let counts = TokenCounts {
        input: wire.input_tokens,
        output: wire.output_tokens,
        ..TokenCounts::default()
    };
    let details = wire.input_tokens_details.unwrap_or_default();
    let images = details.image_tokens.min(wire.input_tokens);
    let usage = Usage::new(counts, false, serde_json::from_str(raw.get()).ok());
    Ok((usage.map_err(|e| invalid(e.to_string()))?, None, images))
}

/// The media type of an image the answer says is in `format`, of those GPT Image makes.
pub(super) fn media_type(format: &str) -> Option<String> {
    matches!(format, "png" | "webp" | "jpeg" | "gif").then(|| format!("image/{format}"))
}
