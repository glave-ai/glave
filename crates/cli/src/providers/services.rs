//! The services glave knows the API of (`specs/gateway.md`, "Prices"): OpenRouter, and the
//! makers a server may hold accounts of its own at, Anthropic, OpenAI, Google and DeepInfra, each
//! read and offered as a person's account is, from its key in the server's environment alone. Each
//! may be stood in for by a server on this computer, for tests and for trying glave by hand
//! (`cargo xtask try-org`), never by one elsewhere, since the keys for that service go to it.

use glave_config::policy::{Chosen, RouterFloorFile};
use glave_event::{Principal, ProviderConnected, ProviderId, ProviderKind, Secret};
use glave_provider_openai::Config;
use jiff::Timestamp;

use super::describe::service_name;

/// A service glave knows the API of.
pub(super) struct Service {
    kind: ProviderKind,
    /// Its API, which an account of another server (`compatible`) names as its URL.
    api: &'static str,
    /// What its answers and receipts record it as, and the price list names it by.
    pub(super) name: &'static str,
    /// The variable that holds the key of the server's own account there, for a maker.
    key: Option<&'static str>,
    /// The variable that names a stand-in on this computer in its place.
    stand_in: &'static str,
    /// How its list of models reads.
    listing: Listing,
    /// Whether the models it serves are its own, so a model it serves is tried there before an
    /// aggregator (`describe::rank`): a maker's API, not a host of others' models.
    own_models: bool,
}

/// How a service's list of models (`GET /models`) reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Listing {
    /// As OpenAI's does: each model by the id its requests take, saying what it does, if at
    /// all, beside it.
    Plain,
    /// As the Gemini API's does: each id after `models/`, which its requests and glave's price
    /// list leave off (`models/gemini-4-hydrogen` is asked for as `gemini-4-hydrogen`), and
    /// nothing said of what a model does but its name.
    Gemini,
}

/// OpenAI's own API, as its answers, receipts and glave's price list name it.
pub(super) const OPENAI: &str = "openai";

/// The Gemini API, named by its host, as the provider that sends it back its thought signatures
/// and asks it for images knows it.
pub(super) const GOOGLE: &str = glave_provider_openai::GEMINI;

/// Every service glave knows, the makers in the order a server's own accounts are read: those
/// whose models are their own first, as they are tried (`describe::rank`).
const SERVICES: [Service; 5] = [
    Service {
        kind: ProviderKind::Openrouter,
        api: "https://openrouter.ai/api/v1",
        name: "openrouter",
        // The server's own OpenRouter is `GLAVE_BASE_URL`'s, with `GLAVE_API_KEY`.
        key: None,
        stand_in: "GLAVE_OPENROUTER_URL",
        listing: Listing::Plain,
        own_models: false,
    },
    Service {
        kind: ProviderKind::Anthropic,
        api: "https://api.anthropic.com",
        name: "anthropic",
        key: Some("GLAVE_ANTHROPIC_KEY"),
        stand_in: "GLAVE_ANTHROPIC_URL",
        listing: Listing::Plain,
        own_models: true,
    },
    Service {
        kind: ProviderKind::Openai,
        api: "https://api.openai.com/v1",
        name: OPENAI,
        key: Some("GLAVE_OPENAI_KEY"),
        stand_in: "GLAVE_OPENAI_URL",
        listing: Listing::Plain,
        own_models: true,
    },
    Service {
        kind: ProviderKind::Compatible,
        api: "https://generativelanguage.googleapis.com/v1beta/openai",
        name: GOOGLE,
        key: Some("GLAVE_GOOGLE_KEY"),
        stand_in: "GLAVE_GOOGLE_URL",
        listing: Listing::Gemini,
        own_models: true,
    },
    Service {
        kind: ProviderKind::Compatible,
        api: "https://api.deepinfra.com/v1/openai",
        name: "api.deepinfra.com",
        key: Some("GLAVE_DEEPINFRA_KEY"),
        stand_in: "GLAVE_DEEPINFRA_URL",
        listing: Listing::Plain,
        // It hosts others' models.
        own_models: false,
    },
];

/// The service an account of `kind` at `url` is, when glave knows its API: OpenAI's,
/// Anthropic's and OpenRouter's by their kind, another server's by its URL.
pub(super) fn known(kind: ProviderKind, url: Option<&str>) -> Option<&'static Service> {
    SERVICES.iter().find(|service| {
        service.kind == kind
            && (kind != ProviderKind::Compatible
                || url.is_some_and(|url| url.trim_end_matches('/') == service.api))
    })
}

/// How the list of models of the service at `kind` and `url` reads: as OpenAI's, but at the
/// Gemini API.
pub(super) fn listing(kind: ProviderKind, url: Option<&str>) -> Listing {
    known(kind, url).map_or(Listing::Plain, |service| service.listing)
}

/// Whether the models the service at `kind` and `url` serves are its own: Anthropic's,
/// OpenAI's and the Gemini API's are; OpenRouter, DeepInfra and any other server's are not.
pub(super) fn own_models(kind: ProviderKind, url: Option<&str>) -> bool {
    known(kind, url).is_some_and(|service| service.own_models)
}

/// What a variable of the server's own environment holds; tests pass their own instead.
pub(crate) fn environment(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

impl Service {
    /// Where glave reaches it: the stand-in on this computer its variable names in `variables`,
    /// else its API.
    pub(super) fn base_url(&self, variables: &dyn Fn(&str) -> Option<String>) -> String {
        let set = self.stand_in_from(variables(self.stand_in));
        set.ok().flatten().unwrap_or_else(|| self.api.to_owned())
    }

    /// The stand-in `value` names, when it is one on this computer; none when it names none.
    /// Refused, saying why, for one elsewhere.
    fn stand_in_from(&self, value: Option<String>) -> anyhow::Result<Option<String>> {
        let Some(url) = value.filter(|url| !url.trim().is_empty()) else {
            return Ok(None);
        };
        let here = Config::for_url(url.clone(), None).is_some_and(|config| config.is_local());
        let service = service_name(self.name);
        anyhow::ensure!(
            here,
            "{} names {}, which is not on this computer: it only stands in for {service} here, \
             since keys for {service} go to it",
            self.stand_in,
            glave_ports::host::shown(&url),
        );
        Ok(Some(url))
    }

    /// The URL an account here keeps: another server's API, none for a service of its own kind.
    fn url(&self) -> Option<String> {
        (self.kind == ProviderKind::Compatible).then(|| self.api.to_owned())
    }
}

/// Refuses, as the server starts, a stand-in for any service that is not on this computer.
pub(crate) fn check_stand_ins() -> anyhow::Result<()> {
    for service in &SERVICES {
        service.stand_in_from(environment(service.stand_in))?;
    }
    Ok(())
}

/// Refuses a floor among a router's providers (`[router_floor]`, `floor`) beside the server's
/// own accounts at the makers, whose keys `variables` holds, naming both: a floor sends nothing
/// to a service that isn't a router, so their models would be offered and every call refused.
pub(crate) fn check_floor(
    floor: Option<&Chosen<RouterFloorFile>>,
    variables: &dyn Fn(&str) -> Option<String>,
) -> anyhow::Result<()> {
    let Some(floor) =
        floor.filter(|floor| crate::gateway::router_floor(Some(&floor.value)).is_some())
    else {
        return Ok(());
    };
    let set = |key: &&str| variables(key).is_some_and(|key| !key.trim().is_empty());
    let keys: Vec<&str> = SERVICES.iter().filter_map(|s| s.key).filter(set).collect();
    anyhow::ensure!(
        keys.is_empty(),
        "[router_floor] (from {}) and {} both say where the models come from, but a floor \
         refuses every service that isn't a router, so the makers' models would serve no one: \
         unset one",
        floor.from,
        keys.join(" and ")
    );
    Ok(())
}

/// Whether the server holds an account of its own at any maker, by the keys `variables` holds.
pub(crate) fn any_maker(variables: &dyn Fn(&str) -> Option<String>) -> bool {
    !makers(variables).is_empty()
}

/// An account of the server's own at `kind` and `url`, with `key`, offering `models` until its
/// catalog is listed. No one connected it, so it is never kept and never listed as anyone's.
pub(super) fn own(
    kind: ProviderKind,
    url: Option<String>,
    key: Secret,
    models: Vec<String>,
) -> Option<ProviderConnected> {
    Some(ProviderConnected {
        // Never kept or shown: it only has to be one.
        provider: ProviderId::new(Timestamp::UNIX_EPOCH, [0; 10]).ok()?,
        kind,
        url,
        key,
        models,
        by: Principal::glave(),
    })
}

/// The server's own accounts at the makers whose keys `variable` reads, in [`SERVICES`]' order:
/// one for each key set, offering nothing until its catalog is listed.
pub(super) fn makers(variable: &dyn Fn(&str) -> Option<String>) -> Vec<ProviderConnected> {
    let set = |service: &Service| {
        let key = variable(service.key?)?;
        let key = key.trim();
        let account = own(service.kind, service.url(), Secret::new(key), Vec::new());
        account.filter(|_| !key.is_empty())
    };
    SERVICES.iter().filter_map(set).collect()
}

/// The variable that holds the key of the server's own account at `kind` and `url`, where that
/// is a maker's.
pub(super) fn key_variable(kind: ProviderKind, url: Option<&str>) -> Option<&'static str> {
    known(kind, url)?.key
}

#[cfg(test)]
mod tests {
    use glave_ports::testing::any_secret;

    use super::*;

    #[test]
    fn a_stand_in_is_taken_only_on_this_computer() {
        let openrouter = known(ProviderKind::Openrouter, None).unwrap();
        let here = "http://127.0.0.1:4321/api/v1".to_owned();
        assert_eq!(
            openrouter.stand_in_from(Some(here.clone())).unwrap(),
            Some(here)
        );
        assert_eq!(openrouter.stand_in_from(None).unwrap(), None);
        let empty = openrouter.stand_in_from(Some("  ".into())).unwrap();
        assert_eq!(empty, None, "empty is unset");
        let openai = known(ProviderKind::Openai, None).unwrap();
        let elsewhere = openai.stand_in_from(Some("https://keys.example.com/v1".into()));
        let said = elsewhere.unwrap_err().to_string();
        assert!(
            said.contains("GLAVE_OPENAI_URL names https://keys.example.com/"),
            "{said}"
        );
        assert!(said.contains("stands in for OpenAI"), "{said}");
        let at = |name: &str| (name == "GLAVE_OPENAI_URL").then(|| "http://[::1]:9/v1".into());
        assert_eq!(openai.base_url(&at), "http://[::1]:9/v1");
        assert_eq!(openai.base_url(&|_| None), "https://api.openai.com/v1");
    }

    #[test]
    fn a_floor_beside_the_makers_is_refused_naming_both() {
        let floor = |based_in: &[&str]| Chosen {
            value: RouterFloorFile {
                based_in: based_in.iter().map(|code| (*code).to_owned()).collect(),
                ..RouterFloorFile::default()
            },
            from: glave_config::policy::Source::File("/srv/glave/config.toml".into()),
        };
        let openai = |name: &str| (name == "GLAVE_OPENAI_KEY").then(any_secret);
        let refused = check_floor(Some(&floor(&["US"])), &openai).unwrap_err();
        assert_eq!(
            refused.to_string(),
            "[router_floor] (from /srv/glave/config.toml) and GLAVE_OPENAI_KEY both say where \
             the models come from, but a floor refuses every service that isn't a router, so \
             the makers' models would serve no one: unset one"
        );
        assert!(
            check_floor(Some(&floor(&["US"])), &|_| None).is_ok(),
            "no maker"
        );
        assert!(
            check_floor(Some(&floor(&[])), &openai).is_ok(),
            "a floor asking nothing"
        );
        assert!(check_floor(None, &openai).is_ok());
    }

    #[test]
    fn deepinfra_and_google_are_known_by_their_apis_and_any_other_server_is_not() {
        let deepinfra = "https://api.deepinfra.com/v1/openai/";
        let known_at = |url| known(ProviderKind::Compatible, Some(url)).map(|s| s.name);
        assert_eq!(known_at(deepinfra), Some("api.deepinfra.com"));
        let google = "https://generativelanguage.googleapis.com/v1beta/openai";
        assert_eq!(known_at(google), Some("generativelanguage.googleapis.com"));
        assert_eq!(known_at("http://localhost:11434/v1"), None);
        // Only the Gemini API's list reads its own way.
        let listed = |url| listing(ProviderKind::Compatible, Some(url));
        assert_eq!(listed(google), Listing::Gemini);
        assert_eq!(listed(deepinfra), Listing::Plain);
        assert_eq!(listed("http://localhost:8000/v1"), Listing::Plain);
        assert_eq!(listing(ProviderKind::Openai, None), Listing::Plain);
        // The makers' own APIs serve their own models; a host and a router serve others'.
        let own = |url| own_models(ProviderKind::Compatible, Some(url));
        assert!(own(google) && !own(deepinfra) && !own("http://localhost:8000/v1"));
        assert!(own_models(ProviderKind::Anthropic, None));
        assert!(!own_models(ProviderKind::Openrouter, None));
        assert_eq!(known(ProviderKind::Compatible, None).map(|s| s.name), None);
        assert_eq!(
            known(ProviderKind::Anthropic, None).map(|s| s.name),
            Some("anthropic")
        );
    }

    #[test]
    fn each_maker_key_set_is_an_account_of_the_server_s_own_and_one_alone_works() {
        let key = any_secret();
        let only_openai = |name: &str| (name == "GLAVE_OPENAI_KEY").then(|| format!(" {key}\n"));
        let one = makers(&only_openai);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].kind, ProviderKind::Openai);
        assert!(
            one[0].key.expose() == key,
            "the key, without the spaces around it"
        );
        assert_eq!(one[0].by, Principal::glave());
        let every = |name: &str| name.ends_with("_KEY").then(any_secret);
        let all: Vec<(ProviderKind, Option<String>)> = makers(&every)
            .into_iter()
            .map(|account| (account.kind, account.url))
            .collect();
        let deepinfra = Some("https://api.deepinfra.com/v1/openai".to_owned());
        let google = Some("https://generativelanguage.googleapis.com/v1beta/openai".to_owned());
        assert_eq!(
            all,
            [
                (ProviderKind::Anthropic, None),
                (ProviderKind::Openai, None),
                (ProviderKind::Compatible, google),
                (ProviderKind::Compatible, deepinfra),
            ]
        );
        let blank = |name: &str| (name == "GLAVE_ANTHROPIC_KEY").then(|| "  ".to_owned());
        assert_eq!(makers(&blank), Vec::new(), "a blank key is none");
        assert_eq!(makers(&|_| None), Vec::new());
        let variable = key_variable(ProviderKind::Anthropic, None);
        assert_eq!(variable, Some("GLAVE_ANTHROPIC_KEY"));
        assert_eq!(key_variable(ProviderKind::Openrouter, None), None);
    }
}
