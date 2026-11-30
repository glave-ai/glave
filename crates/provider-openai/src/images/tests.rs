//! The image API's request, checked as JSON.

use glave_event::{BlobRef, MaxPrice, Nanos, Sort};
use glave_ports::{Purpose, ToolChoice};
use serde_json::json;

use super::*;

/// A request to edit an image, with one reference after it.
fn editing(route: Option<Route>) -> ModelRequest {
    let image = BlobRef {
        sha256: glave_ports::digest(b"png"),
        bytes: 3,
        media_type: "image/png".into(),
    };
    let style = BlobRef {
        sha256: glave_ports::digest(b"jpg"),
        bytes: 3,
        media_type: "image/jpeg".into(),
    };
    let part = |blob: &BlobRef| Part::File {
        blob: blob.clone(),
        name: None,
        resized: None,
    };
    let inline = |blob: &BlobRef, data: &str| InlineFile {
        sha256: blob.sha256.clone(),
        media_type: blob.media_type.clone(),
        data: data.into(),
    };
    ModelRequest {
        model: "google/nano-banana".into(),
        system: String::new(),
        messages: vec![Message::User {
            parts: vec![
                Part::Text {
                    text: "Make the sky purple, in the second image's style.".into(),
                },
                part(&image),
                part(&style),
            ],
        }],
        tools: Vec::new(),
        tool_choice: ToolChoice::Auto,
        max_output_tokens: Some(16_384),
        purpose: Purpose::ImageEdit,
        effort: None,
        files: vec![inline(&style, "anBn"), inline(&image, "cG5n")],
        payer: None,
        route,
        end_user: None,
        session: None,
    }
}

#[test]
fn an_image_is_asked_for_with_its_prompt_shape_and_references_in_order() {
    let ask = MediaAsk {
        aspect_ratio: Some("16:9".into()),
        transparent: true,
        settings: json!({"quality": "high"}).as_object().cloned().unwrap(),
        ..MediaAsk::default()
    };
    let route = Route {
        only: Some(vec!["google-vertex".into()]),
        ignore: vec!["somewhere".into()],
        sort: Some(Sort::Speed),
        ..Route::default()
    };
    let request = editing(Some(route));
    let sent = serde_json::to_value(images_request(&request, &ask).unwrap()).unwrap();
    assert_eq!(
        sent,
        json!({
            "model": "google/nano-banana",
            "prompt": "Make the sky purple, in the second image's style.",
            "n": 1,
            "aspect_ratio": "16:9",
            "input_references": [
                {"type": "image_url", "image_url": {"url": "data:image/png;base64,cG5n"}},
                {"type": "image_url", "image_url": {"url": "data:image/jpeg;base64,anBn"}},
            ],
            "background": "transparent",
            "output_format": "png",
            "provider": {"only": ["google-vertex"], "ignore": ["somewhere"], "sort": "throughput"},
            "quality": "high",
        })
    );
    let plain = editing(None);
    let sent = serde_json::to_value(images_request(&plain, &MediaAsk::default()).unwrap());
    let sent = sent.unwrap();
    assert!(sent.get("aspect_ratio").is_none() && sent.get("provider").is_none());
    assert!(sent.get("background").is_none() && sent.get("output_format").is_none());
}

#[test]
fn filters_the_image_api_cannot_be_told_refuse_the_call() {
    let refused = [
        Route {
            zdr: true,
            ..Route::default()
        },
        Route {
            quantizations: vec!["fp8".into()],
            ..Route::default()
        },
        Route {
            max_price: Some(MaxPrice {
                input: Some(Nanos::new(1)),
                output: None,
            }),
            ..Route::default()
        },
    ];
    for route in refused {
        let request = editing(Some(route.clone()));
        let error = images_request(&request, &MediaAsk::default()).unwrap_err();
        assert!(
            matches!(&error, ProviderError::Unserved { reason, .. } if reason.contains("loosen")),
            "{route:?}: {error:?}"
        );
    }
}

/// What `request` and `ask` send OpenAI's own Images API: where, and its body.
fn sent_to_openai(request: &ModelRequest, ask: &MediaAsk) -> (String, Value) {
    let (url, body) = openai::request("https://api.openai.com/v1", request, ask).unwrap();
    (url, serde_json::from_slice(&body).unwrap())
}

#[test]
fn openai_s_own_api_edits_with_the_images_in_order_and_makes_from_a_prompt_alone() {
    let ask = MediaAsk {
        aspect_ratio: Some("16:9".into()),
        transparent: true,
        settings: json!({"quality": "high"}).as_object().cloned().unwrap(),
        ..MediaAsk::default()
    };
    let mut request = editing(None);
    request.model = "gpt-image-2.6-flare".into();
    let person = glave_ports::testing::an_end_user().unwrap();
    request.end_user = Some(person.clone());
    let (url, sent) = sent_to_openai(&request, &ask);
    assert_eq!(url, "https://api.openai.com/v1/images/edits");
    assert_eq!(
        sent,
        json!({
            "model": "gpt-image-2.6-flare",
            "prompt": "Make the sky purple, in the second image's style.",
            "n": 1,
            "images": [
                {"image_url": "data:image/png;base64,cG5n"},
                {"image_url": "data:image/jpeg;base64,anBn"},
            ],
            "size": "1536x1024",
            "background": "transparent",
            "output_format": "png",
            "safety_identifier": person.as_str(),
            "quality": "high",
        })
    );

    let Message::User { parts } = &mut request.messages[0] else {
        panic!("a person's message");
    };
    parts.truncate(1);
    request.end_user = None;
    let square = MediaAsk {
        aspect_ratio: Some("1:1".into()),
        ..MediaAsk::default()
    };
    let (url, sent) = sent_to_openai(&request, &square);
    assert_eq!(url, "https://api.openai.com/v1/images/generations");
    assert_eq!(
        sent,
        json!({
            "model": "gpt-image-2.6-flare",
            "prompt": "Make the sky purple, in the second image's style.",
            "n": 1,
            "size": "1024x1024",
        })
    );
    let (_, sent) = sent_to_openai(&request, &MediaAsk::default());
    assert!(sent.get("size").is_none(), "no shape asked, its own");
}

#[test]
fn the_gemini_api_is_asked_an_image_from_its_prompt_alone_in_base64() {
    const BASE: &str = "https://generativelanguage.googleapis.com/v1beta/openai";
    let mut request = editing(None);
    request.model = "gemini-nano-banana-2.1".into();
    request.purpose = Purpose::ImageGenerate;
    let wide = MediaAsk {
        aspect_ratio: Some("16:9".into()),
        ..MediaAsk::default()
    };
    let refused = gemini::request(BASE, &request, &wide).unwrap_err();
    assert!(
        matches!(&refused, ProviderError::Unserved { reason, .. } if reason.contains("words alone")),
        "never sent with images it would drop: {refused:?}"
    );
    let Message::User { parts } = &mut request.messages[0] else {
        panic!("a person's message");
    };
    parts.truncate(1);
    let (url, body) = gemini::request(BASE, &request, &wide).unwrap();
    assert_eq!(url, format!("{BASE}/images/generations"));
    let sent: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        sent,
        json!({
            "model": "gemini-nano-banana-2.1",
            "prompt": "Make the sky purple, in the second image's style.",
            "n": 1,
            "aspect_ratio": "16:9",
            "response_format": "b64_json",
            "extra_body": {"aspect_ratio": "16:9"},
        }),
        "the shape at the top, as the OpenAI SDKs send it, and in `extra_body`, as the docs do"
    );
    let (_, body) = gemini::request(BASE, &request, &MediaAsk::default()).unwrap();
    let unshaped: Value = serde_json::from_slice(&body).unwrap();
    assert!(unshaped.get("extra_body").is_none() && unshaped.get("aspect_ratio").is_none());
    let clear = MediaAsk {
        transparent: true,
        ..MediaAsk::default()
    };
    assert!(
        gemini::request(BASE, &request, &clear).is_err(),
        "none made"
    );
}

/// The size OpenAI's API is asked for an image of shape `ratio` from `model`.
fn size_at(model: &str, ratio: &str) -> String {
    let mut request = editing(None);
    request.model = model.into();
    let ask = MediaAsk {
        aspect_ratio: Some(ratio.into()),
        ..MediaAsk::default()
    };
    let (_, sent) = sent_to_openai(&request, &ask);
    sent["size"].as_str().unwrap().to_owned()
}

/// Every shape the image tools take, `auto` an edit's own.
const SHAPES: [&str; 9] = [
    "auto", "1:1", "2:3", "3:2", "3:4", "4:3", "9:16", "16:9", "21:9",
];

#[test]
fn a_model_the_reference_lists_no_size_of_its_own_for_is_asked_the_nearest_standard_one() {
    // The API reference lists sizes of any width and height for GPT Image 2 and 2.5 alone.
    assert_eq!(size_at("gpt-image-2.6-flare", "16:9"), "1536x1024");
    assert_eq!(size_at("gpt-image-1-mini", "9:16"), "1024x1536");
    assert_eq!(size_at("gpt-image-2.5-flare", "16:9"), "1536x864");
    for ratio in SHAPES {
        let size = size_at("gpt-image-2.6-sunburst", ratio);
        let standard = ["auto", "1024x1024", "1536x1024", "1024x1536"];
        assert!(standard.contains(&size.as_str()), "{ratio}: {size}");
    }
}

#[test]
fn every_shape_the_tools_take_is_a_size_openai_s_api_takes() {
    let request = editing(None);
    for ratio in SHAPES {
        let size = size_at("gpt-image-2.5-sunburst", ratio);
        if size == "auto" {
            continue;
        }
        let (width, height) = size.split_once('x').unwrap();
        let (width, height): (u32, u32) = (width.parse().unwrap(), height.parse().unwrap());
        // Its image generation guide: sides of multiples of 16, at most 3:1 either way, and
        // from 655,360 to 8,294,400 pixels; here none above 1536x1152.
        assert!(width % 16 == 0 && height % 16 == 0, "{ratio}: {size}");
        assert!(
            width.max(height) <= 3 * width.min(height),
            "{ratio}: {size}"
        );
        assert!(
            (655_360..=1536 * 1152).contains(&(width * height)),
            "{ratio}: {size}"
        );
        let (w, h) = ratio.split_once(':').unwrap();
        let (w, h): (f64, f64) = (w.parse().unwrap(), h.parse().unwrap());
        let off = (f64::from(width) / f64::from(height)) / (w / h) - 1.0;
        assert!(off.abs() < 0.01, "{ratio}: {size} is {off} off");
    }
    let odd = MediaAsk {
        aspect_ratio: Some("5:4".into()),
        ..MediaAsk::default()
    };
    let refused = openai::request("https://api.openai.com/v1", &request, &odd).unwrap_err();
    assert!(
        matches!(&refused, ProviderError::Unserved { reason, .. } if reason.contains("5:4")),
        "{refused:?}"
    );
}
