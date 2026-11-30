//! The client over real HTTP, against the fake server on 127.0.0.1: streaming, tool calls,
//! keys, and every way a provider can fail.

#[cfg(test)]
mod over_http {
    use glave_event::{Arguments, BlobRef, Part, StopReason};
    use glave_ports::auth::IDLE_TIMEOUT;
    use glave_ports::testing::{fake_secret, unreached};
    use glave_ports::{
        Failure, InlineFile, Message, ModelProvider, ModelRequest, ProviderError, ToolChoice,
        block_on,
    };
    use glave_provider_openai::fake::{FakeServer, Reply};
    use glave_provider_openai::{Config, OpenAiCompatible};
    use serde_json::json;

    fn provider(base_url: &str, key: Option<&str>) -> OpenAiCompatible {
        OpenAiCompatible::new(Config {
            base_url: base_url.to_owned(),
            auth: glave_ports::auth::Auth::bearer(key.map(str::to_owned)),
            provider: "fake".into(),
            idle_timeout: IDLE_TIMEOUT,
        })
        .unwrap()
    }

    fn request() -> ModelRequest {
        ModelRequest {
            model: "fake-model".into(),
            system: "Be brief.".into(),
            messages: vec![Message::User {
                parts: vec![Part::Text {
                    text: "hello".into(),
                }],
            }],
            tools: Vec::new(),
            tool_choice: ToolChoice::Auto,
            max_output_tokens: None,
            purpose: glave_ports::Purpose::Main,
            files: Vec::new(),
            effort: None,
            payer: None,
            route: None,
            end_user: None,
            session: None,
        }
    }

    fn ask(
        provider: &OpenAiCompatible,
    ) -> (Result<glave_ports::Completion, ProviderError>, String) {
        let mut live = String::new();
        let result = block_on!(provider.complete(&request(), &mut |delta| {
            if let glave_ports::Delta::Text(text) = delta {
                live.push_str(&text);
            }
        }));
        (result, live)
    }

    #[test]
    fn an_image_is_made_through_the_image_api_and_comes_back_with_its_cost() {
        let answer = json!({
            "created": 1_748_372_400,
            "data": [{"b64_json": "iVBORw0KGgo=", "media_type": "image/png"}],
            "usage": {"prompt_tokens": 12, "completion_tokens": 4175, "cost": 0.04},
        });
        let server = FakeServer::start(vec![
            Reply::Status(200, answer.to_string()),
            Reply::Status(
                502,
                json!({"error": {"message": "Generation failed"}}).to_string(),
            ),
            Reply::Status(
                200,
                json!({"data": [], "usage": {"cost": 0.04}}).to_string(),
            ),
        ])
        .unwrap();
        let provider = provider(server.url(), Some(&fake_secret("sk-or-")));
        let mut asked = request();
        asked.purpose = glave_ports::Purpose::ImageGenerate;
        let ask = glave_ports::MediaAsk {
            aspect_ratio: Some("3:2".into()),
            ..glave_ports::MediaAsk::default()
        };
        let made = block_on!(provider.make(&asked, &ask)).unwrap();
        assert_eq!(made.files.len(), 1);
        assert_eq!(made.files[0].data, "iVBORw0KGgo=");
        assert_eq!(made.files[0].media_type.as_deref(), Some("image/png"));
        let cost = made.completion.cost.unwrap();
        assert_eq!(cost.amount.nanos, glave_event::Nanos::new(40_000_000));
        assert_eq!(made.completion.usage.counts().output, 4175);
        let received = server.received();
        assert_eq!(received[0].line, "POST /v1/images");
        assert_eq!(received[0].body["prompt"], "hello");
        assert_eq!(received[0].body["aspect_ratio"], "3:2");
        let failed = block_on!(provider.make(&asked, &ask)).unwrap_err();
        assert!(
            failed.is_transient(),
            "a failed generation may pass: {failed:?}"
        );
        let empty = block_on!(provider.make(&asked, &ask)).unwrap();
        assert!(empty.files.is_empty(), "no image, and billed as it says");
        let billed = empty.completion.cost.unwrap().amount.nanos;
        assert_eq!(billed, glave_event::Nanos::new(40_000_000));
    }

    /// What OpenAI's own Images API answers: one PNG, the tokens it read, `images` of them an
    /// image's, and the tokens it made; no cost.
    fn openai_made(images: u64) -> Reply {
        let answer = json!({
            "created": 1_748_372_400,
            "background": "opaque",
            "data": [{"b64_json": "iVBORw0KGgo="}],
            "output_format": "png",
            "quality": "high",
            "size": "1024x1024",
            "usage": {
                "input_tokens": 50 + images,
                "input_tokens_details": {"text_tokens": 50, "image_tokens": images},
                "output_tokens": 6_240,
                "output_tokens_details": {"text_tokens": 0, "image_tokens": 6_240},
                "total_tokens": 6_290 + images,
            },
        });
        Reply::Status(200, answer.to_string())
    }

    /// `asked` as an edit of one image, sent in with it.
    fn editing(mut asked: ModelRequest) -> ModelRequest {
        let image = BlobRef {
            sha256: glave_ports::digest(b"png"),
            bytes: 3,
            media_type: "image/png".into(),
        };
        asked.purpose = glave_ports::Purpose::ImageEdit;
        asked.messages = vec![Message::User {
            parts: vec![
                Part::Text {
                    text: "Make the sky purple.".into(),
                },
                Part::File {
                    blob: image.clone(),
                    name: None,
                    resized: None,
                },
            ],
        }];
        asked.files = vec![InlineFile {
            sha256: image.sha256,
            media_type: image.media_type,
            data: "cG5n".into(),
        }];
        asked
    }

    /// OpenAI's own API, as the fake `server` stands in for it, asked with `key`.
    fn openai_at(server: &FakeServer, key: &str) -> OpenAiCompatible {
        OpenAiCompatible::new(Config {
            provider: "openai".into(),
            ..Config::for_url(server.url(), Some(key.to_owned())).unwrap()
        })
        .unwrap()
    }

    #[test]
    fn an_image_from_openai_that_says_nothing_of_what_it_used_or_what_it_is_counts_nothing_known() {
        let bare = json!({"created": 1, "data": [{"b64_json": "iVBORw0KGgo="}]});
        let server = FakeServer::start(vec![Reply::Status(200, bare.to_string())]).unwrap();
        let provider = openai_at(&server, &fake_secret("sk-"));
        let mut asked = request();
        asked.purpose = glave_ports::Purpose::ImageGenerate;
        let made = block_on!(provider.make(&asked, &glave_ports::MediaAsk::default())).unwrap();
        assert_eq!(made.files.len(), 1);
        assert_eq!(made.files[0].media_type, None, "left to its bytes to say");
        let usage = &made.completion.usage;
        assert_eq!(usage.counts(), glave_event::TokenCounts::default());
        assert!(
            usage.estimated(),
            "nothing known, which credits charge at its hold"
        );
        assert_eq!((made.images_in, made.completion.cost), (0, None));
    }

    #[test]
    fn the_gemini_api_makes_an_image_from_a_prompt_and_says_nothing_of_what_it_used() {
        // As a forum report of 2026-09-03 shows its answer: the image, its model, no usage.
        let drawn =
            json!({"data": [{"b64_json": "iVBORw0KGgo="}], "model": "gemini-nano-banana-2.1"});
        let server = FakeServer::start(vec![Reply::Status(200, drawn.to_string())]).unwrap();
        let key = fake_secret("AIza");
        let provider = OpenAiCompatible::new(Config {
            provider: "generativelanguage.googleapis.com".into(),
            ..Config::for_url(server.url(), Some(key.clone())).unwrap()
        })
        .unwrap();
        let mut asked = request();
        asked.model = "gemini-nano-banana-2.1".into();
        asked.purpose = glave_ports::Purpose::ImageGenerate;
        let ask = glave_ports::MediaAsk {
            aspect_ratio: Some("16:9".into()),
            ..glave_ports::MediaAsk::default()
        };
        let made = block_on!(provider.make(&asked, &ask)).unwrap();
        assert_eq!(made.files.len(), 1);
        assert_eq!(made.files[0].media_type, None, "left to its bytes to say");
        let usage = &made.completion.usage;
        assert_eq!(usage.counts(), glave_event::TokenCounts::default());
        assert_eq!(
            (made.images_in, made.completion.cost),
            (0, None),
            "nothing it used, which credits charge at its hold"
        );
        let received = server.received();
        assert_eq!(received[0].line, "POST /v1/images/generations");
        let sent = &received[0].body;
        assert_eq!(
            (&sent["aspect_ratio"], &sent["response_format"]),
            (&json!("16:9"), &json!("b64_json"))
        );
        assert_eq!(sent["extra_body"], json!({"aspect_ratio": "16:9"}));
        let bearer = format!("Bearer {key}");
        assert!(
            received[0].authorization.as_deref() == Some(bearer.as_str()),
            "Google's key, as a bearer token"
        );
    }

    #[test]
    fn openai_s_own_images_api_makes_and_edits_saying_the_images_read_apart_and_no_cost() {
        let refused = json!({"error": {
            "message": "Your request was rejected by the safety system.",
            "type": "image_generation_user_error",
            "param": null,
            "code": "moderation_blocked",
        }});
        let server = FakeServer::start(vec![
            openai_made(0),
            openai_made(6_000),
            Reply::Status(400, refused.to_string()),
        ])
        .unwrap();
        let key = fake_secret("sk-");
        let provider = openai_at(&server, &key);
        let mut asked = request();
        asked.model = "gpt-image-2.6-flare".into();
        asked.purpose = glave_ports::Purpose::ImageGenerate;
        let ask = glave_ports::MediaAsk {
            aspect_ratio: Some("1:1".into()),
            ..glave_ports::MediaAsk::default()
        };
        let made = block_on!(provider.make(&asked, &ask)).unwrap();
        assert_eq!(made.files.len(), 1);
        assert_eq!(made.files[0].media_type.as_deref(), Some("image/png"));
        let counts = made.completion.usage.counts();
        assert_eq!(
            (counts.input, counts.output, made.images_in),
            (50, 6_240, 0)
        );
        assert_eq!(made.completion.cost, None, "the list prices it");

        // An edit sends its image in, transparent as a PNG, through the edits endpoint.
        let asked = editing(asked);
        let clear = glave_ports::MediaAsk {
            aspect_ratio: Some("auto".into()),
            transparent: true,
            ..glave_ports::MediaAsk::default()
        };
        let edited = block_on!(provider.make(&asked, &clear)).unwrap();
        let counts = edited.completion.usage.counts();
        assert_eq!((counts.input, edited.images_in), (6_050, 6_000));

        // A refusal says why, in OpenAI's words, and is not tried again elsewhere.
        let failed = block_on!(provider.make(&asked, &clear)).unwrap_err();
        assert!(!failed.is_transient(), "{failed:?}");
        assert!(
            failed.to_string().contains("rejected by the safety system"),
            "{failed}"
        );

        let received = server.received();
        assert_eq!(received[0].line, "POST /v1/images/generations");
        assert_eq!(received[0].body["size"], "1024x1024");
        assert!(received[0].body.get("images").is_none());
        assert_eq!(received[1].line, "POST /v1/images/edits");
        let sent = &received[1].body;
        assert_eq!(
            sent["images"],
            json!([{"image_url": "data:image/png;base64,cG5n"}])
        );
        assert_eq!(
            (&sent["background"], &sent["output_format"], &sent["size"]),
            (&json!("transparent"), &json!("png"), &json!("auto"))
        );
        let bearer = format!("Bearer {key}");
        assert!(
            received
                .iter()
                .all(|r| r.authorization.as_deref() == Some(&bearer))
        );
    }

    #[test]
    fn a_streamed_answer_arrives_live_and_whole() {
        let server = FakeServer::start(vec![Reply::text("hi there")]).unwrap();
        let key = fake_secret("sk-");
        let (result, live) = ask(&provider(server.url(), Some(&key)));
        let completion = result.unwrap();
        assert_eq!(live, "hi there");
        assert_eq!(
            completion.parts,
            vec![Part::Text {
                text: "hi there".into()
            }]
        );
        assert_eq!(completion.stop, StopReason::EndTurn);
        assert_eq!(completion.usage.counts().input, 100);
        let received = server.received();
        assert_eq!(received.len(), 1);
        let bearer = format!("Bearer {key}");
        assert_eq!(received[0].authorization.as_deref(), Some(bearer.as_str()));
        assert_eq!(received[0].body["model"], "fake-model");
        assert_eq!(received[0].body["stream"], true);
    }

    #[test]
    fn anthropic_models_through_openrouter_ask_for_caching() {
        let server = FakeServer::start(vec![Reply::text("ok"), Reply::text("ok")]).unwrap();
        let openrouter = OpenAiCompatible::new(Config {
            base_url: server.url().to_owned(),
            auth: glave_ports::auth::Auth::None,
            provider: "openrouter".into(),
            idle_timeout: IDLE_TIMEOUT,
        })
        .unwrap();
        let mut anthropic = request();
        anthropic.model = "anthropic/claude-haiku-5.5".into();
        block_on!(openrouter.complete(&anthropic, &mut |_| {})).unwrap();
        block_on!(openrouter.complete(&request(), &mut |_| {})).unwrap();
        let received = server.received();
        assert_eq!(
            received[0].body["cache_control"],
            json!({"type": "ephemeral"})
        );
        assert!(received[1].body.get("cache_control").is_none());
    }

    #[test]
    fn no_key_means_no_authorization_header() {
        let server = FakeServer::start(vec![Reply::text("ok")]).unwrap();
        let (result, _) = ask(&provider(server.url(), None));
        assert!(result.is_ok());
        assert_eq!(server.received()[0].authorization, None);
    }

    fn with_auth(base_url: &str, auth: glave_ports::auth::Auth) -> OpenAiCompatible {
        OpenAiCompatible::new(Config {
            base_url: base_url.to_owned(),
            auth,
            provider: "fake".into(),
            idle_timeout: IDLE_TIMEOUT,
        })
        .unwrap()
    }

    #[test]
    fn a_key_goes_in_the_header_the_provider_wants() {
        use glave_ports::auth::{Auth, KeyHeader};
        let server = FakeServer::start(vec![Reply::text("ok")]).unwrap();
        let (result, _) = ask(&with_auth(
            server.url(),
            Auth::key(KeyHeader::ApiKey, "az-key"),
        ));
        assert!(result.is_ok());
        let received = &server.received()[0];
        assert_eq!(received.authorization, None);
        assert!(
            received
                .headers
                .contains(&("api-key".to_owned(), "az-key".to_owned()))
        );
    }

    /// Signs each request with its method and body length, as a cloud's signer would.
    struct Signer;

    impl glave_ports::auth::RequestSigner for Signer {
        fn authorize<'a>(
            &'a self,
            request: &'a glave_ports::auth::Outgoing<'a>,
        ) -> glave_ports::BoxFuture<
            'a,
            Result<Vec<glave_ports::auth::Header>, glave_ports::auth::AuthError>,
        > {
            Box::pin(async move {
                assert!(request.url.ends_with("/chat/completions"));
                Ok(vec![glave_ports::auth::Header {
                    name: "authorization".into(),
                    value: glave_ports::auth::Secret::new(format!(
                        "Signed {} {}",
                        request.method,
                        request.body.len()
                    )),
                }])
            })
        }

        fn describe(&self) -> String {
            "a test signer".into()
        }
    }

    /// Credentials that cannot be had.
    struct Missing;

    impl glave_ports::auth::RequestSigner for Missing {
        fn authorize<'a>(
            &'a self,
            _request: &'a glave_ports::auth::Outgoing<'a>,
        ) -> glave_ports::BoxFuture<
            'a,
            Result<Vec<glave_ports::auth::Header>, glave_ports::auth::AuthError>,
        > {
            Box::pin(async {
                Err(glave_ports::auth::AuthError::refused(
                    "the token file /var/run/token is missing",
                ))
            })
        }

        fn describe(&self) -> String {
            "a missing token".into()
        }
    }

    #[test]
    fn changing_credentials_sign_each_request_or_say_why_they_cannot() {
        use std::sync::Arc;
        let server = FakeServer::start(vec![Reply::text("ok")]).unwrap();
        let signed = with_auth(
            server.url(),
            glave_ports::auth::Auth::Changing(Arc::new(Signer)),
        );
        assert!(ask(&signed).0.is_ok());
        let authorization = server.received()[0].authorization.clone().unwrap();
        let length: usize = authorization
            .strip_prefix("Signed POST ")
            .unwrap()
            .parse()
            .unwrap();
        assert!(
            length > 100,
            "the signer saw the whole body: {length} bytes"
        );
        let missing = with_auth(
            server.url(),
            glave_ports::auth::Auth::Changing(Arc::new(Missing)),
        );
        let error = ask(&missing).0.unwrap_err();
        assert_eq!(error.failure(), Failure::Refused);
        assert!(error.to_string().contains("token file"), "{error}");
        assert_eq!(
            server.received().len(),
            1,
            "nothing is sent without credentials"
        );
    }

    #[test]
    fn tool_calls_come_back_assembled() {
        let arguments = json!({"path": "notes.md", "content": "hi"});
        let server =
            FakeServer::start(vec![Reply::tool_call("toolu_1", "write", &arguments)]).unwrap();
        let (result, _) = ask(&provider(server.url(), None));
        let completion = result.unwrap();
        assert_eq!(completion.stop, StopReason::ToolUse);
        assert_eq!(completion.tool_calls.len(), 1);
        let call = &completion.tool_calls[0];
        assert_eq!(call.tool, "write");
        assert_eq!(call.provider_call_id.as_deref(), Some("toolu_1"));
        assert!(matches!(&call.arguments, Arguments::Json(map) if map["path"] == "notes.md"));
    }

    #[test]
    fn an_error_status_keeps_its_code_and_the_message_alone() {
        let long = "x".repeat(5_000);
        let server = FakeServer::start(vec![
            Reply::Status(
                401,
                r#"{"error":{"message":"Missing Authentication header","code":401}}"#.into(),
            ),
            Reply::Status(500, long),
            // Vertex AI's, for Gemini there.
            Reply::Status(
                404,
                r#"[{"error":{"code":404,"message":"Publisher Model gemini-nope not found.","status":"NOT_FOUND"}}]"#.into(),
            ),
        ])
        .unwrap();
        let provider = provider(server.url(), None);
        match ask(&provider).0 {
            Err(ProviderError::Http { status, body }) => {
                assert_eq!(status, 401);
                assert_eq!(body, "Missing Authentication header", "not raw JSON");
            }
            other => panic!("expected HTTP 401, got {other:?}"),
        }
        match ask(&provider).0 {
            Err(ProviderError::Http { status, body }) => {
                assert_eq!(status, 500);
                assert_eq!(body.chars().count(), 500, "a long body is cut short");
            }
            other => panic!("expected HTTP 500, got {other:?}"),
        }
        assert_eq!(
            ask(&provider).0.unwrap_err(),
            ProviderError::Http {
                status: 404,
                body: "Publisher Model gemini-nope not found.".into()
            },
            "not raw JSON"
        );
    }

    #[test]
    fn a_key_the_server_repeats_never_shows_in_a_listing_s_error() {
        let key = fake_secret("sk-");
        let said = format!(r#"{{"error":{{"message":"Incorrect API key provided: {key}."}}}}"#);
        let server = FakeServer::start(vec![Reply::Status(401, said)]).unwrap();
        let provider = provider(server.url(), Some(&key));
        let error = block_on!(provider.get("models")).unwrap_err();
        assert!(!format!("{error} {error:?}").contains(&key), "{error:?}");
        assert!(
            error
                .to_string()
                .contains("Incorrect API key provided: [redacted]."),
            "{error}"
        );
    }

    #[test]
    fn an_unreachable_provider_is_unreached_and_billed_nothing() {
        // Port 1: a privileged port nothing listens on, and never one of the ephemeral ports the
        // other tests' fake servers take. A port bound and released here could be taken by one
        // of them before the request, which then answers it.
        let (result, _) = ask(&provider("http://127.0.0.1:1/v1", None));
        unreached(result, "refused").unwrap();
    }

    #[test]
    fn a_connection_that_never_opens_is_the_provider_unreached_not_silent() {
        // A listener that never accepts: the system completes the TCP handshake and nothing
        // answers TLS's, so the connection never opens. The paused clock jumps to the limit.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let provider = provider(
            &format!("https://{}/v1", listener.local_addr().unwrap()),
            None,
        );
        let result = block_on!(async {
            tokio::time::pause();
            provider.complete(&request(), &mut |_| {}).await
        });
        unreached(result, "no connection to 127.0.0.1 within 10 seconds").unwrap();
    }

    #[test]
    fn a_stream_that_never_finishes_is_not_a_finished_answer() {
        let server = FakeServer::start(vec![Reply::Stream(vec![json!(
            {"choices": [{"index": 0, "delta": {"content": "half an ans"}}]}
        )])])
        .unwrap();
        let (result, live) = ask(&provider(server.url(), None));
        assert_eq!(live, "half an ans");
        let completion = result.unwrap();
        assert_eq!(completion.stop, StopReason::Interrupted);
        assert!(completion.usage.estimated(), "no usage was reported");
    }

    #[test]
    fn a_malformed_chunk_is_a_protocol_error() {
        let server = FakeServer::start(vec![Reply::Stream(vec![json!("not a chunk")])]).unwrap();
        let (result, _) = ask(&provider(server.url(), None));
        assert!(
            matches!(result, Err(ProviderError::Protocol(_))),
            "{result:?}"
        );
    }

    #[test]
    fn a_listing_is_asked_with_the_key_and_read_as_json() {
        let listed = r#"{"object":"list","data":[{"id":"gpt-test","created":1}]}"#;
        let server = FakeServer::start(vec![
            Reply::Status(200, listed.into()),
            Reply::Status(401, r#"{"error":{"message":"Incorrect API key"}}"#.into()),
        ])
        .unwrap();
        let key = fake_secret("sk-");
        let provider = provider(server.url(), Some(&key));
        let models = block_on!(provider.get("models")).unwrap();
        assert_eq!(models["data"][0]["id"], "gpt-test");
        let refused = block_on!(provider.get("/models")).unwrap_err();
        assert_eq!(refused.failure(), Failure::Refused);
        let received = server.received();
        assert_eq!(received[0].line, "GET /v1/models");
        let bearer = format!("Bearer {key}");
        assert_eq!(received[0].authorization.as_deref(), Some(bearer.as_str()));
        assert!(!format!("{refused:?}").contains(&key));
    }
}

#[cfg(test)]
mod conformance {
    use glave_ports::auth::IDLE_TIMEOUT;
    use glave_ports::conformance::{Script, model_provider};
    use glave_ports::{auth::Auth, block_on};
    use glave_provider_openai::fake::{FakeServer, Reply};
    use glave_provider_openai::{Config, OpenAiCompatible};
    use serde_json::{Value, json};

    fn delta(delta: &Value) -> Value {
        json!({"id": "gen-fake", "model": "fake-model", "choices": [{"index": 0, "delta": delta}]})
    }

    fn text(pieces: &[&str]) -> Vec<Value> {
        pieces
            .iter()
            .map(|piece| delta(&json!({"content": piece})))
            .collect()
    }

    fn finish(usage: bool) -> Value {
        let mut last = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]});
        if usage {
            last["usage"] = json!({"prompt_tokens": 100, "completion_tokens": 10});
        }
        last
    }

    fn mystery() -> Value {
        json!({"error": {"message": "something nobody named", "code": "mystery"}})
    }

    /// The suite's scripts in OpenAI's chat completions stream.
    fn reply(script: Script, key: &str) -> Reply {
        match script {
            Script::Answer {
                reasoning,
                text: said,
            } => {
                let mut chunks: Vec<Value> = reasoning
                    .iter()
                    .map(|piece| delta(&json!({"reasoning_content": piece})))
                    .collect();
                chunks.extend(text(said));
                chunks.push(finish(true));
                Reply::Stream(chunks)
            }
            Script::Unmetered { text: said } => {
                let mut chunks = text(said);
                chunks.push(finish(false));
                Reply::Stream(chunks)
            }
            Script::ErrorFirst => {
                Reply::Stream(vec![delta(&json!({"role": "assistant"})), mystery()])
            }
            Script::ErrorAfter { text: said } => {
                let mut chunks = text(&[said]);
                chunks.push(mystery());
                Reply::Stream(chunks)
            }
            // The protocol has no word for an overload mid-stream: the connection drops.
            Script::TransientAfter { text: said } => Reply::Broken(text(&[said])),
            Script::Silence => Reply::Stall,
            Script::Refusal => Reply::Status(
                401,
                json!({"error": {"message": format!("Incorrect API key provided: {key}.")}})
                    .to_string(),
            ),
        }
    }

    #[test]
    fn the_provider_passes_the_model_provider_suite() {
        let verdict = block_on!(model_provider(|script, key| {
            let server = FakeServer::start(vec![reply(script, key)]).map_err(|e| e.to_string())?;
            let provider = OpenAiCompatible::new(Config {
                base_url: server.url().to_owned(),
                auth: Auth::bearer(Some(key.to_owned())),
                provider: "fake".into(),
                idle_timeout: IDLE_TIMEOUT,
            })
            .map_err(|e| e.to_string())?;
            Ok((provider, server))
        }));
        assert_eq!(verdict, Ok(()));
    }
}
