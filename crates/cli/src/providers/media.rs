//! Which models serve glave's media tools (`specs/gateway.md`, "Media tools"): each quality tier
//! its own model and settings, through its maker's own API where the server holds an account of
//! its own there (OpenAI's, for GPT Image), else through OpenRouter's image API, by the first
//! OpenRouter account the lineup reads (the server's own, else the person's). A tool with
//! neither is not offered.

use std::sync::Arc;

use glave_config::policy::{Constraints, Source, check_model};
use glave_event::{Catalog, CatalogProvider};
use glave_gateway::{PriceList, Target, Tier};
use glave_ports::{Purpose, Quality};
use serde_json::{Map, Value};

use super::describe::service_name;

/// One tier as the server's settings give it by default: its model, at OpenRouter and at
/// OpenAI's own API where OpenAI makes it, what it is sent beside each call, whether it makes a
/// transparent background, the most tokens of images it gives out, and the shape it is asked
/// for an edit that asks none.
struct Default {
    quality: Quality,
    model: &'static str,
    openai: Option<&'static str>,
    setting: (&'static str, &'static str),
    transparent: bool,
    output_tokens: u32,
    edit_aspect_ratio: Option<&'static str>,
}

/// The image tiers, as the owner's design of 2026-11-12 maps them: Google's for trying ideas,
/// OpenAI's for the rest. Their most output tokens, what a call's hold counts, from the
/// providers' own pages (2026-11-12): Nano Banana 2.1 makes a 1K image in 1,120 tokens and bills
/// its thinking too, at a quarter of the image rate, so 4,096 at the image rate leaves room for
/// about 11,900 of thinking; GPT Image at quality high makes its largest standard size,
/// 1536x1024, in 6,240 tokens; at max, nothing is documented, and its largest image, 8,294,400
/// pixels, is 32,906 tokens at high's rate, so twice that.
const IMAGES: [Default; 3] = [
    Default {
        quality: Quality::Low,
        model: "google/gemini-nano-banana-2.1",
        openai: None,
        setting: ("resolution", "1K"),
        transparent: false,
        output_tokens: 4_096,
        edit_aspect_ratio: None,
    },
    Default {
        quality: Quality::Medium,
        model: "openai/gpt-image-2.6-flare",
        openai: Some("gpt-image-2.6-flare"),
        setting: ("quality", "high"),
        transparent: true,
        output_tokens: 8_192,
        edit_aspect_ratio: Some("auto"),
    },
    Default {
        quality: Quality::High,
        model: "openai/gpt-image-2.6-sunburst",
        openai: Some("gpt-image-2.6-sunburst"),
        setting: ("quality", "max"),
        transparent: true,
        output_tokens: 65_536,
        edit_aspect_ratio: Some("auto"),
    },
];

impl Default {
    /// `target` serving this tier, as the server's settings give it.
    fn serving(&self, target: Target) -> (Quality, Target) {
        let (key, value) = self.setting;
        let settings = Map::from_iter([(key.to_owned(), Value::from(value))]);
        let tier = Tier {
            quality: self.quality,
            settings,
            transparent: self.transparent,
            output_tokens: self.output_tokens,
            edit_aspect_ratio: self.edit_aspect_ratio.map(str::to_owned),
        };
        (self.quality, target.in_tier(tier))
    }
}

/// The image models the tiers name, which a router's catalog reads with their prices.
pub(super) fn models() -> [&'static str; 3] {
    IMAGES.map(|tier| tier.model)
}

/// The tiers through the OpenRouter account reached by `handle`, as its `catalog`'s image models
/// describe them where it lists them (their price, who serves them).
pub(super) fn at_openrouter(
    handle: &Arc<dyn glave_gateway::Model>,
    catalog: Option<&Catalog>,
    providers: &Arc<[CatalogProvider]>,
) -> Vec<(Quality, Target)> {
    let tier = |tier: &Default| {
        let card = catalog.and_then(|catalog| {
            let card = catalog.images.iter().find(|card| card.id == tier.model)?;
            Some((card, catalog))
        });
        let at = ("openrouter", tier.model);
        tier.serving(super::lineup::described_at(handle, at, card, providers))
    };
    IMAGES.iter().map(tier).collect()
}

/// The tiers OpenAI makes, through the server's own account there reached by `handle`, priced
/// at `prices`.
pub(super) fn at_openai(
    handle: &Arc<dyn glave_gateway::Model>,
    prices: &PriceList,
) -> Vec<(Quality, Target)> {
    let tier = |tier: &Default| {
        let target = Target::new(Arc::clone(handle), "openai", tier.openai?);
        Some(tier.serving(prices.priced(target.at_service(service_name("openai")))))
    };
    IMAGES.iter().filter_map(tier).collect()
}

/// The media tools' routes: each image tool's the tiers `own`, a maker's own API, serves, then
/// those of `routed` it doesn't, lowest first, those the policy allows.
pub(super) fn routes(
    own: Vec<(Quality, Target)>,
    routed: Vec<(Quality, Target)>,
    constraints: &Constraints,
) -> Vec<(Purpose, Vec<Target>)> {
    let served: Vec<Quality> = own.iter().map(|(quality, _)| *quality).collect();
    let routed = routed.into_iter().filter(|(q, _)| !served.contains(q));
    let allowed = |(_, target): &(Quality, Target)| {
        check_model(&target.name, &Source::Default, constraints).is_ok()
    };
    let mut tiers: Vec<(Quality, Target)> = own.into_iter().chain(routed).filter(allowed).collect();
    tiers.sort_by_key(|(quality, _)| *quality);
    let tiers: Vec<Target> = tiers.into_iter().map(|(_, target)| target).collect();
    if tiers.is_empty() {
        return Vec::new();
    }
    [Purpose::ImageGenerate, Purpose::ImageEdit]
        .into_iter()
        .map(|purpose| (purpose, tiers.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use glave_event::{At, CatalogEndpoint, CatalogModel, Nanos, ProviderKind, TokenPrice};
    use glave_ports::testing::ScriptedModel;

    use super::*;

    /// The names of `routes`' targets, each image tool's alike.
    fn names(routes: &[(Purpose, Vec<Target>)]) -> Vec<String> {
        let purposes: Vec<Purpose> = routes.iter().map(|(purpose, _)| *purpose).collect();
        assert_eq!(purposes, [Purpose::ImageGenerate, Purpose::ImageEdit]);
        let [(_, generate), (_, edit)] = routes else {
            panic!("{purposes:?}");
        };
        let names = |targets: &[Target]| targets.iter().map(|t| t.name.clone()).collect();
        let generating: Vec<String> = names(generate);
        assert_eq!(generating, names(edit));
        generating
    }

    #[test]
    fn each_image_tool_has_the_three_tiers_priced_from_the_catalog_s_image_models() {
        let mut flare = CatalogModel::new("openai/gpt-image-2.6-flare");
        flare.price = Some(TokenPrice {
            input: Nanos::new(8_000_000_000),
            output: Nanos::new(30_000_000_000),
            cache_read: None,
        });
        flare.endpoints = vec![CatalogEndpoint {
            provider: "openai".into(),
            quantization: None,
            context: None,
            max_output: None,
            price: flare.price,
            zdr: false,
            speed: None,
        }];
        let catalog = Catalog {
            kind: ProviderKind::Openrouter,
            url: None,
            listed: At::from(jiff::Timestamp::UNIX_EPOCH),
            models: vec![CatalogModel::new("openai/gpt-image-2.6-flare")],
            images: vec![flare],
            providers: Vec::new(),
        };
        let handle: Arc<dyn glave_gateway::Model> = Arc::new(ScriptedModel::new(Vec::new()));
        let none: Arc<[CatalogProvider]> = Arc::from([]);
        let routed = at_openrouter(&handle, Some(&catalog), &none);
        let routes = routes(Vec::new(), routed, &Constraints::default());
        assert_eq!(
            names(&routes),
            [
                "openrouter/google/gemini-nano-banana-2.1",
                "openrouter/openai/gpt-image-2.6-flare",
                "openrouter/openai/gpt-image-2.6-sunburst",
            ]
        );
        let targets = &routes[0].1;
        let priced: Vec<bool> = targets.iter().map(|t| t.price.is_some()).collect();
        assert_eq!(
            priced,
            [false, true, false],
            "priced where the catalog's image models list it, never by its chat models"
        );
        let flare = targets.get(1).and_then(|t| t.price.as_ref()).unwrap();
        assert_eq!(flare.output_per_mtok, Nanos::new(30_000_000_000));
    }

    #[test]
    fn the_tiers_openai_makes_go_through_its_own_api_at_the_list_s_price_and_the_rest_routed() {
        let handle: Arc<dyn glave_gateway::Model> = Arc::new(ScriptedModel::new(Vec::new()));
        let none: Arc<[CatalogProvider]> = Arc::from([]);
        let prices = PriceList::built_in().unwrap();
        let own = at_openai(&handle, &prices);
        let both = routes(
            own,
            at_openrouter(&handle, None, &none),
            &Constraints::default(),
        );
        assert_eq!(
            names(&both),
            [
                "openrouter/google/gemini-nano-banana-2.1",
                "openai/gpt-image-2.6-flare",
                "openai/gpt-image-2.6-sunburst",
            ],
            "OpenAI's own for its models, OpenRouter's only for the one it doesn't make"
        );
        let flare = both[0].1.get(1).and_then(|t| t.price.as_ref()).unwrap();
        assert!(flare.list.starts_with("glave "), "{}", flare.list);
        assert_eq!(flare.output_per_mtok, Nanos::ZERO, "its text out");
        assert_eq!(flare.input_per_mtok, Nanos::new(5_000_000_000));
        let alone = routes(
            at_openai(&handle, &prices),
            Vec::new(),
            &Constraints::default(),
        );
        assert_eq!(
            names(&alone),
            [
                "openai/gpt-image-2.6-flare",
                "openai/gpt-image-2.6-sunburst"
            ],
            "with no OpenRouter, no tier for trying ideas: those calls go to the next"
        );
    }
}
