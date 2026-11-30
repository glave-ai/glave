//! A media tool's calls (`specs/gateway.md`, "Media tools"): served only by a route of their
//! own, never `main`'s; sent to that route's target as what it makes; and, where credits are
//! kept, held at the tokens the call allows and charged as `media`.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use glave_event::{BlobRef, Body, CostKind, Part, Principal};
use glave_gateway::{Credits, Gateway, PriceList, Routes, Tier};
use glave_ports::testing::FaultyLog;
use glave_ports::{
    EventLog as _, InlineFile, MediaAsk, Message, ModelProvider, ModelRequest, ProviderError,
    Purpose, Quality, Scope, Unpaid,
};

use crate::support::{
    Fake, answer, balance, block_on, cancelled_once_sent, dollars, funded, funded_on, org, paid,
    person, price, request,
};

#[test]
fn a_media_call_goes_only_to_its_own_route_and_comes_back_with_what_it_made() {
    let chat = Fake::new("chat");
    let images = Fake::new("images");
    let routes = Routes::new(vec![chat.target("m")]).unwrap();
    let without = Gateway::new(routes.clone());
    assert!(without.serves(Purpose::Main) && without.serves(Purpose::Title));
    assert!(
        !without.serves(Purpose::ImageGenerate),
        "never main's route"
    );
    let refused = block_on!(without.make(&request(Purpose::ImageGenerate), &MediaAsk::default()));
    assert!(
        matches!(&refused, Err(ProviderError::Unserved { reason, .. }) if reason.contains("image_generate")),
        "{refused:?}"
    );
    assert_eq!(chat.calls.load(Ordering::SeqCst), 0);

    let routes = routes
        .with_route(Purpose::ImageGenerate, vec![images.target("painter")])
        .unwrap();
    let with = Gateway::new(routes);
    assert!(with.serves(Purpose::ImageGenerate) && !with.serves(Purpose::ImageEdit));
    let made = block_on!(with.make(&request(Purpose::ImageGenerate), &MediaAsk::default()));
    let made = made.unwrap();
    assert_eq!(made.files.len(), 1);
    let served = made.completion.served.unwrap();
    assert_eq!(
        (served.route.as_str(), served.target.as_str()),
        ("image_generate", "images/painter")
    );
    assert_eq!(
        images.seen()[0].model,
        "painter",
        "sent as its target names it"
    );
    assert_eq!(chat.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn a_media_call_is_held_at_what_it_allows_and_charged_as_media() {
    let log = FaultyLog::default();
    let credits = funded_on(&log, 0);
    let images = Fake::new("images");
    let painter = images.target("painter").with_price(price(1_000_000));
    let routes = Routes::new(vec![Fake::new("chat").target("m")])
        .unwrap()
        .with_route(Purpose::ImageGenerate, vec![painter])
        .unwrap();
    let gateway = Gateway::new(routes).with_credits(Arc::clone(&credits));
    let by = Principal::person(person());
    block_on!(credits.add(org(), dollars(104), "order-1", by)).unwrap();
    let asked = paid(request(Purpose::ImageGenerate));
    let short = block_on!(gateway.make(&asked, &MediaAsk::default())).unwrap_err();
    assert!(
        matches!(short, ProviderError::Unpaid(_)),
        "held at its 100 tokens of answer and what it reads, more than is free: {short:?}"
    );
    block_on!(credits.add(
        org(),
        dollars(1_000),
        "order-2",
        Principal::person(person())
    ))
    .unwrap();
    block_on!(gateway.make(&asked, &MediaAsk::default())).unwrap();
    let scope = Scope::of_organization(org());
    let ledger = glave_ports::stream::Reserved::Credits.id();
    let events = block_on!(log.read(&scope, ledger, None, 100)).unwrap();
    let kinds: Vec<CostKind> = events
        .into_iter()
        .filter_map(|raw| match glave_event::decode(raw).unwrap().body {
            Body::CreditsCharged(charged) => Some(charged.kind),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, [CostKind::Media]);
}

/// A gateway making images at `fake`'s `painter`, a billionth of a dollar a token, charging
/// `credits`.
fn painting(fake: &Arc<Fake>, credits: &Arc<Credits<FaultyLog>>) -> Gateway {
    let painter = fake.target("painter").with_price(price(1_000_000));
    let routes = Routes::new(vec![Fake::new("chat").target("m")])
        .unwrap()
        .with_route(Purpose::ImageGenerate, vec![painter])
        .unwrap();
    Gateway::new(routes).with_credits(Arc::clone(credits))
}

/// What the test request holds at a billionth of a dollar a token: what it reads and its 100
/// tokens of images.
const HELD: i64 = 5 + 100;

#[test]
fn a_media_call_left_unanswered_is_charged_its_hold_and_one_refused_nothing() {
    let credits = funded(1_000);
    let silent = ProviderError::Timeout { seconds: 300 };
    let gateway = painting(&Fake::failing("images", silent), &credits);
    assert!(
        block_on!(gateway.make(&paid(request(Purpose::ImageGenerate)), &MediaAsk::default()))
            .is_err()
    );
    assert_eq!(
        balance(&credits),
        1_000 - HELD,
        "billed whether or not it was read"
    );
    let refused = ProviderError::Http {
        status: 502,
        body: "Generation failed".into(),
    };
    let gateway = painting(&Fake::failing("images", refused), &credits);
    assert!(
        block_on!(gateway.make(&paid(request(Purpose::ImageGenerate)), &MediaAsk::default()))
            .is_err()
    );
    assert_eq!(
        balance(&credits),
        1_000 - HELD,
        "no failed generation is billed"
    );
}

#[test]
fn a_media_answer_that_says_nothing_of_what_it_used_is_charged_its_hold_as_its_receipt_says() {
    let credits = funded(1_000);
    let fake = Fake::new("images");
    fake.script
        .lock()
        .unwrap()
        .push_back(Ok(answer("images", "painter", 0, 0)));
    let made = block_on!(
        painting(&fake, &credits)
            .make(&paid(request(Purpose::ImageGenerate)), &MediaAsk::default())
    )
    .unwrap();
    assert_eq!(balance(&credits), 1_000 - HELD, "never nothing");
    let receipt = made.completion.cost.unwrap();
    assert_eq!(receipt.amount, dollars(HELD), "what was charged");
}

#[test]
fn a_media_call_unreached_or_lacking_its_model_is_charged_nothing_and_falls_back_once() {
    let unreached = ProviderError::Unserved {
        failure: glave_ports::Failure::Unreachable,
        reason: "connection refused".into(),
    };
    // As the Gemini API would answer a model its images endpoint doesn't take.
    let lacked = ProviderError::Http {
        status: 404,
        body: "models/gemini-nano-banana-2.1 is not found for API version v1beta".into(),
    };
    for failed in [unreached, lacked] {
        let credits = funded(1_000);
        let painters = vec![
            Fake::failing("down", failed)
                .target("painter")
                .with_price(price(1_000_000)),
            Fake::new("up")
                .target("painter")
                .with_price(price(1_000_000)),
        ];
        let routes = Routes::new(vec![Fake::new("chat").target("m")])
            .unwrap()
            .with_route(Purpose::ImageGenerate, painters)
            .unwrap();
        let gateway = Gateway::new(routes).with_credits(Arc::clone(&credits));
        let asked = paid(request(Purpose::ImageGenerate));
        let made = block_on!(gateway.make(&asked, &MediaAsk::default())).unwrap();
        let served = made.completion.served.unwrap();
        assert_eq!(served.target, "up/painter");
        assert_eq!(
            balance(&credits),
            1_000 - 110,
            "the fake's 110 tokens, once"
        );
    }
}

#[test]
fn a_media_call_dropped_once_sent_is_charged_its_hold() {
    let credits = funded(1_000);
    let fake = Fake::gated("images", Arc::new(tokio::sync::Semaphore::new(0)));
    let gateway = Arc::new(painting(&fake, &credits));
    block_on!(async {
        let making = Arc::clone(&gateway);
        let call = tokio::spawn(async move {
            making
                .make(&paid(request(Purpose::ImageGenerate)), &MediaAsk::default())
                .await
        });
        cancelled_once_sent(&fake, call).await;
    });
    assert_eq!(balance(&credits), 1_000 - HELD);
}

#[test]
fn where_credits_are_kept_a_media_tool_is_served_only_when_a_model_of_it_is_priced() {
    let credits = funded(1_000);
    let unpriced = Routes::new(vec![Fake::new("chat").target("m")])
        .unwrap()
        .with_route(
            Purpose::ImageGenerate,
            vec![Fake::new("images").target("painter")],
        )
        .unwrap();
    assert!(Gateway::new(unpriced.clone()).serves(Purpose::ImageGenerate));
    let paying = Gateway::new(unpriced).with_credits(Arc::clone(&credits));
    assert!(
        !paying.serves(Purpose::ImageGenerate),
        "it would refuse every call"
    );
    assert!(paying.serves(Purpose::Main));
    let priced = painting(&Fake::new("images"), &credits);
    assert!(priced.serves(Purpose::ImageGenerate));
}

/// An edit of one image, sent in with the call, that says whose work it is.
fn editing_one() -> ModelRequest {
    let mut asked = paid(request(Purpose::ImageEdit));
    let image = BlobRef {
        sha256: glave_ports::digest(b"png"),
        bytes: 3,
        media_type: "image/png".into(),
    };
    if let Some(Message::User { parts }) = asked.messages.first_mut() {
        parts.push(Part::File {
            blob: image.clone(),
            name: None,
            resized: None,
        });
    }
    asked.files.push(InlineFile {
        sha256: image.sha256,
        media_type: image.media_type,
        data: "cG5n".into(),
    });
    asked
}

#[test]
fn an_image_at_openai_is_held_and_charged_at_the_list_s_prices_its_images_in_apart() {
    let credits = funded(1);
    let mut openai = Fake::new("openai");
    Arc::get_mut(&mut openai).unwrap().images_in = 6_000;
    let answered = answer("openai", "gpt-image-2.6-flare", 6_050, 6_240);
    openai.script.lock().unwrap().push_back(Ok(answered));
    let list = PriceList::built_in().unwrap();
    let flare = list
        .priced(openai.target("gpt-image-2.6-flare"))
        .in_tier(Tier {
            quality: Quality::Medium,
            settings: serde_json::Map::new(),
            transparent: true,
            takes_images: true,
            output_tokens: 8_192,
            edit_aspect_ratio: None,
        });
    let routes = Routes::new(vec![Fake::new("chat").target("m")])
        .unwrap()
        .with_route(Purpose::ImageEdit, vec![flare])
        .unwrap();
    let gateway = Gateway::new(routes).with_credits(Arc::clone(&credits));
    let asked = editing_one();

    // Held: its words' 5 tokens at $5 a million, the image at the most one reads, 8,192 tokens,
    // at $8 for images in, and the tier's 8,192 tokens made at $30.
    let short = block_on!(gateway.make(&asked, &MediaAsk::default())).unwrap_err();
    let held = 5 * 5_000 + 8_192 * 8_000 + 8_192 * 30_000;
    assert!(
        matches!(&short, ProviderError::Unpaid(Unpaid::Short { needs, .. }) if *needs == dollars(held)),
        "{short:?}"
    );

    // Charged: of the 6,050 tokens it read, 50 of words at $5 and 6,000 of the image at $8,
    // and its 6,240 made at $30.
    let by = Principal::person(person());
    block_on!(credits.add(org(), dollars(1_000_000_000), "order-2", by)).unwrap();
    let made = block_on!(gateway.make(&asked, &MediaAsk::default())).unwrap();
    let cost = 50 * 5_000 + 6_000 * 8_000 + 6_240 * 30_000;
    let charged = made.completion.cost.unwrap();
    assert_eq!(charged.amount, dollars(cost));
    assert!(charged.price_list.starts_with("glave "), "{charged:?}");
    assert_eq!(balance(&credits), 1 + 1_000_000_000 - cost);

    // An answer that says nothing of what it used, with no price for each image, is charged what
    // was held, never nothing, and its receipt says so.
    let unsaid = answer("openai", "gpt-image-2.6-flare", 0, 0);
    openai.script.lock().unwrap().push_back(Ok(unsaid));
    let made = block_on!(gateway.make(&asked, &MediaAsk::default())).unwrap();
    assert_eq!(made.completion.cost.unwrap().amount, dollars(held));
    assert_eq!(balance(&credits), 1 + 1_000_000_000 - cost - held);
}

#[test]
fn an_image_at_google_is_priced_by_its_tokens_else_held_and_charged_what_its_receipt_says() {
    const GOOGLE: &str = "generativelanguage.googleapis.com";
    let credits = funded(1_000_000_000);
    let google = Fake::new(GOOGLE);
    let list = PriceList::built_in().unwrap();
    let banana = list
        .priced(google.target("gemini-nano-banana-2.1"))
        .in_tier(Tier {
            quality: Quality::Low,
            settings: serde_json::Map::new(),
            transparent: false,
            takes_images: false,
            output_tokens: 4_096,
            edit_aspect_ratio: None,
        });
    let routes = Routes::new(vec![Fake::new("chat").target("m")])
        .unwrap()
        .with_route(Purpose::ImageGenerate, vec![banana])
        .unwrap();
    let gateway = Gateway::new(routes.clone()).with_credits(Arc::clone(&credits));
    let asked = paid(request(Purpose::ImageGenerate));
    let low = MediaAsk {
        quality: Quality::Low,
        ..MediaAsk::default()
    };

    // An answer that counts its tokens: 20 read at $1.50 a million, and 1,120 made at $30, the
    // price of images, dearer than text's.
    let counted = answer(GOOGLE, "gemini-nano-banana-2.1", 20, 1_120);
    google.script.lock().unwrap().push_back(Ok(counted));
    let made = block_on!(gateway.make(&asked, &low)).unwrap();
    let cost = 20 * 1_500 + 1_120 * 30_000;
    assert_eq!(made.completion.cost.unwrap().amount, dollars(cost));
    assert_eq!(balance(&credits), 1_000_000_000 - cost);

    // One that counts none, as the Gemini API's `images/generations` answers, is charged its
    // hold, never less than Google bills for the image and its thinking: its words' 5 tokens at
    // $1.50, and the tier's 4,096 made at $30. Its receipt says exactly that.
    let unsaid = || answer(GOOGLE, "gemini-nano-banana-2.1", 0, 0);
    google.script.lock().unwrap().push_back(Ok(unsaid()));
    let made = block_on!(gateway.make(&asked, &low)).unwrap();
    let held = 5 * 1_500 + 4_096 * 30_000;
    let receipt = made.completion.cost.unwrap();
    assert_eq!(receipt.amount, dollars(held));
    assert!(receipt.price_list.starts_with("glave "), "{receipt:?}");
    assert_eq!(
        balance(&credits),
        1_000_000_000 - cost - held,
        "charged what its receipt says"
    );

    // Where no credits are kept, nothing is charged and nothing computes its cost.
    google.script.lock().unwrap().push_back(Ok(unsaid()));
    let made = block_on!(Gateway::new(routes).make(&asked, &low)).unwrap();
    assert_eq!(made.completion.cost, None, "its receipt says no cost");
}
