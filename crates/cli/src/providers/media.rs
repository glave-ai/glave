//! Which models serve glave's media tools (`specs/gateway.md`, "Media tools"): each quality tier
//! its own model and settings, through its maker's own API where the server holds an account of
//! its own there that lists the model (OpenAI's, for GPT Image), then through OpenRouter's image
//! API, by the first OpenRouter account the lineup reads (the server's own, else the person's).
//! A tier whose model OpenAI doesn't make has one of OpenAI's standing in for it, after every
//! other. A tool with none of them is not offered.

use std::sync::Arc;

use glave_config::policy::{Constraints, Source, check_model};
use glave_event::{Catalog, CatalogProvider};
use glave_gateway::{PriceList, Target, Tier};
use glave_ports::{Purpose, Quality};
use serde_json::{Map, Value};

use super::describe::service_name;

/// One tier as the server's settings give it by default: its model at OpenRouter, what it is
/// sent there beside each call, whether it makes a transparent background, the most tokens of
/// images it gives out, and the shape it is asked for an edit that asks none; and its model at
/// OpenAI's own API.
struct Default {
    quality: Quality,
    model: &'static str,
    setting: (&'static str, &'static str),
    transparent: bool,
    output_tokens: u32,
    edit_aspect_ratio: Option<&'static str>,
    openai: AtOpenAi,
}

/// A tier's model at OpenAI's own Images API, sent only what OpenAI's API reference lists for
/// it, which wins where OpenAI's image guide says more, until a real call shows otherwise
/// (`specs/gateway.md`, "Media tools").
struct AtOpenAi {
    model: &'static str,
    /// The quality it is asked for: the tier's, at most the highest the reference lists for it.
    quality: &'static str,
    /// Whether the reference lists a transparent background for it.
    transparent: bool,
    /// The most tokens of images it gives out at that quality, as a tier's own.
    output_tokens: u32,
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

/// The image tiers, as the owner's design of 2026-11-12 maps them: Google's for trying ideas,
/// OpenAI's for the rest, and OpenAI's cheapest, GPT Image 1 Mini at `low`, standing in for
/// Google's ($2 a million tokens of text in, $2.50 of images in, $8 of images out, beside $5,
/// $8 and $30 for the rest: OpenAI's pricing page, read 2026-11-29). Their most output tokens,
/// what a call's hold counts, from the providers' own pages (2026-11-12): Nano Banana 2.1 makes
/// a 1K image in 1,120 tokens and bills its thinking too, at a quarter of the image rate, so
/// 4,096 at the image rate leaves room for about 11,900 of thinking; GPT Image at quality high
/// makes a standard size in at most 6,240 tokens, and at low in at most 408; at max, nothing is
/// documented, and its largest image, 8,294,400 pixels, is 32,906 tokens at high's rate, so
/// twice that. OpenAI's API reference lists `low` to `high` for GPT Image 2.6 and 1 Mini, and a
/// transparent background for neither (2026-11-29).
const IMAGES: [Default; 3] = [
    Default {
        quality: Quality::Low,
        model: "google/gemini-nano-banana-2.1",
        setting: ("resolution", "1K"),
        transparent: false,
        output_tokens: 4_096,
        edit_aspect_ratio: None,
        openai: AtOpenAi {
            model: "gpt-image-1-mini",
            quality: "low",
            transparent: false,
            output_tokens: 1_024,
            place: Place::StandIn,
        },
    },
    Default {
        quality: Quality::Medium,
        model: "openai/gpt-image-2.6-flare",
        setting: ("quality", "high"),
        transparent: true,
        output_tokens: 8_192,
        edit_aspect_ratio: Some("auto"),
        openai: AtOpenAi {
            model: "gpt-image-2.6-flare",
            quality: "high",
            transparent: false,
            output_tokens: 8_192,
            place: Place::Maker,
        },
    },
    Default {
        quality: Quality::High,
        model: "openai/gpt-image-2.6-sunburst",
        setting: ("quality", "max"),
        transparent: true,
        output_tokens: 65_536,
        edit_aspect_ratio: Some("auto"),
        openai: AtOpenAi {
            model: "gpt-image-2.6-sunburst",
            quality: "high",
            transparent: false,
            output_tokens: 8_192,
            place: Place::Maker,
        },
    },
];

/// A target serving one of the image tiers, and where it comes among the tier's.
pub(super) struct Serving {
    quality: Quality,
    place: Place,
    target: Target,
}

/// `target` serving the tier of `quality` in `place`, sent `setting` beside each call, making a
/// transparent background or not, at most `output_tokens` of images, asked `edit_aspect_ratio`
/// for an edit that asks none.
fn serving(
    (quality, place): (Quality, Place),
    target: Target,
    (key, value): (&str, &str),
    (transparent, output_tokens): (bool, u32),
    edit_aspect_ratio: Option<&str>,
) -> Serving {
    let tier = Tier {
        quality,
        settings: Map::from_iter([(key.to_owned(), Value::from(value))]),
        transparent,
        output_tokens,
        edit_aspect_ratio: edit_aspect_ratio.map(str::to_owned),
    };
    let target = target.in_tier(tier);
    Serving {
        quality,
        place,
        target,
    }
}

/// The image models the tiers name at OpenRouter, which a router's catalog reads with their
/// prices.
pub(super) fn models() -> [&'static str; 3] {
    IMAGES.map(|tier| tier.model)
}

/// The image models the tiers name at OpenAI's own API, which its catalog keeps where its list
/// of models lists them.
pub(super) fn openai_models() -> [&'static str; 3] {
    IMAGES.map(|tier| tier.openai.model)
}

/// The tiers through the OpenRouter account reached by `handle`, as its `catalog`'s image models
/// describe them where it lists them (their price, who serves them).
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
        let can = (tier.transparent, tier.output_tokens);
        let place = (tier.quality, Place::Router);
        serving(place, target, tier.setting, can, tier.edit_aspect_ratio)
    };
    IMAGES.iter().map(tier).collect()
}

/// The tiers whose model at OpenAI's own API its `catalog` lists, through the server's own
/// account there reached by `handle`, priced at `prices`.
pub(super) fn at_openai(
    handle: &Arc<dyn glave_gateway::Model>,
    catalog: Option<&Catalog>,
    prices: &PriceList,
) -> Vec<Serving> {
    let listed = |model: &str| catalog.is_some_and(|c| c.images.iter().any(|m| m.id == model));
    let tier = |tier: &Default| {
        let at = &tier.openai;
        if !listed(at.model) {
            return None;
        }
        let target = Target::new(Arc::clone(handle), "openai", at.model);
        let target = prices.priced(target.at_service(service_name("openai")));
        let can = (at.transparent, at.output_tokens);
        let setting = ("quality", at.quality);
        Some(serving(
            (tier.quality, at.place),
            target,
            setting,
            can,
            Some("auto"),
        ))
    };
    IMAGES.iter().filter_map(tier).collect()
}

/// The media tools' routes: each image tool's the tiers `serving` serves, those the policy
/// allows, lowest first, each tier's in their places.
pub(super) fn routes(
    serving: impl IntoIterator<Item = Serving>,
    constraints: &Constraints,
) -> Vec<(Purpose, Vec<Target>)> {
    let allowed =
        |each: &Serving| check_model(&each.target.name, &Source::Default, constraints).is_ok();
    let mut tiers: Vec<Serving> = serving.into_iter().filter(allowed).collect();
    tiers.sort_by_key(|each| (each.quality, each.place));
    let tiers: Vec<Target> = tiers.into_iter().map(|each| each.target).collect();
    if tiers.is_empty() {
        return Vec::new();
    }
    [Purpose::ImageGenerate, Purpose::ImageEdit]
        .into_iter()
        .map(|purpose| (purpose, tiers.clone()))
        .collect()
}

#[cfg(test)]
mod tests;
