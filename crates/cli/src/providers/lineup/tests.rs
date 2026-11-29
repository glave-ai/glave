use glave_event::{At, Nanos, TokenPrice};
use glave_ports::Purpose;
use glave_ports::testing::{any_secret, fake_secret};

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
        chosen: None,
        idle: None,
    }
}

const OPENROUTER: &str = "https://openrouter.ai/api/v1";

const DEEPINFRA: &str = "https://api.deepinfra.com/v1/openai";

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

/// The catalog of the service of `kind` at `url`, listing `models`, each priced when `priced`.
fn catalog(kind: ProviderKind, url: Option<&str>, models: &[&str], priced: bool) -> Catalog {
    let card = |id: &&str| {
        let mut card = CatalogModel::new(*id);
        card.price = priced.then_some(TokenPrice {
            input: Nanos::new(1_000_000_000),
            output: Nanos::new(2_000_000_000),
            cache_read: None,
        });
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
    // As the makers list them: no prices. glave's own list prices three of them.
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
    ];
    let keys = [
        "GLAVE_ANTHROPIC_KEY",
        "GLAVE_OPENAI_KEY",
        "GLAVE_DEEPINFRA_KEY",
    ];
    let mut all = makers(&keys);
    assert_eq!(
        offered(&all, &catalogs),
        [
            "claude-sonnet-5-5",
            "claude-unpriced-9",
            "gpt-unpriced-9",
            "gpt-6-luna",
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
            "deepseek-ai/DeepSeek-V4.1-Flash-1017"
        ],
        "where credits are kept, those the price list prices"
    );
    let built = all.build(&[], &catalogs).unwrap();
    let default = Some(("claude-sonnet-5-5".to_owned(), "anthropic".to_owned()));
    assert_eq!(built.models.default, default, "the first account's first");
    let gateway = built.gateway.unwrap();
    let luna = gateway.routes().for_model(Purpose::Main, "gpt-6-luna");
    let price = luna[0].price.as_ref().map(|price| price.list.as_str());
    assert!(
        price.is_some_and(|list| list.starts_with("glave ")),
        "{price:?}"
    );

    // One key alone works: its maker's first priced model is the default.
    let mut one = makers(&["GLAVE_OPENAI_KEY"]);
    one.credits = true;
    assert_eq!(offered(&one, &catalogs), ["gpt-6-luna"]);
}

#[test]
fn a_model_a_maker_and_the_server_s_openrouter_both_serve_is_tried_at_the_maker_first() {
    let mut both = lineup(OPENROUTER, "openrouter", "vendor/main");
    both.credits = true;
    both.makers = services::makers(&|name| (name == "GLAVE_OPENAI_KEY").then(any_secret));
    let catalogs = [
        catalog(
            ProviderKind::Openrouter,
            None,
            &["vendor/main", "openai/gpt-6-luna"],
            true,
        ),
        catalog(ProviderKind::Openai, None, &["gpt-6-luna"], false),
    ];
    assert_eq!(offered(&both, &catalogs), ["vendor/main", "gpt-6-luna"]);
    let gateway = both.build(&[], &catalogs).unwrap().gateway.unwrap();
    let main = gateway.routes().targets(Purpose::Main);
    assert_eq!(
        main[0].name, "openrouter/vendor/main",
        "the settings' model first"
    );
    let luna = gateway.routes().for_model(Purpose::Main, "gpt-6-luna");
    let names: Vec<&str> = luna.iter().map(|target| target.name.as_str()).collect();
    assert_eq!(names, ["openai/gpt-6-luna", "openrouter/openai/gpt-6-luna"]);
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

#[test]
fn the_model_the_settings_choose_is_the_default_at_the_server_s_account_that_serves_it() {
    let mut both = makers(&["GLAVE_ANTHROPIC_KEY", "GLAVE_OPENAI_KEY"]);
    both.chosen = Some("gpt-6-luna".into());
    both.main_from = Some(Source::Env("GLAVE_MODEL"));
    both.idle = Some(Duration::from_secs(7));
    let catalogs = makers_catalogs();
    let built = both.build(&[], &catalogs).unwrap();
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
    // One none of them serves leaves the first offered the default.
    both.chosen = Some("gemma4:12b".into());
    let built = both.build(&[], &catalogs).unwrap();
    let first = Some(("claude-sonnet-5-5".to_owned(), "anthropic".to_owned()));
    assert_eq!(built.models.default, first);
}
