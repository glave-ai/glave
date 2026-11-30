//! Which models glave runs: the model the flags, the environment or `config.toml` choose, at
//! the server they name, first and the default, as before, or where they name none, at the
//! server's own account at a maker that serves it, else at the model server on this computer,
//! as before; then the models of the server's own accounts
//! and of those the person connected (`gathered.rs`), the first offered the default when nothing
//! chooses one. Where the server keeps credits, a model no one can price is not offered. Built
//! again whenever the accounts change.

mod gathered;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use glave_config::policy::{Choices, Constraints, ModelEntry, Source, check_model};
use glave_event::{Catalog, CatalogModel, CatalogProvider, ProviderConnected, ProviderKind};
use glave_gateway::{Gateway, PriceList, Router, Target, undated};
use glave_ports::settings::{Judge, PriceEntry};
use glave_session::Models;
use glave_session::protocol::ModelInfo;

use crate::config::Endpoint;
use crate::gateway::{Allowed, gateway, listed_price, offered, routing_if_router};
use crate::model::Model;
use crate::setup::Setup;

use super::describe::{self, cards_for, service_name};
use super::services;
use gathered::Gathered;

/// What the models are built from, kept to build them again.
#[derive(Clone)]
pub(crate) struct Lineup {
    /// The endpoint the settings choose, when they choose a model: at the server they name
    /// (`GLAVE_BASE_URL`, or `[provider]`), else at `GLAVE_BASE_URL`'s default.
    pub(crate) configured: Option<Endpoint>,
    /// Whether the settings name no server, beside the server's own accounts at the makers
    /// ([`among_makers`]): then the model they choose is first sought among those.
    makers_first: bool,
    judge: Judge,
    judge_from: Source,
    main_from: Option<Source>,
    entries: Vec<ModelEntry>,
    entries_from: Source,
    constraints: Constraints,
    /// Whether the server keeps credits (`[credits]`).
    credits: bool,
    /// The payer's own prices (`[[prices]]`), before glave's list.
    prices: Vec<PriceEntry>,
    /// The server's own accounts at the makers, each from its key in the server's environment.
    makers: Vec<ProviderConnected>,
    /// How long their models may send nothing, where the server says (`GLAVE_IDLE_TIMEOUT`).
    idle: Option<Duration>,
}

/// The models of one lineup: the gateway to them, what `model/list` offers, and the endpoint
/// of the default; none of it while no model is set up.
#[derive(Default)]
pub(crate) struct Built {
    pub(crate) gateway: Option<Gateway>,
    pub(crate) models: Models,
    pub(crate) endpoint: Option<Endpoint>,
}

impl Lineup {
    /// The lineup of `setup`'s choices, with `configured` the endpoint they choose, if any.
    pub(crate) fn new(setup: &Setup, configured: Option<Endpoint>) -> Self {
        let choices = &setup.choices;
        Self {
            configured,
            makers_first: among_makers(choices),
            judge: choices.judge.value.clone(),
            judge_from: choices.judge.from.clone(),
            main_from: choices.model.as_ref().map(|model| model.from.clone()),
            entries: choices
                .models
                .as_ref()
                .map_or_else(Vec::new, |models| models.value.clone()),
            entries_from: choices
                .models
                .as_ref()
                .map_or(Source::Default, |models| models.from.clone()),
            constraints: setup.loaded.constraints.clone(),
            credits: choices.credits.is_some(),
            prices: choices
                .prices
                .as_ref()
                .map_or_else(Vec::new, |prices| prices.value.clone()),
            makers: services::makers(&services::environment),
            // One that doesn't read was refused already, by [`endpoint`].
            idle: crate::config::idle_timeout().ok().flatten(),
        }
    }

    /// The server's own accounts at the makers.
    pub(super) fn makers(&self) -> &[ProviderConnected] {
        &self.makers
    }

    /// The account of the server's own that the endpoint its settings choose is, when that is
    /// OpenRouter itself: read and offered as a person's is, with its catalog kept beside
    /// theirs, so its models have prices for credits and providers for filters.
    fn own_account(&self) -> Option<ProviderConnected> {
        let endpoint = self.configured.as_ref()?;
        let provider = &endpoint.provider;
        if provider.provider != "openrouter" || !super::at_openrouter(&provider.base_url) {
            return None;
        }
        let key = provider.auth.fixed_key()?.clone();
        let models = vec![endpoint.model.clone()];
        services::own(ProviderKind::Openrouter, None, key, models)
    }

    /// Every account of the server's own, whose catalogs it lists and keeps beside people's:
    /// its OpenRouter, then its accounts at the makers. None is ever kept or listed as anyone's.
    pub(crate) fn own_accounts(&self) -> Vec<ProviderConnected> {
        let makers = self.makers.iter().cloned();
        self.own_account().into_iter().chain(makers).collect()
    }

    /// What models and searches cost: the payer's own prices, then glave's list, each winning
    /// over a catalog's where it names a model at its service.
    pub(crate) fn prices(&self) -> anyhow::Result<PriceList> {
        Ok(PriceList::built_in()?.under(self.prices.clone())?)
    }

    /// What the settings say of the models, at `prices`.
    fn allowed<'a>(&'a self, prices: &'a PriceList) -> Allowed<'a> {
        Allowed {
            constraints: &self.constraints,
            prices,
            main: self.main_from.as_ref(),
            judge: &self.judge_from,
            models: &self.entries_from,
        }
    }

    /// Whether the server's own OpenRouter offers `model`, `main` being the model its settings
    /// choose: every model its catalog lists on a server whose people pay for what they use and
    /// whose settings name no models, otherwise only those it names, `main` and the judge's. So
    /// choosing one model in the settings never offers everyone the rest on the server's key.
    fn offers(&self, model: &str, main: &str) -> bool {
        (self.credits && self.entries.is_empty())
            || model == main
            || self.judge.model(main).as_deref() == Some(model)
            || self.entries.iter().any(|entry| entry.id.trim() == model)
    }

    /// The models of `account` at `provider` that the policy allows, as `catalogs` list them:
    /// of the server's own OpenRouter, `own_main` the model its settings choose, only those it
    /// [`offers`](Self::offers).
    fn allowed_at<'a>(
        &self,
        account: &'a ProviderConnected,
        catalogs: &'a [Catalog],
        (provider, own_main): (&str, Option<&str>),
    ) -> Vec<&'a str> {
        let offers = |model: &&str| own_main.is_none_or(|main| self.offers(model, main));
        let allows = |model: &&str| {
            let name = format!("{provider}/{model}");
            check_model(&name, &Source::Default, &self.constraints).is_ok()
        };
        let listed = super::offered_by(account, catalogs).into_iter();
        listed.filter(offers).filter(allows).collect()
    }

    /// The models of the configured endpoint, of the server's own accounts, and of `accounts`,
    /// as their services' `catalogs` describe them, those the policy allows, and where the
    /// server keeps credits those with a price: one entry per model, whichever accounts run it,
    /// in the order their services are tried (`describe::rank`).
    pub(crate) fn build(
        &self,
        accounts: &[ProviderConnected],
        catalogs: &[Catalog],
    ) -> anyhow::Result<Built> {
        let prices = self.prices()?;
        let Gathered {
            mut targets,
            own_images,
            routed_images,
            about,
            first,
        } = self.gathered(accounts, catalogs, &prices)?;
        // Stable: each service's models keep their order.
        targets.sort_by_key(|(rank, _)| *rank);
        let Some((endpoint, at_settings)) = self.default_at(catalogs, first) else {
            return Ok(Built::default());
        };
        let allowed = self.allowed(&prices);
        // Where the default is an account's, the judge's model and each of `[[models]]` are an
        // account's that serves them, and only otherwise the default's service's.
        let theirs =
            |model: &str| !at_settings && targets.iter().any(|(_, target)| target.model == model);
        let judge = self.judge.model(&endpoint.model).filter(|m| !theirs(m));
        let entries: Vec<ModelEntry> = (self.entries.iter())
            .filter(|entry| !theirs(entry.id.trim()))
            .cloned()
            .collect();
        let mut gateway = gateway(
            Model::for_endpoint(&endpoint)?,
            &endpoint,
            judge.as_deref(),
            &entries,
            targets.into_iter().map(|(_, target)| target).collect(),
            &allowed,
        )?;
        let images = own_images.into_iter().chain(routed_images);
        let media = super::media::routes(images, &self.constraints);
        for (purpose, targets) in media {
            gateway = gateway.with_route(purpose, targets)?;
        }
        let describe = |group: &[&Target]| self.described(group, &about, catalogs);
        let models = Models {
            default: Some((endpoint.model.clone(), endpoint.provider.provider.clone())),
            offered: offered(&gateway, self.credits, describe),
        };
        Ok(Built {
            gateway: Some(gateway),
            models,
            endpoint: Some(endpoint),
        })
    }

    /// Where the default model is, and whether that is where the settings choose it: where they
    /// name no server, at the server's own account at a maker that serves the model they
    /// choose; else at the server they name, or `GLAVE_BASE_URL`'s default, as with no maker,
    /// so a model none of them serves is never replaced by another; with none chosen, `first`,
    /// the first account's that offers a model.
    fn default_at(
        &self,
        catalogs: &[Catalog],
        first: Option<Endpoint>,
    ) -> Option<(Endpoint, bool)> {
        let Some(configured) = &self.configured else {
            return first.map(|endpoint| (endpoint, false));
        };
        if !self.makers_first {
            return Some((configured.clone(), true));
        }
        if let Some(at) = self.maker_serving(&configured.model, catalogs) {
            return Some((at, false));
        }
        let listed = (self.makers.iter()).all(|a| super::catalog_of(a, catalogs).is_some());
        if listed {
            tracing::warn!(
                model = %configured.model,
                "none of the server's own accounts at the makers serves the model the settings \
                 choose: it is asked for at the model server on this computer"
            );
        }
        Some((configured.clone(), true))
    }

    /// The endpoint of `model` at the first of the server's own accounts at the makers whose
    /// catalog lists it, by its very id, else with a snapshot's date after it ([`undated`]), as
    /// Anthropic lists `claude-haiku-5-5-20261007`: at the id listed. Nothing looser, so a model
    /// on this computer that shares a name with a maker's (Ollama's `deepseek-r1`, DeepInfra's
    /// `deepseek-ai/DeepSeek-R1`) stays where it is.
    fn maker_serving(&self, model: &str, catalogs: &[Catalog]) -> Option<Endpoint> {
        let found = |dated: bool| {
            self.makers.iter().find_map(|account| {
                let listed = super::offered_by(account, catalogs).into_iter();
                let mut ids =
                    listed.filter(|id| *id == model || (dated && undated(id) == Some(model)));
                Some((account, ids.next()?.to_owned()))
            })
        };
        let (account, id) = found(false).or_else(|| found(true))?;
        self.maker_endpoint(account, &id)
    }

    /// The endpoint of `model` at `account`, one of the server's own at a maker: its models
    /// may send nothing for as long as the server's settings say.
    fn maker_endpoint(&self, account: &ProviderConnected, model: &str) -> Option<Endpoint> {
        let mut endpoint = super::endpoint_of(account, model)?;
        if let Some(idle) = self.idle {
            endpoint.provider.idle_timeout = idle;
        }
        Some(endpoint)
    }
}

/// Whether the model the settings choose is sought first among the server's own accounts at the
/// makers: where it holds one and the settings name no server of their own (`GLAVE_BASE_URL`,
/// `[provider]`), whose default is a model server on this computer.
pub(crate) fn among_makers(choices: &Choices) -> bool {
    choices.provider.is_none()
        && std::env::var_os("GLAVE_BASE_URL").is_none()
        && services::any_maker(&services::environment)
}

/// The endpoint model calls go to: the model chosen's, if any is, at the server the settings
/// name, else at `GLAVE_BASE_URL`'s default; the lineup may find it at a maker's instead.
pub(crate) fn endpoint(choices: &Choices) -> anyhow::Result<Option<Endpoint>> {
    let idle = crate::config::idle_timeout()?;
    let Some(model) = &choices.model else {
        return Ok(None);
    };
    let mut endpoint =
        crate::config::endpoint(Some(model.value.clone()), choices.provider.as_ref())?;
    if let Some(idle) = idle {
        endpoint.provider.idle_timeout = idle;
    }
    Ok(Some(endpoint))
}

impl Lineup {
    /// The entry for the model `group` serves, each of its targets described by its own
    /// service's card, `about` says which, or another's of the same model, with who serves it
    /// through the first that is a router, and at the price of the target a call goes to.
    fn described(
        &self,
        group: &[&Target],
        about: &HashMap<String, (Option<&Catalog>, String)>,
        catalogs: &[Catalog],
    ) -> ModelInfo {
        let (mut cards, mut providers, mut routed) = (Vec::new(), Vec::new(), None);
        for target in group {
            let (own, service) = about
                .get(&target.name)
                .cloned()
                .unwrap_or_else(|| (None, service_name(&target.provider)));
            cards.extend(cards_for(&target.model, own, catalogs));
            providers.push(service);
            let openrouter = own.filter(|own| own.kind == ProviderKind::Openrouter);
            routed = routed.or_else(|| Some((openrouter?, target.model.as_str())));
        }
        let first = group.first();
        let id = first.map_or("", |target| target.model.as_str());
        let entry = self.entries.iter().find(|entry| entry.id.trim() == id);
        let name = entry.and_then(|e| e.name.as_deref());
        let price = listed_price(group, self.credits).map(describe::per_token);
        ModelInfo {
            price,
            ..describe::info(id, &cards, providers, name, first.copied(), routed)
        }
    }
}

/// `model` at `provider` through `handle`, as its `catalog`'s card among its chat models
/// describes it, and a router that keeps to people's filters where `provider` is OpenRouter,
/// with who the catalog says serves the model (`providers` shared by its models).
fn target_at(
    handle: &Arc<dyn glave_gateway::Model>,
    provider: &str,
    model: &str,
    catalog: Option<&Catalog>,
    providers: &Arc<[CatalogProvider]>,
) -> Target {
    let card = catalog.and_then(|catalog| {
        let card = catalog.models.iter().find(|card| card.id == model)?;
        Some((card, catalog))
    });
    described_at(handle, (provider, model), card, providers)
}

/// `model` at `provider` through `handle`, as `card` describes it, and a router that keeps to
/// people's filters where `provider` is OpenRouter, with who `card` says serves the model
/// (`providers` shared by its catalog's models).
pub(super) fn described_at(
    handle: &Arc<dyn glave_gateway::Model>,
    (provider, model): (&str, &str),
    card: Option<(&CatalogModel, &Catalog)>,
    providers: &Arc<[CatalogProvider]>,
) -> Target {
    let router = Router {
        providers: Arc::clone(providers),
        endpoints: card
            .map(|(card, _)| card.endpoints.clone())
            .unwrap_or_default(),
    };
    let target =
        Target::new(Arc::clone(handle), provider, model).at_service(service_name(provider));
    describe::described(routing_if_router(target, provider, router), card)
}

#[cfg(test)]
mod tests;
