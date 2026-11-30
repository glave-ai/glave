//! The Gemini API's OpenAI-compatible Images API, for glave's image tools at Google itself
//! (`specs/gateway.md`, "Prices"): `POST {base}/images/generations`, which makes an image from a
//! prompt alone, so a call that sends images in, or asks for a transparent background, is
//! refused rather than sent past what it would silently drop. It takes OpenRouter's fields for
//! the rest: `model`, `prompt`, `n`, and the shape as `aspect_ratio`, beside `response_format`.
//! The docs list `aspect_ratio` among the `extra_body` options and their REST example sends that
//! object as it is, while the OpenAI SDKs merge it into the body, so it goes both ways, and the
//! field that doesn't hold is ignored unsaid. Its answer is each image in base64, and says
//! nothing of what the call used. (Google's OpenAI compatibility docs, read 2026-11-30:
//! <https://aistudio.google.com/docs/openai>, "Generate an image" and its `extra_body` options.)

use glave_ports::auth::not_encoded;
use glave_ports::{Failure, MediaAsk, ModelRequest, ProviderError};
use serde::Serialize;

use super::{ImagesRequest, images_request};

/// The service glave names the Gemini API by: its host.
pub const GEMINI: &str = "generativelanguage.googleapis.com";

/// The request, as the Gemini API's `images/generations` takes it.
#[derive(Debug, Serialize)]
struct GeminiRequest<'a> {
    #[serde(flatten)]
    request: ImagesRequest<'a>,
    /// Each image in base64, as glave reads it, never a link to fetch.
    response_format: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    extra_body: Option<Extra<'a>>,
}

/// The Gemini options the docs list in `extra_body`, as their REST example sends them.
#[derive(Debug, Serialize)]
struct Extra<'a> {
    aspect_ratio: &'a str,
}

/// Where `request`, `ask` beside it, goes under `base`, and its body; refused for one that sends
/// images in or asks for a transparent background, which the endpoint doesn't take.
pub(super) fn request(
    base: &str,
    request: &ModelRequest,
    ask: &MediaAsk,
) -> Result<(String, Vec<u8>), ProviderError> {
    let request = images_request(request, ask)?;
    if request.sends_images() || ask.transparent {
        return Err(ProviderError::Unserved {
            failure: Failure::Rejected,
            reason: "Google's image models make an image from words alone here, with no \
                     images sent in and no transparent background"
                .to_owned(),
        });
    }
    let extra_body = (ask.aspect_ratio.as_deref()).map(|aspect_ratio| Extra { aspect_ratio });
    let sent = GeminiRequest {
        request,
        response_format: "b64_json",
        extra_body,
    };
    let body = serde_json::to_vec(&sent).map_err(|e| not_encoded(&e))?;
    Ok((format!("{base}/images/generations"), body))
}
