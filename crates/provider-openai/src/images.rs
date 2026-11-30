//! OpenRouter's image API, for glave's image tools (`specs/gateway.md`, "Media tools"): one
//! request (`POST {base}/images`) with the prompt, the images the call names as references,
//! the shape asked for, a transparent background as a PNG when asked, what the server's
//! settings add for the model (its `quality`, its `resolution`) and, at OpenRouter, the
//! providers the person's filters leave; one JSON
//! answer with each image in base64 and what it cost. No standard covers making images, and
//! the image models glave defaults to are served by nothing else at OpenRouter. At OpenAI
//! itself, its own Images API instead (`openai.rs`); at the Gemini API, its OpenAI-compatible
//! one, which takes a prompt alone (`gemini.rs`).

use glave_event::{ModelRef, Part, StopReason};
use glave_ports::auth::{not_encoded, not_json};
use glave_ports::{
    Completion, Failure, InlineFile, Made, MadeFile, MediaAsk, Message, ModelRequest,
    ProviderError, Route,
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use crate::assemble::usage_and_cost;
use crate::client::OpenAiCompatible;
use crate::wire::sort_name;

mod gemini;
mod openai;

pub use gemini::GEMINI;

/// The largest answer read: a few images of several megapixels, in base64.
const MOST_ANSWER: usize = 128 << 20;

/// The request, as OpenRouter's image API takes it, and the Gemini API's but for images sent
/// in: one image at a time.
#[derive(Debug, Serialize)]
pub(crate) struct ImagesRequest<'a> {
    model: &'a str,
    prompt: String,
    n: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    aspect_ratio: Option<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    input_references: Vec<Reference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    background: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_format: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<Providers<'a>>,
    /// What the server's settings add for the model, as the API names it.
    #[serde(flatten)]
    settings: &'a Map<String, Value>,
}

/// An image the call draws on, as a `data:` URL.
#[derive(Debug, Serialize)]
struct Reference {
    #[serde(rename = "type")]
    kind: &'static str,
    image_url: Url,
}

#[derive(Debug, Serialize)]
struct Url {
    url: String,
}

/// The providers it may go to: the filters the image API takes.
#[derive(Debug, Serialize)]
struct Providers<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    only: Option<&'a [String]>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    ignore: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    sort: Option<&'static str>,
}

/// The answer: each image made, and the call's usage with what it cost.
#[derive(Debug, Deserialize)]
struct ImagesAnswer {
    #[serde(default)]
    data: Vec<Image>,
    #[serde(default)]
    usage: Option<Box<RawValue>>,
    /// What every image is, where the answer says it of them all (OpenAI's `png`).
    #[serde(default)]
    output_format: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Image {
    b64_json: String,
    #[serde(default)]
    media_type: Option<String>,
}

impl OpenAiCompatible {
    /// Makes the image `request` asks, `ask` beside it, through the image API: OpenAI's own
    /// at OpenAI, the Gemini API's at Google, else OpenRouter's.
    pub(crate) async fn images(
        &self,
        request: &ModelRequest,
        ask: &MediaAsk,
    ) -> Result<Made, ProviderError> {
        // A maker's own answer says what the call used as OpenAI's Images API does, if at all,
        // and no cost.
        let own = self.provider == "openai" || self.provider == GEMINI;
        let (url, body) = match self.provider.as_str() {
            "openai" => openai::request(&self.base, request, ask)?,
            GEMINI => gemini::request(&self.base, request, ask)?,
            _ => {
                let body = serde_json::to_vec(&images_request(request, ask)?);
                let body = body.map_err(|e| not_encoded(&e))?;
                (format!("{}/images", self.base), body)
            }
        };
        let response = self.post(&url, body).await?;
        let answer = self.whole(response, &url, MOST_ANSWER).await?;
        let answer: ImagesAnswer =
            serde_json::from_slice(&answer).map_err(|e| not_json(&url, &e))?;
        // An answer with no image is still billed as it says: its files are none.
        let used = answer.usage.as_deref();
        let (usage, cost, images_in) = if own {
            openai::usage(used)?
        } else {
            let (usage, cost) = usage_and_cost(used, false, &self.provider)?;
            (usage, cost, 0)
        };
        let all = answer.output_format.as_deref().and_then(openai::media_type);
        let files = answer
            .data
            .into_iter()
            .map(|image| MadeFile {
                media_type: image.media_type.or_else(|| all.clone()),
                data: image.b64_json,
            })
            .collect();
        let completion = Completion {
            model: ModelRef {
                provider: self.provider.clone(),
                name: request.model.clone(),
            },
            response_id: None,
            parts: Vec::new(),
            tool_calls: Vec::new(),
            stop: StopReason::EndTurn,
            provider_stop: None,
            usage,
            cost,
            served: None,
            upstream: None,
        };
        Ok(Made {
            files,
            completion,
            images_in,
        })
    }
}

/// `request` as the image API takes it: the text of its message as the prompt, and its images
/// as references, in order. Filters it can't be told (precision, price, keeping nothing) are
/// refused, so a call never goes out past them.
pub(crate) fn images_request<'a>(
    request: &'a ModelRequest,
    ask: &'a MediaAsk,
) -> Result<ImagesRequest<'a>, ProviderError> {
    let (prompt, images) = prompt_and_images(request)?;
    let input_references = images.into_iter().map(reference).collect();
    Ok(ImagesRequest {
        model: &request.model,
        prompt,
        n: 1,
        aspect_ratio: ask.aspect_ratio.as_deref(),
        input_references,
        background: ask.transparent.then_some("transparent"),
        output_format: ask.transparent.then_some("png"),
        provider: request.route.as_ref().map(providers).transpose()?,
        settings: &ask.settings,
    })
}

impl ImagesRequest<'_> {
    /// Whether it sends images in: an edit's image, references.
    fn sends_images(&self) -> bool {
        !self.input_references.is_empty()
    }
}

/// The parts of a person's message; none of anything else.
fn parts(message: &Message) -> &[Part] {
    match message {
        Message::User { parts } => parts,
        Message::Assistant { .. } | Message::Tool { .. } => &[],
    }
}

/// The text of `request`'s message, its prompt, and the images it sends in, in order: an
/// edit's image, then its references.
fn prompt_and_images(request: &ModelRequest) -> Result<(String, Vec<&InlineFile>), ProviderError> {
    let mut prompt = String::new();
    let mut images = Vec::new();
    for part in request.messages.iter().flat_map(parts) {
        match part {
            Part::Text { text } => prompt.push_str(text),
            Part::File { .. } => {
                let Some(file) = request.inline(part) else {
                    return Err(ProviderError::Unserved {
                        failure: Failure::Rejected,
                        reason: "an image the call names was not sent with it".to_owned(),
                    });
                };
                images.push(file);
            }
            Part::Reasoning { .. } => {}
        }
    }
    Ok((prompt, images))
}

fn reference(file: &InlineFile) -> Reference {
    Reference {
        kind: "image_url",
        image_url: Url {
            url: file.data_url(),
        },
    }
}

/// What `route` asks of the providers, as the image API takes it.
fn providers(route: &Route) -> Result<Providers<'_>, ProviderError> {
    if route.zdr || !route.quantizations.is_empty() || route.max_price.is_some() {
        return Err(ProviderError::Unserved {
            failure: Failure::Rejected,
            reason: "OpenRouter's image models can't be held to filters on precision, price or \
                     what providers keep: loosen them to make images"
                .to_owned(),
        });
    }
    Ok(Providers {
        only: route.only.as_deref(),
        ignore: &route.ignore,
        sort: route.sort.map(sort_name),
    })
}

#[cfg(test)]
mod tests;
