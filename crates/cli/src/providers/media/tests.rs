use glave_event::{
    At, BlobRef, CatalogEndpoint, CatalogModel, Nanos, Part, ProviderKind, TokenPrice,
};
use glave_gateway::{Gateway, Routes};
use glave_ports::testing::ScriptedModel;
use glave_ports::{
    InlineFile, MediaAsk, Message, ModelProvider as _, ModelRequest, ProviderError, ToolChoice,
    block_on,
};

use super::*;

/// The names of `routes`' targets that make an image, after checking an edit's are the same but
/// those that take a prompt alone, Google's.
fn names(routes: &[(Purpose, Vec<Target>)]) -> Vec<String> {
    let names = |purpose: Purpose| -> Vec<String> {
        let route = routes.iter().find(|(each, _)| *each == purpose);
        let targets = route.map_or(&[][..], |(_, targets)| targets.as_slice());
        targets.iter().map(|t| t.name.clone()).collect()
    };
    let generating = names(Purpose::ImageGenerate);
    let mut editable = generating.clone();
    editable.retain(|name| !name.starts_with(GOOGLE));
    assert_eq!(names(Purpose::ImageEdit), editable);
    generating
}

/// A catalog of `kind`'s service whose image models are `images`.
fn listing(kind: ProviderKind, images: &[&str]) -> Catalog {
    Catalog {
        kind,
        url: None,
        listed: At::from(jiff::Timestamp::UNIX_EPOCH),
        models: Vec::new(),
        images: images.iter().map(|id| CatalogModel::new(*id)).collect(),
        providers: Vec::new(),
    }
}

/// OpenAI's catalog, its list of models listing `images` of GPT Image.
fn openai(images: &[&str]) -> Catalog {
    listing(ProviderKind::Openai, images)
}

/// The Gemini API's catalog, its list of models listing Nano Banana 2.1.
fn gemini() -> Catalog {
    listing(ProviderKind::Compatible, &["gemini-nano-banana-2.1"])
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
    let own = at_maker(&handle(), OPENAI, Some(&openai(&ALL)), prices);
    own.into_iter()
        .chain(at_openrouter(&handle(), None, &none))
        .collect()
}

/// The targets [`at_openai_and_openrouter`] routes, in order: each tier's model at its maker,
/// then through OpenRouter, then OpenAI's standing in.
const AT_OPENAI_AND_OPENROUTER: [&str; 6] = [
    "openrouter/google/gemini-nano-banana-2.1",
    "openai/gpt-image-1-mini",
    "openai/gpt-image-2.6-flare",
    "openrouter/openai/gpt-image-2.6-flare",
    "openai/gpt-image-2.6-sunburst",
    "openrouter/openai/gpt-image-2.6-sunburst",
];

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
    let mut catalog = listing(ProviderKind::Openrouter, &[]);
    catalog.images = vec![flare];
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
    assert_eq!(names(&both), AT_OPENAI_AND_OPENROUTER);
    let price = |at: usize| both[0].1.get(at).and_then(|t| t.price.as_ref()).unwrap();
    assert!(price(2).list.starts_with("glave "), "{}", price(2).list);
    assert_eq!(price(2).input_per_mtok, Nanos::new(5_000_000_000));
    assert_eq!(price(1).input_per_mtok, Nanos::new(2_000_000_000), "Mini's");

    let all = openai(&ALL);
    let alone = routes(
        at_maker(&handle(), OPENAI, Some(&all), &prices),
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
        at_maker(&handle(), OPENAI, Some(&some), &prices),
        &Constraints::default(),
    );
    assert_eq!(names(&some), ["openai/gpt-image-2.6-flare"]);
    let unlisted = at_maker(&handle(), OPENAI, None, &prices);
    assert!(unlisted.is_empty(), "nothing until its list is read");
}

#[test]
fn google_s_own_api_serves_low_first_then_openrouter_then_openai_s_stand_in() {
    let prices = PriceList::built_in().unwrap();
    let google = at_maker(&handle(), GOOGLE, Some(&gemini()), &prices);
    let all = routes(
        google.into_iter().chain(at_openai_and_openrouter(&prices)),
        &Constraints::default(),
    );
    let mut first = vec!["generativelanguage.googleapis.com/gemini-nano-banana-2.1"];
    first.extend(AT_OPENAI_AND_OPENROUTER);
    assert_eq!(
        names(&all),
        first,
        "Google's at low before the rest; an edit's the same but for Google's, a prompt alone"
    );
    let banana = all[0].1.first().and_then(|t| t.price.as_ref()).unwrap();
    assert!(banana.list.starts_with("glave "), "{}", banana.list);
    assert_eq!(banana.input_per_mtok, Nanos::new(1_500_000_000));

    // Google's alone makes images and edits none, so offers no edit.
    let alone = at_maker(&handle(), GOOGLE, Some(&gemini()), &prices);
    let alone = routes(alone, &Constraints::default());
    let purposes: Vec<Purpose> = alone.iter().map(|(purpose, _)| *purpose).collect();
    assert_eq!(purposes, [Purpose::ImageGenerate]);
    assert!(
        at_maker(&handle(), GOOGLE, None, &prices).is_empty(),
        "unlisted"
    );
    let elsewhere = at_maker(&handle(), "api.deepinfra.com", Some(&gemini()), &prices);
    assert!(elsewhere.is_empty(), "no maker of a tier's");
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

/// A model that refuses every image it is asked for, so a gateway tries no other after it.
fn refusing() -> ScriptedModel {
    let refused = ProviderError::Http {
        status: 400,
        body: "stop here".into(),
    };
    ScriptedModel::new(Vec::new()).making(Err(refused))
}

/// A gateway serving the image tools at the tiers `serving` serves.
fn making(serving: impl IntoIterator<Item = Serving>) -> Gateway {
    let main = Target::new(handle(), "openai", "gpt-6-luna");
    let mut gateway = Gateway::new(Routes::new(vec![main]).unwrap());
    for (purpose, targets) in routes(serving, &Constraints::default()) {
        gateway = gateway.with_route(purpose, targets).unwrap();
    }
    gateway
}

#[test]
fn each_model_at_openai_is_asked_at_most_the_quality_its_api_reference_lists() {
    let model = refusing();
    let seen = model.seen_made();
    let handle: Arc<dyn glave_gateway::Model> = Arc::new(model);
    let prices = PriceList::built_in().unwrap();
    let gateway = making(at_maker(&handle, OPENAI, Some(&openai(&ALL)), &prices));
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

#[test]
fn at_low_words_alone_go_to_google_and_references_or_an_edit_past_it() {
    let (at_google, at_openrouter_) = (refusing(), refusing());
    let (google_saw, router_saw) = (at_google.seen_made(), at_openrouter_.seen_made());
    let google: Arc<dyn glave_gateway::Model> = Arc::new(at_google);
    let router: Arc<dyn glave_gateway::Model> = Arc::new(at_openrouter_);
    let prices = PriceList::built_in().unwrap();
    let none: Arc<[CatalogProvider]> = Arc::from([]);
    let gateway = making(
        at_maker(&google, GOOGLE, Some(&gemini()), &prices)
            .into_iter()
            .chain(at_openrouter(&router, None, &none)),
    );
    let (words, low) = asking(Quality::Low, false);
    assert!(block_on!(gateway.make(&words, &low)).is_err());
    let style = BlobRef {
        sha256: glave_ports::digest(b"png"),
        bytes: 3,
        media_type: "image/png".into(),
    };
    let mut referenced = words.clone();
    if let Some(Message::User { parts }) = referenced.messages.first_mut() {
        parts.push(Part::File {
            blob: style.clone(),
            name: None,
            resized: None,
        });
    }
    referenced.files.push(InlineFile {
        sha256: style.sha256,
        media_type: style.media_type,
        data: "cG5n".into(),
    });
    assert!(block_on!(gateway.make(&referenced, &low)).is_err());
    let mut edit = referenced;
    edit.purpose = Purpose::ImageEdit;
    assert!(block_on!(gateway.make(&edit, &low)).is_err());

    let seen = |saw: &glave_ports::testing::SeenMade| -> Vec<(Purpose, usize, Value)> {
        let saw = saw.lock().unwrap();
        let each = |(request, ask): &(ModelRequest, MediaAsk)| {
            let settings = Value::Object(ask.settings.clone());
            (request.purpose, request.files.len(), settings)
        };
        saw.iter().map(each).collect()
    };
    assert_eq!(
        seen(&google_saw),
        [(Purpose::ImageGenerate, 0, serde_json::json!({}))],
        "words alone, sent nothing beside them"
    );
    let at_1k = serde_json::json!({"resolution": "1K"});
    assert_eq!(
        seen(&router_saw),
        [
            (Purpose::ImageGenerate, 1, at_1k.clone()),
            (Purpose::ImageEdit, 1, at_1k)
        ],
        "the next of its tier, OpenRouter's Nano Banana"
    );
}
