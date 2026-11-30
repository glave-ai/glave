//! Which models serve glave's media tools (`specs/gateway.md`, "Media tools"): each quality tier
//! its own model and settings, through its maker's own API where the server holds an account of
//! its own there that lists the model (Google's for Nano Banana, OpenAI's for GPT Image), then
//! through OpenRouter's image API, by the first OpenRouter account the lineup reads (the server's
//! own, else the person's). A tier whose model OpenAI doesn't make has one of OpenAI's standing
//! in for it, after every other. A tool with none of them is not offered, nor editing with none
//! that takes images in.

use std::sync::Arc;

use glave_config::policy::{Constraints, Source, check_model};
use glave_event::{Catalog, CatalogProvider};
use glave_gateway::{PriceList, Target, Tier};
use glave_ports::{Purpose, Quality};
use serde_json::{Map, Value};

use super::describe::service_name;

/// OpenAI's own API, as receipts and glave's price list name it.
const OPENAI: &str = "openai";

/// The Gemini API, as receipts and glave's price list name it (`services.rs`).
const GOOGLE: &str = "generativelanguage.googleapis.com";

/// One tier as the server's settings give it by default: its model at OpenRouter, what it is
/// sent there beside each call, whether it makes a transparent background, the most tokens of
/// images it gives out, and the shape it is asked for an edit that asks none; and its models at
/// the makers' own APIs.
struct Default {
    quality: Quality,
    model: &'static str,
    setting: (&'static str, &'static str),
    transparent: bool,
    output_tokens: u32,
    edit_aspect_ratio: Option<&'static str>,
    makers: &'static [AtMaker],
}

/// A tier's model at a maker's own API, sent only what that API's reference lists for it, which
/// wins where the maker's guide says more, until a real call shows otherwise (`specs/gateway.md`,
/// "Media tools").
struct AtMaker {
    /// The maker's API, as receipts and glave's price list name it.
    service: &'static str,
    model: &'static str,
    /// What it is sent beside each call, as the API names it: at OpenAI, the quality it is asked
    /// for, the tier's, at most the highest the reference lists for it.
    setting: Option<(&'static str, &'static str)>,
    /// Whether the reference lists a transparent background for it.
    transparent: bool,
    /// Whether it takes images sent in, an edit's image and references: then asked `auto` for
    /// the shape of an edit that asks none, as GPT Image keeps the image's own.
    takes_images: bool,
    /// The most tokens of images it gives out at that quality, as a tier's own.
    output_tokens: u32,
    /// The tokens each image it makes counts, where its answer counts none, as the maker's page
    /// says: what such an answer is priced at, by the list's price for images out.
    image_tokens: Option<u32>,
    /// Where it comes among its tier's targets.
    place: Place,
}

/// Where a target comes among its tier's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    /// The tier's own model, at its maker's own API.
    Maker,
    /// The tier's own model, through a router.
    Router,
    /// Another model, standing in for the tier's, after every other.
    StandIn,
}

/// GPT Image at OpenAI's own API, as a tier's model or standing in, asked `quality` and holding
/// `output_tokens`. OpenAI's API reference lists `low` to `high` for GPT Image 2.6 and 1 Mini,
/// and a transparent background for neither (2026-11-29).
const fn gpt_image(
    model: &'static str,
    quality: &'static str,
    output_tokens: u32,
    place: Place,
) -> AtMaker {
    AtMaker {
        service: OPENAI,
        model,
        setting: Some(("quality", quality)),
        transparent: false,
        takes_images: true,
        output_tokens,
        image_tokens: None,
        place,
    }
}

/// The image tiers, as the owner's design of 2026-11-12 maps them: Google's for trying ideas,
/// OpenAI's for the rest, and OpenAI's cheapest, GPT Image 1 Mini at `low`, standing in for
/// Google's ($2 a million tokens of text in, $2.50 of images in, $8 of images out, beside $5,
/// $8 and $30 for the rest: OpenAI's pricing page, read 2026-11-29). At Google's own API, the
/// Gemini API's `images/generations`, Nano Banana takes a prompt alone and nothing else glave
/// sends, its size its own default, 1K (Google's OpenAI compatibility docs, read 2026-11-30),
/// and its answer counts no tokens, so each image is priced at the 1,120 a 1K image counts
/// ($0.0336 at $30 a million, Google's pricing page, read 2026-11-30). Their most output tokens, what a call's hold counts, from the providers' own pages
/// (2026-11-12): Nano Banana 2.1 makes a 1K image in 1,120 tokens and bills its thinking too, at
/// a quarter of the image rate, so 4,096 at the image rate leaves room for about 11,900 of
/// thinking; GPT Image at quality high makes a standard size in at most 6,240 tokens, and at low
/// in at most 408; at max, nothing is documented, and its largest image, 8,294,400 pixels, is
/// 32,906 tokens at high's rate, so twice that.
const IMAGES: [Default; 3] = [
    Default {
        quality: Quality::Low,
        model: "google/gemini-nano-banana-2.1",
        setting: ("resolution", "1K"),
        transparent: false,
        output_tokens: 4_096,
        edit_aspect_ratio: None,
        makers: &[
            AtMaker {
                service: GOOGLE,
                model: "gemini-nano-banana-2.1",
                setting: None,
                transparent: false,
                takes_images: false,
                output_tokens: 4_096,
                image_tokens: Some(1_120),
                place: Place::Maker,
            },
            gpt_image("gpt-image-1-mini", "low", 1_024, Place::StandIn),
        ],
    },
    Default {
        quality: Quality::Medium,
        model: "openai/gpt-image-2.6-flare",
        setting: ("quality", "high"),
        transparent: true,
        output_tokens: 8_192,
        edit_aspect_ratio: Some("auto"),
        makers: &[gpt_image(
            "gpt-image-2.6-flare",
            "high",
            8_192,
            Place::Maker,
        )],
    },
    Default {
        quality: Quality::High,
        model: "openai/gpt-image-2.6-sunburst",
        setting: ("quality", "max"),
        transparent: true,
        output_tokens: 65_536,
        edit_aspect_ratio: Some("auto"),
        makers: &[gpt_image(
            "gpt-image-2.6-sunburst",
            "high",
            8_192,
            Place::Maker,
        )],
    },
];

/// A target serving one of the image tiers, where it comes among the tier's, and whether it
/// takes images sent in, so edits it can't make never go to it.
pub(super) struct Serving {
    quality: Quality,
    place: Place,
    takes_images: bool,
    target: Target,
}

/// `target` serving `tier` in `place`.
fn serving(place: Place, target: Target, tier: Tier) -> Serving {
    Serving {
        quality: tier.quality,
        place,
        takes_images: tier.takes_images,
        target: target.in_tier(tier),
    }
}

/// What a target is sent beside each call, `setting` as its service names it, if any.
fn settings(setting: Option<(&str, &str)>) -> Map<String, Value> {
    let each = |(key, value): (&str, &str)| (key.to_owned(), Value::from(value));
    setting.into_iter().map(each).collect()
}

/// The image models the tiers name at OpenRouter, which a router's catalog reads with their
/// prices.
pub(super) fn models() -> [&'static str; 3] {
    IMAGES.map(|tier| tier.model)
}

/// The image models the tiers name at the maker `service`'s own API, which its catalog keeps
/// where its list of models lists them: none at a service that is no maker of theirs.
pub(super) fn made_at(service: &str) -> Vec<&'static str> {
    (IMAGES.iter().flat_map(|tier| tier.makers))
        .filter(|at| at.service == service)
        .map(|at| at.model)
        .collect()
}

/// The tiers through the OpenRouter account reached by `handle`, as its `catalog`'s image models
/// describe them where it lists them (their price, who serves them); each takes images sent in.
pub(super) fn at_openrouter(
    handle: &Arc<dyn glave_gateway::Model>,
    catalog: Option<&Catalog>,
    providers: &Arc<[CatalogProvider]>,
) -> Vec<Serving> {
    let tier = |tier: &Default| {
        let card = catalog.and_then(|catalog| {
            let card = catalog.images.iter().find(|card| card.id == tier.model)?;
            Some((card, catalog))
        });
        let at = ("openrouter", tier.model);
        let target = super::lineup::described_at(handle, at, card, providers);
        let serves = Tier {
            quality: tier.quality,
            settings: settings(Some(tier.setting)),
            transparent: tier.transparent,
            takes_images: true,
            output_tokens: tier.output_tokens,
            // OpenRouter says what each answer cost.
            image_tokens: None,
            edit_aspect_ratio: tier.edit_aspect_ratio.map(str::to_owned),
        };
        serving(Place::Router, target, serves)
    };
    IMAGES.iter().map(tier).collect()
}

/// The tiers whose model at the maker `service`'s own API its `catalog` lists, through the
/// server's own account there reached by `handle`, priced at `prices`.
pub(super) fn at_maker(
    handle: &Arc<dyn glave_gateway::Model>,
    service: &str,
    catalog: Option<&Catalog>,
    prices: &PriceList,
) -> Vec<Serving> {
    let listed = |model: &str| catalog.is_some_and(|c| c.images.iter().any(|m| m.id == model));
    let serve = |(tier, at): (&Default, &AtMaker)| {
        let target = Target::new(Arc::clone(handle), at.service, at.model);
        let target = prices.priced(target.at_service(service_name(at.service)));
        let serves = Tier {
            quality: tier.quality,
            settings: settings(at.setting),
            transparent: at.transparent,
            takes_images: at.takes_images,
            output_tokens: at.output_tokens,
            image_tokens: at.image_tokens,
            edit_aspect_ratio: at.takes_images.then(|| "auto".to_owned()),
        };
        serving(at.place, target, serves)
    };
    (IMAGES.iter())
        .flat_map(|tier| tier.makers.iter().map(move |at| (tier, at)))
        .filter(|(_, at)| at.service == service && listed(at.model))
        .map(serve)
        .collect()
}

/// The media tools' routes: each image tool's the tiers `serving` serves, those the policy
/// allows, lowest first, each tier's in their places; an edit's only those that take images in.
pub(super) fn routes(
    serving: impl IntoIterator<Item = Serving>,
    constraints: &Constraints,
) -> Vec<(Purpose, Vec<Target>)> {
    let allowed =
        |each: &Serving| check_model(&each.target.name, &Source::Default, constraints).is_ok();
    let mut tiers: Vec<Serving> = serving.into_iter().filter(allowed).collect();
    tiers.sort_by_key(|each| (each.quality, each.place));
    let editing = tiers.iter().filter(|each| each.takes_images);
    let editing: Vec<Target> = editing.map(|each| each.target.clone()).collect();
    let making: Vec<Target> = tiers.into_iter().map(|each| each.target).collect();
    [
        (Purpose::ImageGenerate, making),
        (Purpose::ImageEdit, editing),
    ]
    .into_iter()
    .filter(|(_, targets)| !targets.is_empty())
    .collect()
}

#[cfg(test)]
mod tests;
