use glave_event::{At, Nanos, Secret, TokenPrice};
use glave_ports::testing::{any_secret, fake_secret};
use glave_ports::{ModelProvider as _, Purpose};

use super::*;

/// A lineup whose settings choose `model` at `url`, named `provider`.
fn lineup(url: &str, provider: &str, model: &str) -> Lineup {
    let mut config =
        glave_provider_openai::Config::for_url(url, Some(fake_secret("sk-or-"))).unwrap();
    provider.clone_into(&mut config.provider);
    Lineup {
        configured: Some(Endpoint {
            local: false,
            provider: config,
            claude: None,
            model: model.to_owned(),
            at: None,
            key_from: "",
        }),
        judge: Judge::Main,
        judge_from: Source::Default,
        main_from: None,
        entries: Vec::new(),
        entries_from: Source::Default,
        constraints: Constraints::default(),
        credits: false,
        prices: Vec::new(),
        makers: Vec::new(),
        makers_first: false,
        idle: None,
    }
}

const OPENROUTER: &str = "https://openrouter.ai/api/v1";

const DEEPINFRA: &str = "https://api.deepinfra.com/v1/openai";

const GOOGLE: &str = "https://generativelanguage.googleapis.com/v1beta/openai";

#[test]
fn only_openrouter_itself_is_the_servers_own_account() {
    let own = lineup(OPENROUTER, "openrouter", "m").own_account().unwrap();
    assert!(own.key.expose().starts_with("sk-or-"));
    assert_eq!(own.models, ["m"]);
    assert!(
        lineup("https://keys.example.com/v1", "openrouter", "m")
            .own_account()
            .is_none(),
        "a key named for OpenRouter never goes elsewhere for a catalog"
    );
    assert!(lineup(OPENROUTER, "other", "m").own_account().is_none());
}

#[test]
fn the_whole_catalog_is_offered_only_where_people_pay_and_no_models_are_named() {
    let mut plain = lineup(OPENROUTER, "openrouter", "m");
    assert!(plain.offers("m", "m") && !plain.offers("n", "m"));
    plain.credits = true;
    assert!(plain.offers("n", "m"));
    plain.entries = vec![ModelEntry {
        id: "n".to_owned(),
        name: None,
    }];
    assert!(plain.offers("n", "m") && plain.offers("m", "m") && !plain.offers("o", "m"));
}

/// $1 a million tokens in and $2 out, the cache unpriced apart: what [`catalog`] and
/// [`payer_s`](crate::gateway::tests::payer_s) price a model at.
const ONE_IN_TWO_OUT: TokenPrice = TokenPrice {
    input: Nanos::new(1_000_000_000),
    output: Nanos::new(2_000_000_000),
    cache_read: None,
};

/// The catalog of the service of `kind` at `url`, listing `models`, each priced when `priced`.
fn catalog(kind: ProviderKind, url: Option<&str>, models: &[&str], priced: bool) -> Catalog {
    let card = |id: &&str| {
        let mut card = CatalogModel::new(*id);
        card.price = priced.then_some(ONE_IN_TWO_OUT);
        card
    };
    Catalog {
        kind,
        url: url.map(str::to_owned),
        listed: At::from(jiff::Timestamp::UNIX_EPOCH),
        models: models.iter().map(card).collect(),
        images: Vec::new(),
        providers: Vec::new(),
    }
}

/// The ids `lineup` offers with `catalogs`, the default first.
fn offered(lineup: &Lineup, catalogs: &[Catalog]) -> Vec<String> {
    let built = lineup.build(&[], catalogs).unwrap();
    built
        .models
        .offered
        .into_iter()
        .map(|model| model.id)
        .collect()
}

/// A lineup whose settings choose no model, with the server's own accounts at the makers
/// `variables` hold keys for.
fn makers(variables: &[&str]) -> Lineup {
    let mut makers = lineup(OPENROUTER, "openrouter", "m");
    makers.configured = None;
    makers.makers = services::makers(&|name| variables.contains(&name).then(any_secret));
    makers
}

#[test]
fn the_server_s_makers_are_offered_as_a_person_s_accounts_and_only_priced_models_with_credits() {
    // As the makers list them: no prices. glave's own list prices four of them.
    let catalogs = [
        catalog(
            ProviderKind::Anthropic,
            None,
            &["claude-sonnet-5-5", "claude-unpriced-9"],
            false,
        ),
        catalog(
            ProviderKind::Openai,
            None,
            &["gpt-unpriced-9", "gpt-6-luna"],
            false,
        ),
        catalog(
            ProviderKind::Compatible,
            Some(DEEPINFRA),
            &["deepseek-ai/DeepSeek-V4.1-Flash-1017", "acme/unpriced"],
            false,
        ),
        catalog(
            ProviderKind::Compatible,
            Some(GOOGLE),
            &["gemini-4-hydrogen", "gemini-unpriced-9"],
            false,
        ),
    ];
    let keys = [
        "GLAVE_ANTHROPIC_KEY",
        "GLAVE_OPENAI_KEY",
        "GLAVE_DEEPINFRA_KEY",
        "GLAVE_GOOGLE_KEY",
    ];
    let mut all = makers(&keys);
    assert_eq!(
        offered(&all, &catalogs),
        [
            "claude-sonnet-5-5",
            "claude-unpriced-9",
            "gpt-unpriced-9",
            "gpt-6-luna",
            "gemini-4-hydrogen",
            "gemini-unpriced-9",
            "deepseek-ai/DeepSeek-V4.1-Flash-1017",
            "acme/unpriced",
        ],
        "where no credits are kept, every model, priced or not"
    );
    all.credits = true;
    assert_eq!(
        offered(&all, &catalogs),
        [
            "claude-sonnet-5-5",
            "gpt-6-luna",
            "gemini-4-hydrogen",
            "deepseek-ai/DeepSeek-V4.1-Flash-1017",
        ],
        "where credits are kept, those the price list prices"
    );
    let built = all.build(&[], &catalogs).unwrap();
    let default = Some(("claude-sonnet-5-5".to_owned(), "anthropic".to_owned()));
    assert_eq!(built.models.default, default, "the first account's first");
    let gateway = built.gateway.unwrap();
    for model in ["gpt-6-luna", "gemini-4-hydrogen"] {
        let target = &gateway.routes().for_model(Purpose::Main, model)[0];
        let price = target.price.as_ref().map(|price| price.list.as_str());
        assert!(
            price.is_some_and(|list| list.starts_with("glave ")),
            "{model}: {price:?}"
        );
    }
    let hydrogen = &gateway
        .routes()
        .for_model(Purpose::Main, "gemini-4-hydrogen")[0];
    assert_eq!(
        hydrogen.name,
        "generativelanguage.googleapis.com/gemini-4-hydrogen"
    );

    // One key alone works: its maker's first priced model is the default.
    let mut one = makers(&["GLAVE_OPENAI_KEY"]);
    one.credits = true;
    assert_eq!(offered(&one, &catalogs), ["gpt-6-luna"]);
}

/// What `model/list` says `model` costs, as `lineup` offers it with `catalogs`.
fn price_of(lineup: &Lineup, catalogs: &[Catalog], model: &str) -> Option<TokenPrice> {
    listed(lineup, catalogs, model).price
}

/// `model`'s entry in `model/list`, as `lineup` offers it with `catalogs`.
fn listed(lineup: &Lineup, catalogs: &[Catalog], model: &str) -> ModelInfo {
    let offered = lineup.build(&[], catalogs).unwrap().models.offered;
    offered.into_iter().find(|info| info.id == model).unwrap()
}

/// OpenAI's catalog as it lists GPT-6 Luna: with no price.
fn luna_at_openai() -> [Catalog; 1] {
    [catalog(ProviderKind::Openai, None, &["gpt-6-luna"], false)]
}

/// GPT-6 Luna at OpenAI, as glave's list has it from OpenAI's page: $0.10 a million tokens in,
/// $0.01 from the cache, $0.50 out.
const LUNA: TokenPrice = TokenPrice {
    input: Nanos::new(100_000_000),
    output: Nanos::new(500_000_000),
    cache_read: Some(Nanos::new(10_000_000)),
};

#[test]
fn model_list_says_the_price_glave_s_list_prices_a_call_at() {
    let luna = makers(&["GLAVE_OPENAI_KEY"]);
    assert_eq!(price_of(&luna, &luna_at_openai(), "gpt-6-luna"), Some(LUNA));
}

#[test]
fn model_list_says_the_price_the_server_s_settings_set_over_glave_s_list() {
    let mut luna = makers(&["GLAVE_OPENAI_KEY"]);
    luna.prices = vec![crate::gateway::tests::payer_s("openai", "gpt-6-luna")];
    let price = price_of(&luna, &luna_at_openai(), "gpt-6-luna");
    assert_eq!(price, Some(ONE_IN_TWO_OUT));
}

#[test]
fn model_list_says_the_price_the_service_s_catalog_prices_a_call_at() {
    let routed = lineup(OPENROUTER, "openrouter", "vendor/main");
    let openrouter = [catalog(
        ProviderKind::Openrouter,
        None,
        &["vendor/main"],
        true,
    )];
    let price = price_of(&routed, &openrouter, "vendor/main");
    assert_eq!(price, Some(ONE_IN_TWO_OUT));
}

#[test]
fn model_list_says_the_price_of_the_target_a_call_is_held_at_where_credits_are_kept() {
    // The settings' server, which nothing prices, before the server's own account at OpenAI.
    let mut luna = makers(&["GLAVE_OPENAI_KEY"]);
    luna.configured = lineup_endpoint("https://models.example.com/v1", "other", "gpt-6-luna");
    let built = luna.build(&[], &luna_at_openai()).unwrap();
    let main = built
        .gateway
        .as_ref()
        .unwrap()
        .routes()
        .targets(Purpose::Main);
    let tried: Vec<&str> = main.iter().map(|target| target.name.as_str()).collect();
    assert_eq!(tried, ["other/gpt-6-luna", "openai/gpt-6-luna"]);
    assert_eq!(
        price_of(&luna, &luna_at_openai(), "gpt-6-luna"),
        None,
        "a call goes to the first, which has none"
    );
    luna.credits = true;
    assert_eq!(
        price_of(&luna, &luna_at_openai(), "gpt-6-luna"),
        Some(LUNA),
        "a call passes over the first, which can't be held, for OpenAI"
    );
}

#[test]
fn model_list_says_no_price_for_a_model_on_this_computer_that_nothing_prices() {
    let mut laptop = choosing("gemma4:12b");
    laptop.configured.as_mut().unwrap().local = true;
    let catalogs = makers_catalogs();
    let built = laptop.build(&[], &catalogs).unwrap();
    let main = &built
        .gateway
        .as_ref()
        .unwrap()
        .routes()
        .targets(Purpose::Main)[0];
    assert!(main.price.is_some(), "its receipts say $0.00");
    assert_eq!(price_of(&laptop, &catalogs, "gemma4:12b"), None);
    laptop.credits = true;
    assert_eq!(price_of(&laptop, &catalogs, "gemma4:12b"), None);
}

#[test]
fn a_model_a_maker_and_the_server_s_openrouter_both_serve_is_tried_at_the_maker_first() {
    let mut both = lineup(OPENROUTER, "openrouter", "vendor/main");
    both.credits = true;
    let keys = [
        "GLAVE_OPENAI_KEY",
        "GLAVE_DEEPINFRA_KEY",
        "GLAVE_GOOGLE_KEY",
    ];
    both.makers = services::makers(&|name| keys.contains(&name).then(any_secret));
    let routed = [
        "vendor/main",
        "openai/gpt-6-luna",
        "google/gemini-4-hydrogen",
        "z-ai/glm-5.3",
    ];
    let catalogs = [
        catalog(ProviderKind::Openrouter, None, &routed, true),
        catalog(ProviderKind::Openai, None, &["gpt-6-luna"], false),
        catalog(
            ProviderKind::Compatible,
            Some(DEEPINFRA),
            &["zai-org/GLM-5.3"],
            false,
        ),
        catalog(
            ProviderKind::Compatible,
            Some(GOOGLE),
            &["gemini-4-hydrogen"],
            false,
        ),
    ];
    let gateway = both.build(&[], &catalogs).unwrap().gateway.unwrap();
    let main = gateway.routes().targets(Purpose::Main);
    assert_eq!(
        main[0].name, "openrouter/vendor/main",
        "the settings' model first"
    );
    let tried = |model: &str| -> Vec<String> {
        let targets = gateway.routes().for_model(Purpose::Main, model);
        targets.iter().map(|target| target.name.clone()).collect()
    };
    // A maker's own API before the router, OpenAI's and Google's alike; the router before
    // DeepInfra, which hosts others' models.
    assert_eq!(
        tried("gpt-6-luna"),
        ["openai/gpt-6-luna", "openrouter/openai/gpt-6-luna"]
    );
    assert_eq!(
        tried("gemini-4-hydrogen"),
        [
            "generativelanguage.googleapis.com/gemini-4-hydrogen",
            "openrouter/google/gemini-4-hydrogen"
        ]
    );
    assert_eq!(
        tried("z-ai/glm-5.3"),
        [
            "openrouter/z-ai/glm-5.3",
            "api.deepinfra.com/zai-org/GLM-5.3"
        ]
    );
}

/// The makers' catalogs as they list them: Anthropic's two Claude models, OpenAI's two GPT.
fn makers_catalogs() -> [Catalog; 2] {
    [
        catalog(
            ProviderKind::Anthropic,
            None,
            &["claude-sonnet-5-5", "claude-haiku-5-5"],
            false,
        ),
        catalog(
            ProviderKind::Openai,
            None,
            &["gpt-6.1-sol", "gpt-6-luna"],
            false,
        ),
    ]
}

/// The name of the target `purpose`'s call for `model` goes to first.
fn first_for(built: &Built, purpose: Purpose, model: &str) -> String {
    let gateway = built.gateway.as_ref().unwrap();
    gateway.routes().for_model(purpose, model)[0].name.clone()
}

#[test]
fn the_judge_and_the_models_the_settings_name_are_reached_at_the_account_that_serves_them() {
    let mut both = makers(&["GLAVE_ANTHROPIC_KEY", "GLAVE_OPENAI_KEY"]);
    both.credits = true;
    both.judge = Judge::Model("gpt-6-luna".into());
    both.entries = vec![ModelEntry {
        id: "gpt-6.1-sol".into(),
        name: Some("Sol".into()),
    }];
    let catalogs = makers_catalogs();
    let built = both.build(&[], &catalogs).unwrap();
    // The default is Anthropic's; the judge's model and Sol are OpenAI's, never Anthropic's.
    assert_eq!(
        first_for(&built, Purpose::Main, "claude-sonnet-5-5"),
        "anthropic/claude-sonnet-5-5"
    );
    assert_eq!(
        first_for(&built, Purpose::Judge, "gpt-6-luna"),
        "openai/gpt-6-luna"
    );
    assert_eq!(
        first_for(&built, Purpose::Main, "gpt-6.1-sol"),
        "openai/gpt-6.1-sol"
    );
    let ids: Vec<&str> = built.models.offered.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
            "gpt-6.1-sol",
            "gpt-6-luna"
        ],
        "each priced, so each offered where credits are kept"
    );
    let sol = built.models.offered.iter().find(|m| m.id == "gpt-6.1-sol");
    let named = sol.map(|model| model.name.as_str());
    assert_eq!(named, Some("Sol"), "named as the settings name it");
}

/// A lineup whose settings choose `model` in `GLAVE_MODEL` and name no server, so its endpoint
/// is `GLAVE_BASE_URL`'s default, Ollama on this computer, beside the server's own accounts at
/// Anthropic and OpenAI.
fn choosing(model: &str) -> Lineup {
    let mut lineup = makers(&["GLAVE_ANTHROPIC_KEY", "GLAVE_OPENAI_KEY"]);
    lineup.configured = lineup_endpoint("http://localhost:11434/v1", "ollama", model);
    lineup.makers_first = true;
    lineup.main_from = Some(Source::Env("GLAVE_MODEL"));
    lineup
}

/// The endpoint of `model` at `url`, named `provider`, as [`lineup`] makes one.
fn lineup_endpoint(url: &str, provider: &str, model: &str) -> Option<Endpoint> {
    lineup(url, provider, model).configured
}

/// The default `lineup` builds with `catalogs`: its model and service.
fn default_of(lineup: &Lineup, catalogs: &[Catalog]) -> Option<(String, String)> {
    lineup.build(&[], catalogs).unwrap().models.default
}

#[test]
fn the_model_the_settings_choose_is_the_default_at_the_server_s_account_that_serves_it() {
    let mut luna = choosing("gpt-6-luna");
    luna.idle = Some(Duration::from_secs(7));
    let catalogs = makers_catalogs();
    let built = luna.build(&[], &catalogs).unwrap();
    let default = Some(("gpt-6-luna".to_owned(), "openai".to_owned()));
    assert_eq!(built.models.default, default);
    assert_eq!(
        first_for(&built, Purpose::Main, "gpt-6-luna"),
        "openai/gpt-6-luna"
    );
    let endpoint = built.endpoint.unwrap();
    assert_eq!(endpoint.key_from, "GLAVE_OPENAI_KEY");
    assert_eq!(
        endpoint.provider.idle_timeout.as_secs(),
        7,
        "GLAVE_IDLE_TIMEOUT"
    );
}

#[test]
fn a_gemini_the_settings_choose_is_the_default_at_the_server_s_google_account() {
    let mut hydrogen = choosing("gemini-4-hydrogen");
    hydrogen.makers = services::makers(&|name| (name == "GLAVE_GOOGLE_KEY").then(any_secret));
    let google = [catalog(
        ProviderKind::Compatible,
        Some(GOOGLE),
        &["gemini-4-neon", "gemini-4-hydrogen"],
        false,
    )];
    let built = hydrogen.build(&[], &google).unwrap();
    let default = Some((
        "gemini-4-hydrogen".to_owned(),
        "generativelanguage.googleapis.com".to_owned(),
    ));
    assert_eq!(built.models.default, default, "never Ollama's, nor Neon");
    let endpoint = built.endpoint.unwrap();
    assert_eq!(endpoint.key_from, "GLAVE_GOOGLE_KEY");
    assert_eq!(endpoint.model, "gemini-4-hydrogen");
}

#[test]
fn a_dated_id_a_maker_lists_serves_the_model_the_settings_name_without_its_date() {
    let dated = [catalog(
        ProviderKind::Anthropic,
        None,
        &["claude-opus-5-5-20261101", "claude-haiku-5-5-20261007"],
        false,
    )];
    let mut haiku = choosing("claude-haiku-5-5");
    haiku.credits = true;
    let default = Some((
        "claude-haiku-5-5-20261007".to_owned(),
        "anthropic".to_owned(),
    ));
    assert_eq!(
        default_of(&haiku, &dated),
        default,
        "Haiku, never the newest"
    );
}

#[test]
fn a_model_none_of_the_makers_serves_stays_at_the_model_server_on_this_computer() {
    let catalogs = makers_catalogs();
    let laptop = choosing("gemma4:12b");
    let ollama = Some(("gemma4:12b".to_owned(), "ollama".to_owned()));
    assert_eq!(
        default_of(&laptop, &catalogs),
        ollama,
        "as with no maker's key"
    );
    let offered = offered(&laptop, &catalogs);
    assert!(
        offered.contains(&"gpt-6-luna".to_owned()),
        "the makers' models beside it: {offered:?}"
    );
    // A misspelt model on a server going direct is asked for there too, never replaced by
    // another that costs money.
    let typo = choosing("claude-haiku-5-55");
    let asked = Some(("claude-haiku-5-55".to_owned(), "ollama".to_owned()));
    assert_eq!(default_of(&typo, &catalogs), asked);
}

#[test]
fn a_model_on_this_computer_that_shares_a_maker_s_name_but_its_case_and_prefix_stays_there() {
    let mut r1 = choosing("deepseek-r1");
    r1.makers = services::makers(&|name| (name == "GLAVE_DEEPINFRA_KEY").then(any_secret));
    let deepinfra = [catalog(
        ProviderKind::Compatible,
        Some(DEEPINFRA),
        &["deepseek-ai/DeepSeek-R1"],
        false,
    )];
    let ollama = Some(("deepseek-r1".to_owned(), "ollama".to_owned()));
    assert_eq!(
        default_of(&r1, &deepinfra),
        ollama,
        "Ollama's, never billed to DeepInfra"
    );
}

#[test]
fn a_dashed_date_a_maker_lists_serves_the_model_the_settings_name_without_it() {
    let dashed = [catalog(
        ProviderKind::Openai,
        None,
        &["gpt-6-luna-2026-11-01"],
        false,
    )];
    let luna = Some(("gpt-6-luna-2026-11-01".to_owned(), "openai".to_owned()));
    assert_eq!(default_of(&choosing("gpt-6-luna"), &dashed), luna);
}

/// The names of the targets `built` makes images through.
fn image_targets(built: &Built) -> Vec<&str> {
    let gateway = built.gateway.as_ref().unwrap();
    let targets = gateway.routes().targets(Purpose::ImageGenerate).iter();
    targets.map(|target| target.name.as_str()).collect()
}

#[test]
fn images_go_through_the_server_s_own_openai_where_it_makes_them_and_openrouter_otherwise() {
    let mut both = lineup(OPENROUTER, "openrouter", "vendor/main");
    both.credits = true;
    let mut openai = catalog(ProviderKind::Openai, None, &["gpt-6-luna"], false);
    openai.images = ["gpt-image-2.6-flare", "gpt-image-2.6-sunburst"]
        .map(CatalogModel::new)
        .into();
    let catalogs = [
        catalog(ProviderKind::Openrouter, None, &["vendor/main"], true),
        openai,
    ];
    let routed = both.build(&[], &catalogs).unwrap();
    let at_openrouter = [
        "openrouter/google/gemini-nano-banana-2.1",
        "openrouter/openai/gpt-image-2.6-flare",
        "openrouter/openai/gpt-image-2.6-sunburst",
    ];
    assert_eq!(image_targets(&routed), at_openrouter);

    // A person's own account at OpenAI makes none of them on the server's behalf.
    let theirs = services::own(
        ProviderKind::Openai,
        None,
        Secret::new(any_secret()),
        vec![],
    );
    let theirs = both.build(&[theirs.unwrap()], &catalogs).unwrap();
    assert_eq!(image_targets(&theirs), at_openrouter);

    both.makers = services::makers(&|name| (name == "GLAVE_OPENAI_KEY").then(any_secret));
    let direct = both.build(&[], &catalogs).unwrap();
    assert_eq!(
        image_targets(&direct),
        [
            "openrouter/google/gemini-nano-banana-2.1",
            "openai/gpt-image-2.6-flare",
            "openrouter/openai/gpt-image-2.6-flare",
            "openai/gpt-image-2.6-sunburst",
            "openrouter/openai/gpt-image-2.6-sunburst",
        ],
        "OpenAI's own first, OpenRouter's behind it; no Mini, which its list doesn't show"
    );
    let gateway = direct.gateway.as_ref().unwrap();
    assert!(gateway.serves(Purpose::ImageEdit), "priced by glave's list");
}

#[test]
fn the_server_s_own_google_makes_low_images_first_from_words_alone() {
    let mut three = lineup(OPENROUTER, "openrouter", "vendor/main");
    three.credits = true;
    let mut google = catalog(
        ProviderKind::Compatible,
        Some(GOOGLE),
        &["gemini-4-hydrogen"],
        false,
    );
    google.images = vec![CatalogModel::new("gemini-nano-banana-2.1")];
    let mut openai = catalog(ProviderKind::Openai, None, &["gpt-6-luna"], false);
    openai.images = vec![CatalogModel::new("gpt-image-1-mini")];
    let catalogs = [
        catalog(ProviderKind::Openrouter, None, &["vendor/main"], true),
        google,
        openai,
    ];
    let keys = ["GLAVE_GOOGLE_KEY", "GLAVE_OPENAI_KEY"];
    three.makers = services::makers(&|name| keys.contains(&name).then(any_secret));
    let built = three.build(&[], &catalogs).unwrap();
    assert_eq!(
        image_targets(&built),
        [
            "generativelanguage.googleapis.com/gemini-nano-banana-2.1",
            "openrouter/google/gemini-nano-banana-2.1",
            "openai/gpt-image-1-mini",
            "openrouter/openai/gpt-image-2.6-flare",
            "openrouter/openai/gpt-image-2.6-sunburst",
        ],
        "Google's own, then OpenRouter's, then OpenAI's standing in"
    );
    let gateway = built.gateway.as_ref().unwrap();
    assert!(gateway.serves(Purpose::ImageEdit), "by the others, priced");
}
