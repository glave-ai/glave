use std::sync::Arc;

use glave_event::Part;
use glave_ports::testing::ScriptedModel;
use glave_ports::{InlineFile, Message, ToolChoice};
use serde_json::json;

use super::*;

/// A target for `model` in the tier `quality`, making transparent images or not, taking images
/// sent in or not.
fn serving(model: &str, quality: Quality, (transparent, takes_images): (bool, bool)) -> Target {
    let handle = Arc::new(ScriptedModel::new(Vec::new()));
    let settings = json!({"quality": model}).as_object().cloned().unwrap();
    Target::new(handle, "openrouter", model).in_tier(Tier {
        quality,
        settings,
        transparent,
        takes_images,
        output_tokens: 1_000,
        image_tokens: None,
        edit_aspect_ratio: transparent.then(|| "auto".to_owned()),
    })
}

/// A target for `model` in the tier `quality`, making transparent images or not.
fn tiered(model: &str, quality: Quality, transparent: bool) -> Target {
    serving(model, quality, (transparent, true))
}

/// A target for `model` in the tier `quality` that makes an image from a prompt alone, as the
/// Gemini API's `images/generations` does.
fn from_words(model: &str, quality: Quality) -> Target {
    serving(model, quality, (false, false))
}

fn route() -> Vec<Target> {
    vec![
        tiered("banana", Quality::Low, false),
        tiered("flare", Quality::Medium, true),
        tiered("sunburst", Quality::High, true),
    ]
}

fn models(targets: &[Target]) -> Vec<&str> {
    targets.iter().map(|target| target.model.as_str()).collect()
}

/// A call for `purpose` that sends in `images` images.
fn request(purpose: Purpose, images: u8) -> ModelRequest {
    let file = |n: u8| InlineFile {
        sha256: glave_ports::digest(&[n]),
        media_type: "image/png".into(),
        data: "cG5n".into(),
    };
    ModelRequest {
        model: "image".into(),
        system: String::new(),
        messages: vec![Message::User {
            parts: vec![Part::Text {
                text: "Two lighthouses, in this style.".into(),
            }],
        }],
        tools: Vec::new(),
        tool_choice: ToolChoice::Auto,
        max_output_tokens: None,
        purpose,
        effort: None,
        files: (0..images).map(file).collect(),
        payer: None,
        route: None,
        end_user: None,
        session: None,
    }
}

fn asked(quality: Quality, transparent: bool) -> MediaAsk {
    MediaAsk {
        quality,
        transparent,
        ..MediaAsk::default()
    }
}

#[test]
fn a_call_goes_to_its_tier_and_to_another_only_for_what_its_tier_cannot_do() {
    let made = request(Purpose::ImageGenerate, 0);
    let low = chosen(&route(), &made, &asked(Quality::Low, false)).unwrap();
    assert_eq!(models(&low), ["banana"]);
    let high = chosen(&route(), &made, &asked(Quality::High, false)).unwrap();
    assert_eq!(models(&high), ["sunburst"]);
    let clear = chosen(&route(), &made, &asked(Quality::Low, true)).unwrap();
    assert_eq!(
        models(&clear),
        ["flare"],
        "the first tier that can, and no further"
    );
    let none = vec![tiered("banana", Quality::Low, false)];
    let edit = request(Purpose::ImageEdit, 1);
    let refused = chosen(&none, &edit, &asked(Quality::Low, true)).unwrap_err();
    assert!(
        matches!(&refused, ProviderError::Unserved { reason, .. } if reason.contains("transparent")),
        "{refused:?}"
    );
    let empty = chosen(&[], &edit, &asked(Quality::Medium, false)).unwrap_err();
    assert!(
        matches!(&empty, ProviderError::Unserved { reason, .. } if reason.contains("image_edit")),
        "{empty:?}"
    );
}

#[test]
fn an_edit_or_references_go_past_a_model_that_takes_a_prompt_alone() {
    let mut route = route();
    route.insert(0, from_words("gemini", Quality::Low));
    let low = asked(Quality::Low, false);
    let words = chosen(&route, &request(Purpose::ImageGenerate, 0), &low).unwrap();
    assert_eq!(models(&words), ["gemini", "banana"]);
    let referenced = chosen(&route, &request(Purpose::ImageGenerate, 1), &low).unwrap();
    assert_eq!(models(&referenced), ["banana"], "the next of its tier");
    let edited = chosen(&route, &request(Purpose::ImageEdit, 1), &low).unwrap();
    assert_eq!(models(&edited), ["banana"]);

    // With none of its tier that takes them, the next tier's; with none at all, a sentence.
    let gemini_and_flare = [from_words("gemini", Quality::Low), route.remove(2)];
    let moved = chosen(&gemini_and_flare, &request(Purpose::ImageGenerate, 2), &low).unwrap();
    assert_eq!(models(&moved), ["flare"]);
    let alone = [from_words("gemini", Quality::Low)];
    let refused = chosen(&alone, &request(Purpose::ImageGenerate, 1), &low).unwrap_err();
    assert!(
        matches!(&refused, ProviderError::Unserved { reason, .. } if reason.contains("words alone")),
        "{refused:?}"
    );
}

#[test]
fn a_target_is_sent_its_settings_and_its_shape_for_an_edit_that_asks_none() {
    let [banana, flare, _] = <[Target; 3]>::try_from(route()).unwrap();
    let plain = MediaAsk::default();
    let edit = sent_to(&plain, &flare, Purpose::ImageEdit);
    assert_eq!(edit.aspect_ratio.as_deref(), Some("auto"));
    assert_eq!(edit.settings.get("quality"), Some(&json!("flare")));
    let made = sent_to(&plain, &flare, Purpose::ImageGenerate);
    assert_eq!(
        made.aspect_ratio, None,
        "a new image's shape is the tool's to say"
    );
    assert_eq!(
        sent_to(&plain, &banana, Purpose::ImageEdit).aspect_ratio,
        None
    );
    let wide = MediaAsk {
        aspect_ratio: Some("16:9".into()),
        ..MediaAsk::default()
    };
    let wide = sent_to(&wide, &flare, Purpose::ImageEdit);
    assert_eq!(wide.aspect_ratio.as_deref(), Some("16:9"));
}
