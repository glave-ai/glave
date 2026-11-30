use glave_event::{At, CatalogEndpoint, CatalogModel, Nanos, Part, ProviderKind, TokenPrice};
use glave_gateway::{Gateway, Routes};
use glave_ports::testing::ScriptedModel;
use glave_ports::{
    MediaAsk, Message, ModelProvider as _, ModelRequest, ProviderError, ToolChoice, block_on,
};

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

/// A catalog of `kind`'s service whose image models are `images`.
fn listing(kind: ProviderKind, images: Vec<CatalogModel>) -> Catalog {
    Catalog {
        kind,
        url: None,
        listed: At::from(jiff::Timestamp::UNIX_EPOCH),
        models: Vec::new(),
        images,
        providers: Vec::new(),
    }
}

/// OpenAI's catalog, its list of models listing `images` of GPT Image.
fn openai(images: &[&str]) -> Catalog {
    let cards = images.iter().map(|id| CatalogModel::new(*id)).collect();
    listing(ProviderKind::Openai, cards)
}

fn handle() -> Arc<dyn glave_gateway::Model> {
    Arc::new(ScriptedModel::new(Vec::new()))
}

const ALL: [&str; 3] = [
    "gpt-image-1-mini",
    "gpt-image-2.6-flare",
    "gpt-image-2.6-sunburst",
];

/// Every tier at OpenAI's own API, its list showing all of their models, with OpenRouter's
/// behind them.
fn at_openai_and_openrouter(prices: &PriceList) -> Vec<Serving> {
    let none: Arc<[CatalogProvider]> = Arc::from([]);
    let own = at_openai(&handle(), Some(&openai(&ALL)), prices);
    own.into_iter()
        .chain(at_openrouter(&handle(), None, &none))
        .collect()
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
    let catalog = listing(ProviderKind::Openrouter, vec![flare]);
    let none: Arc<[CatalogProvider]> = Arc::from([]);
    let routes = routes(
        at_openrouter(&handle(), Some(&catalog), &none),
        &Constraints::default(),
    );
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
fn openai_s_own_api_serves_its_models_before_openrouter_and_stands_in_after_every_other() {
    let prices = PriceList::built_in().unwrap();
    let both = routes(at_openai_and_openrouter(&prices), &Constraints::default());
    assert_eq!(
        names(&both),
        [
            "openrouter/google/gemini-nano-banana-2.1",
            "openai/gpt-image-1-mini",
            "openai/gpt-image-2.6-flare",
            "openrouter/openai/gpt-image-2.6-flare",
            "openai/gpt-image-2.6-sunburst",
            "openrouter/openai/gpt-image-2.6-sunburst",
        ],
        "each tier's model at its maker, then through OpenRouter, then OpenAI's standing in"
    );
    let price = |at: usize| both[0].1.get(at).and_then(|t| t.price.as_ref()).unwrap();
    assert!(price(2).list.starts_with("glave "), "{}", price(2).list);
    assert_eq!(price(2).input_per_mtok, Nanos::new(5_000_000_000));
    assert_eq!(price(1).input_per_mtok, Nanos::new(2_000_000_000), "Mini's");

    let all = openai(&ALL);
    let alone = routes(
        at_openai(&handle(), Some(&all), &prices),
        &Constraints::default(),
    );
    let at_openai_alone = [
        "openai/gpt-image-1-mini",
        "openai/gpt-image-2.6-flare",
        "openai/gpt-image-2.6-sunburst",
    ];
    assert_eq!(
        names(&alone),
        at_openai_alone,
        "a tier each, with no OpenRouter"
    );

    // A key its list shows only some of them to serves only those.
    let some = openai(&["gpt-image-2.6-flare"]);
    let some = routes(
        at_openai(&handle(), Some(&some), &prices),
        &Constraints::default(),
    );
    assert_eq!(names(&some), ["openai/gpt-image-2.6-flare"]);
    let unlisted = at_openai(&handle(), None, &prices);
    assert!(unlisted.is_empty(), "nothing until its list is read");
}

#[test]
fn a_policy_that_refuses_openai_s_image_models_leaves_each_tier_to_openrouter() {
    let prices = PriceList::built_in().unwrap();
    let both = at_openai_and_openrouter(&prices);
    let policy = "version = 1\n[models]\ndeny = [\"openai/gpt-image-*\"]\n";
    let path = std::path::Path::new(glave_config::policy::ORGANIZATION_POLICY);
    let refusing = glave_config::policy::constraints(policy, path).unwrap();
    assert_eq!(
        names(&routes(both, &refusing)),
        [
            "openrouter/google/gemini-nano-banana-2.1",
            "openrouter/openai/gpt-image-2.6-flare",
            "openrouter/openai/gpt-image-2.6-sunburst",
        ]
    );
}

/// A request for an image, at `quality`, transparent or not, and what it is sent as.
fn asking(quality: Quality, transparent: bool) -> (ModelRequest, MediaAsk) {
    let request = ModelRequest {
        model: "image".into(),
        system: String::new(),
        messages: vec![Message::User {
            parts: vec![Part::Text {
                text: "A lighthouse at dusk.".into(),
            }],
        }],
        tools: Vec::new(),
        tool_choice: ToolChoice::Auto,
        max_output_tokens: None,
        purpose: Purpose::ImageGenerate,
        files: Vec::new(),
        effort: None,
        payer: None,
        route: None,
        end_user: None,
        session: None,
    };
    let ask = MediaAsk {
        quality,
        transparent,
        ..MediaAsk::default()
    };
    (request, ask)
}

#[test]
fn each_model_at_openai_is_asked_at_most_the_quality_its_api_reference_lists() {
    let refused = ProviderError::Http {
        status: 400,
        body: "stop here".into(),
    };
    let model = ScriptedModel::new(Vec::new()).making(Err(refused));
    let seen = model.seen_made();
    let handle: Arc<dyn glave_gateway::Model> = Arc::new(model);
    let prices = PriceList::built_in().unwrap();
    let tiers = at_openai(&handle, Some(&openai(&ALL)), &prices);
    let main = Target::new(Arc::clone(&handle), "openai", "gpt-6-luna");
    let mut gateway = Gateway::new(Routes::new(vec![main]).unwrap());
    for (purpose, targets) in routes(tiers, &Constraints::default()) {
        gateway = gateway.with_route(purpose, targets).unwrap();
    }
    for quality in [Quality::Low, Quality::High] {
        let (request, ask) = asking(quality, false);
        assert!(block_on!(gateway.make(&request, &ask)).is_err());
    }
    let asked: Vec<(String, Value)> = (seen.lock().unwrap().iter())
        .map(|(request, ask)| (request.model.clone(), Value::Object(ask.settings.clone())))
        .collect();
    let at =
        |model: &str, quality: &str| (model.to_owned(), serde_json::json!({"quality": quality}));
    assert_eq!(
        asked,
        [
            at("gpt-image-1-mini", "low"),
            at("gpt-image-2.6-sunburst", "high"),
        ],
        "GPT Image 2.6 at high, the most the reference lists for it, never max"
    );

    // Nor is any asked for a transparent background, which the reference lists for neither.
    let (request, clear) = asking(Quality::Medium, true);
    let refused = block_on!(gateway.make(&request, &clear)).unwrap_err();
    assert!(
        matches!(&refused, ProviderError::Unserved { reason, .. } if reason.contains("transparent")),
        "{refused:?}"
    );
    assert_eq!(seen.lock().unwrap().len(), 2, "never sent");
}
