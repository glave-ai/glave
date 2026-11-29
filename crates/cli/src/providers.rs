//! Model accounts on this computer (`specs/session.md`, "Model accounts"): the person connects
//! their key for OpenAI, Anthropic, OpenRouter or another OpenAI-compatible server from a
//! client, with no settings to write. glave checks the key with the service, keeps it sealed in
//! the store under a key of its own, and runs the account's models from then on, beside any
//! the settings choose, which stay first. Each service's catalog, its models as its own list
//! describes them, is kept in the store too, and listed again daily and on demand
//! (`refresh.rs`).

mod card;
mod check;
mod describe;
mod endpoints;
mod images;
mod lineup;
mod media;
mod refresh;
mod services;

use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use glave_event::{At, Catalog, Principal, ProviderConnected, ProviderId, ProviderKind, Secret};
use glave_ports::auth::safe_to_send;
use glave_ports::{
    BoxFuture, Clock as _, Entropy as _, Failure, OsEntropy, ProviderError, SystemClock,
};
use glave_provider_openai::Config;
use glave_session::protocol::{ApiError, ErrorData, ProviderInfo, code};
use glave_session::{Models, NewProvider, Providers, Refreshed};

use crate::accounts::Ledger;
use crate::catalogs::Catalogs;
use crate::config::Endpoint;
use crate::gateway::GatewaySwitch;
use crate::model;

pub(crate) use describe::{identity, service_name};
pub(crate) use lineup::{Built, Lineup, among_makers, endpoint};
pub(crate) use refresh::first_listed;
pub(crate) use services::{check_floor, check_stand_ins, environment};

/// The longest key taken, in bytes.
const LONGEST_KEY: usize = 4096;

/// Where a fix for a refused key is made, for `config::fix`.
const KEY_FROM: &str = "the key of the model account you connected";

/// What says where an account's models are, for `config::fix`.
const AT: &str = "the model account you connected";

/// The person's model accounts, their services' catalogs, and the gateway their models run on.
pub(crate) struct ModelAccounts {
    ledger: Ledger,
    catalogs: Catalogs,
    /// What the models are built from: replaced when the person's settings change.
    lineup: Mutex<Lineup>,
    switch: GatewaySwitch,
    /// When the catalogs are next due a refresh; at once after a start.
    due: Mutex<Option<Instant>>,
}

impl ModelAccounts {
    pub(crate) fn new(
        ledger: Ledger,
        catalogs: Catalogs,
        lineup: Lineup,
        switch: GatewaySwitch,
    ) -> Self {
        Self {
            ledger,
            catalogs,
            lineup: Mutex::new(lineup),
            switch,
            due: Mutex::new(None),
        }
    }

    /// What the models are built from now.
    fn lineup(&self) -> Lineup {
        self.lineup
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Builds the models from `lineup` from now on, with the accounts kept, and sends calls
    /// to them.
    pub(crate) async fn relined(&self, lineup: Lineup) -> anyhow::Result<Models> {
        let accounts = self.ledger.accounts().await?;
        let built = lineup.build(&accounts.providers, &self.catalogs.latest().await?)?;
        *self.lineup.lock().unwrap_or_else(PoisonError::into_inner) = lineup;
        // It may name a service of the server's own with no catalog yet.
        *self.due.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.switch.set(built.gateway);
        Ok(built.models)
    }

    /// Builds the models of the accounts and catalogs kept now, and sends calls to them.
    async fn rebuilt(&self) -> Result<Models, ApiError> {
        let accounts = self.ledger.accounts().await?;
        let catalogs = self.kept_catalogs().await?;
        let built = self
            .lineup()
            .build(&accounts.providers, &catalogs)
            .map_err(|e| ApiError::internal(&e))?;
        self.switch.set(built.gateway);
        Ok(built.models)
    }

    async fn connect(&self, new: NewProvider) -> Result<(ProviderInfo, Models), ApiError> {
        let url = checked_url(new.kind, new.url)?;
        let key = checked_key(&new.key)?;
        let mut account = ProviderConnected {
            provider: OsEntropy
                .bytes()
                .map_err(anyhow::Error::from)
                .and_then(|random| Ok(ProviderId::new(SystemClock.now(), random)?))
                .map_err(|e| ApiError::internal(&e))?,
            kind: new.kind,
            url,
            key,
            models: Vec::new(),
            by: Principal::person(self.ledger.person()),
        };
        let endpoint = endpoint_of(&account, "").ok_or_else(|| invalid(NOT_AN_ADDRESS))?;
        let models = check::models(&account, &endpoint)
            .await
            .map_err(|error| refused(&account, &error))?;
        let listed = At::from(SystemClock.now());
        if models.is_empty() {
            return Err(provider_failed(
                Failure::UnknownModel,
                format!(
                    "{} offers no models glave can talk with on this account",
                    service(&account)
                ),
            ));
        }
        account.models = models.iter().map(|model| model.id.clone()).collect();
        let catalog = Catalog {
            kind: account.kind,
            url: account.url.clone(),
            listed,
            models,
            images: Vec::new(),
            providers: Vec::new(),
        };
        // Every account glave keeps must line up with the rest, so a start never fails on one.
        let mut accounts = self.ledger.accounts().await?.providers;
        accounts.push(account.clone());
        let catalogs = refresh::with(self.kept_catalogs().await?, catalog);
        self.lineup().build(&accounts, &catalogs).map_err(|e| {
            ApiError::new(
                code::NOT_ALLOWED,
                format!("glave cannot run this account's models here: {e:#}"),
            )
        })?;
        self.ledger.keep_provider(&account).await?;
        self.catalogs
            .keep(catalogs)
            .await
            .map_err(|e| ApiError::internal(&e))?;
        let connected = info(&account, &self.kept_catalogs().await?);
        // A router's endpoints are read by the refresh this makes due, so adding it stays quick.
        *self.due.lock().unwrap_or_else(PoisonError::into_inner) = None;
        Ok((connected, self.rebuilt().await?))
    }

    /// The catalogs kept now.
    async fn kept_catalogs(&self) -> Result<Vec<Catalog>, ApiError> {
        self.catalogs
            .latest()
            .await
            .map_err(|e| ApiError::internal(&e))
    }
}

impl Providers for ModelAccounts {
    fn connect(&self, new: NewProvider) -> BoxFuture<'_, Result<(ProviderInfo, Models), ApiError>> {
        Box::pin(Self::connect(self, new))
    }

    fn list(&self) -> BoxFuture<'_, Result<Vec<ProviderInfo>, ApiError>> {
        Box::pin(async move {
            let accounts = self.ledger.accounts().await?;
            let catalogs = self.kept_catalogs().await?;
            Ok(accounts
                .providers
                .iter()
                .map(|account| info(account, &catalogs))
                .collect())
        })
    }

    fn remove(&self, provider: ProviderId) -> BoxFuture<'_, Result<Models, ApiError>> {
        Box::pin(async move {
            if !self.ledger.remove_provider(provider).await? {
                return Err(ApiError::new(
                    code::NO_PROVIDER,
                    format!("no model account {provider} here"),
                ));
            }
            self.rebuilt().await
        })
    }

    fn due(&self) -> bool {
        refresh::claim(&self.due)
    }

    fn refresh(&self, all: bool) -> BoxFuture<'_, Result<Refreshed, ApiError>> {
        Box::pin(Self::refresh(self, all))
    }

    fn models(&self) -> BoxFuture<'_, Result<Models, ApiError>> {
        Box::pin(self.rebuilt())
    }
}

/// Whether `url` is where glave reaches OpenRouter, its stand-in on this computer when one is
/// set: the only place an account's key may go.
fn at_openrouter(url: &str) -> bool {
    services::known(ProviderKind::Openrouter, None).is_some_and(|known| {
        let base = known.base_url(&environment);
        base.trim_end_matches('/') == url.trim_end_matches('/')
    })
}

/// The endpoint of `model` at `account`, with its key, as [`endpoint_from`] reaches it with the
/// server's own environment.
pub(crate) fn endpoint_of(account: &ProviderConnected, model: &str) -> Option<Endpoint> {
    endpoint_from(account, model, &environment)
}

/// The endpoint of `model` at `account`, with its key. A service glave knows is reached at the
/// stand-in on this computer `variables` name, if any, and named as that service wherever it is
/// reached: OpenRouter's stand-in too is a router, and Anthropic's speaks its Messages API.
fn endpoint_from(
    account: &ProviderConnected,
    model: &str,
    variables: &dyn Fn(&str) -> Option<String>,
) -> Option<Endpoint> {
    let known = services::known(account.kind, account.url.as_deref());
    let base = match known {
        Some(known) => known.base_url(variables),
        None => account.url.clone()?,
    };
    let mut provider = Config::for_url(base, Some(account.key.expose().to_owned()))?;
    match known {
        Some(known) => known.name.clone_into(&mut provider.provider),
        None if model::speaks_anthropic(&provider) => {
            "anthropic".clone_into(&mut provider.provider);
        }
        None => {}
    }
    let claude = (account.kind == ProviderKind::Anthropic).then(|| model::Claude {
        config: model::messages(&provider),
        models: model::Family::All,
    });
    Some(Endpoint {
        // A stand-in stands in for a service elsewhere.
        local: known.is_none() && provider.is_local(),
        provider,
        claude,
        model: model.to_owned(),
        // glave knows where a service it knows is; another server is where its account says.
        at: known.is_none().then(|| AT.to_owned()),
        key_from: own_key(account).unwrap_or(KEY_FROM),
    })
}

/// The variable of the server's environment that holds `account`'s key, where it is the server's
/// own account at a maker.
fn own_key(account: &ProviderConnected) -> Option<&'static str> {
    let own = account.by == Principal::glave();
    own.then(|| services::key_variable(account.kind, account.url.as_deref()))
        .flatten()
}

/// The account as a client may see it, with its models as `catalogs` list them: never its key.
fn info(account: &ProviderConnected, catalogs: &[Catalog]) -> ProviderInfo {
    ProviderInfo {
        id: account.provider,
        kind: account.kind,
        url: account.url.clone(),
        models: offered_by(account, catalogs)
            .into_iter()
            .map(str::to_owned)
            .collect(),
    }
}

/// The catalog of `account`'s service, if one is kept.
fn catalog_of<'a>(account: &ProviderConnected, catalogs: &'a [Catalog]) -> Option<&'a Catalog> {
    catalogs
        .iter()
        .find(|catalog| catalog.kind == account.kind && catalog.url == account.url)
}

/// The models `account` offers: its service's catalog's, or those it offered when it was
/// connected, before any catalog was kept.
fn offered_by<'a>(account: &'a ProviderConnected, catalogs: &'a [Catalog]) -> Vec<&'a str> {
    match catalog_of(account, catalogs) {
        Some(catalog) => catalog
            .models
            .iter()
            .map(|model| model.id.as_str())
            .collect(),
        None => account.models.iter().map(String::as_str).collect(),
    }
}

/// The key as pasted, without the spaces around it: one line of visible characters.
fn checked_key(key: &Secret) -> Result<Secret, ApiError> {
    let key = key.expose().trim();
    if key.is_empty()
        || key.len() > LONGEST_KEY
        || key.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(invalid(
            "that does not look like a key: paste the whole key, and nothing else",
        ));
    }
    Ok(Secret::new(key))
}

/// The URL another server takes, `https` or `http` on this computer, without credentials in
/// it; none for a service whose API glave knows.
fn checked_url(kind: ProviderKind, url: Option<String>) -> Result<Option<String>, ApiError> {
    let url = url.map(|url| url.trim().trim_end_matches('/').to_owned());
    match (kind, url) {
        (ProviderKind::Compatible, None) => Err(invalid(
            "give the server's address, such as http://localhost:11434/v1",
        )),
        (ProviderKind::Compatible, Some(url)) => {
            Config::for_url(url.clone(), None)
                .filter(|_| !url.contains(['@', '?', '#', ' ']))
                .ok_or_else(|| invalid(NOT_AN_ADDRESS))?;
            if !safe_to_send(&url, &[]) {
                return Err(invalid(
                    "use an https address, or http only for a server on this computer",
                ));
            }
            Ok(Some(url))
        }
        (_, Some(_)) => Err(invalid("only another server takes an address")),
        (_, None) => Ok(None),
    }
}

/// Said of a server address glave cannot use.
const NOT_AN_ADDRESS: &str = "that is not a server address glave can use: give its API address, such as \
     http://localhost:11434/v1";

/// `-32602`, saying what to change.
fn invalid(message: &str) -> ApiError {
    ApiError::new(code::INVALID_PARAMS, message)
}

/// `-32020` with `failure` and `message`.
fn provider_failed(failure: Failure, message: String) -> ApiError {
    ApiError {
        code: code::PROVIDER,
        message: message.into(),
        data: Some(ErrorData::Failed { failure }),
    }
}

/// What the service is, in a person's words: by its name where glave knows its API, else as
/// the server at its URL.
fn service(account: &ProviderConnected) -> String {
    match services::known(account.kind, account.url.as_deref()) {
        Some(known) => service_name(known.name),
        None => format!(
            "the server at {}",
            account.url.as_deref().unwrap_or("that URL")
        ),
    }
}

/// Whether `account` is at a server glave doesn't know the API of, whose URL the person gave.
fn another_server(account: &ProviderConnected) -> bool {
    services::known(account.kind, account.url.as_deref()).is_none()
}

/// Why the check of `account`'s key failed, and what to do.
fn refused(account: &ProviderConnected, error: &ProviderError) -> ApiError {
    let failure = error.failure();
    let service = service(account);
    let message = match failure {
        // The server's own key is in its environment, never pasted.
        Failure::Refused => match own_key(account) {
            Some(variable) => format!(
                "{service} did not accept the key in {variable}: check that it is still active"
            ),
            None => format!(
                "{service} did not accept that key: check that you copied all of it and that it \
                 is still active"
            ),
        },
        Failure::NoCredit => {
            format!("your account at {service} has no credit left: add some there, then try again")
        }
        Failure::Unreachable | Failure::Silent if another_server(account) => format!(
            "glave could not reach {service}: check that it is running and the URL is right"
        ),
        Failure::Unreachable | Failure::Silent => {
            format!("glave could not reach {service}: check your internet connection")
        }
        Failure::RateLimited | Failure::Unavailable => {
            format!("{service} is busy right now: try again in a minute")
        }
        _ if another_server(account) => format!(
            "{service} did not answer as glave expected: check the URL is the server's API \
             address"
        ),
        _ => format!("{service} did not answer as glave expected: try again shortly"),
    };
    provider_failed(failure, message)
}

#[cfg(test)]
mod tests {
    use glave_ports::testing::{ManualClock, any_secret};

    use super::*;

    #[test]
    fn the_server_s_own_maker_accounts_are_reached_as_their_services_and_name_their_keys() {
        let every = |name: &str| name.ends_with("_KEY").then(any_secret);
        // No stand-in: each maker's own API, whatever this test's environment says.
        let reached: Vec<Endpoint> = services::makers(&every)
            .iter()
            .map(|account| endpoint_from(account, "m", &every).unwrap())
            .collect();
        let named: Vec<(&str, &str, &str)> = reached
            .iter()
            .map(|e| {
                (
                    e.provider.provider.as_str(),
                    e.provider.base_url.as_str(),
                    e.key_from,
                )
            })
            .collect();
        assert_eq!(
            named,
            [
                (
                    "anthropic",
                    "https://api.anthropic.com",
                    "GLAVE_ANTHROPIC_KEY"
                ),
                ("openai", "https://api.openai.com/v1", "GLAVE_OPENAI_KEY"),
                (
                    "generativelanguage.googleapis.com",
                    "https://generativelanguage.googleapis.com/v1beta/openai",
                    "GLAVE_GOOGLE_KEY"
                ),
                (
                    "api.deepinfra.com",
                    "https://api.deepinfra.com/v1/openai",
                    "GLAVE_DEEPINFRA_KEY"
                ),
            ]
        );
        let messages = reached.iter().map(|endpoint| endpoint.claude.is_some());
        assert_eq!(messages.collect::<Vec<_>>(), [true, false, false, false]);
        assert!(
            reached
                .iter()
                .all(|endpoint| !endpoint.local && endpoint.at.is_none())
        );
        // Its refused key is the server's, never one pasted.
        let anthropic = &services::makers(&every)[0];
        let refusal = refused(anthropic, &ProviderError::Credentials("no".into()));
        let said = refusal.message.to_string();
        assert_eq!(
            said,
            "Anthropic did not accept the key in GLAVE_ANTHROPIC_KEY: check that it is still active"
        );
        // A person's account at Anthropic's address, as another server, is still Anthropic's.
        let mut theirs = services::makers(&every).remove(0);
        let at = ManualClock::at_second(1_800_000_000).now();
        let person = glave_event::PrincipalId::new(at, [7; 10]).unwrap();
        theirs.by = Principal::person(person);
        theirs.kind = ProviderKind::Compatible;
        theirs.url = Some(format!("https://{}", model::ANTHROPIC_HOST));
        let endpoint = endpoint_from(&theirs, "m", &every).unwrap();
        assert_eq!(endpoint.provider.provider, "anthropic");
        assert_eq!(endpoint.key_from, KEY_FROM);
        assert_eq!(endpoint.at.as_deref(), Some(AT));
    }

    #[test]
    fn a_refusal_names_a_service_glave_knows_and_another_server_by_its_url() {
        let every = |name: &str| name.ends_with("_KEY").then(any_secret);
        let makers = services::makers(&every);
        let said = |account: &ProviderConnected, error: ProviderError| {
            refused(account, &error).message.to_string()
        };
        let (google, deepinfra) = (&makers[2], &makers[3]);
        assert_eq!(
            said(google, ProviderError::Credentials("no".into())),
            "Google did not accept the key in GLAVE_GOOGLE_KEY: check that it is still active"
        );
        assert_eq!(
            said(deepinfra, ProviderError::Transport("refused".into())),
            "glave could not reach DeepInfra: check your internet connection"
        );
        assert_eq!(
            said(google, ProviderError::Protocol("not JSON".into())),
            "Google did not answer as glave expected: try again shortly"
        );
        // A server glave doesn't know is the one at the URL the person gave.
        let mut theirs = deepinfra.clone();
        theirs.url = Some("http://localhost:8000/v1".to_owned());
        assert_eq!(
            said(&theirs, ProviderError::Transport("refused".into())),
            "glave could not reach the server at http://localhost:8000/v1: check that it is \
             running and the URL is right"
        );
        assert_eq!(
            said(&theirs, ProviderError::Protocol("not JSON".into())),
            "the server at http://localhost:8000/v1 did not answer as glave expected: check the \
             URL is the server's API address"
        );
    }
}
