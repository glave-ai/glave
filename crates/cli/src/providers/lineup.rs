//! Which models glave runs: the model the flags, the environment or `config.toml` choose, at
//! its endpoint, first and the default, as before; then the models of the server's own
//! accounts and of those the person connected, the first account's first model the default
//! when nothing else chooses one. Where the server keeps credits, a model no one can price is
//! not offered. Built again whenever the accounts change.

use std::collections::HashMap;
use std::sync::Arc;

use glave_config::policy::{Choices, Constraints, ModelEntry, Source, check_model};
use glave_event::{Catalog, CatalogModel, CatalogProvider, ProviderConnected, ProviderKind};
use glave_gateway::{Gateway, PriceList, Router, Target};
use glave_ports::settings::{Judge, PriceEntry};
use glave_session::Models;
use glave_session::protocol::ModelInfo;

use crate::config::Endpoint;
use crate::gateway::{Allowed, free_if_here, gateway, offered, routing_if_router};
use crate::model::Model;
use crate::setup::Setup;

use super::describe::{self, cards_for, rank, service_name};
use super::services;

/// What the models are built from, kept to build them again.
#[derive(Clone)]
pub(crate) struct Lineup {
    /// The endpoint the settings choose, when they choose a model.
    pub(crate) configured: Option<Endpoint>,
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
            makers: services::makers(&|name| std::env::var(name).ok()),
        }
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

    /// What models cost: the payer's own prices, then glave's list, each winning over a
    /// catalog's where it names a model at its service.
    fn prices(&self) -> anyhow::Result<PriceList> {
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
    /// in the order of their services' [`rank`].
    pub(crate) fn build(
        &self,
        accounts: &[ProviderConnected],
        catalogs: &[Catalog],
    ) -> anyhow::Result<Built> {
        let prices = self.prices()?;
        let mut targets: Vec<(u8, Target)> = Vec::new();
        let mut media = Vec::new();
        let mut about = HashMap::new();
        let mut first = None;
        let own = self.own_account();
        let main = self.configured.as_ref().map(|e| e.model.as_str());
        // Only the server's own OpenRouter is narrowed to the models its settings name.
        let accounts = own
            .iter()
            .map(|account| (account, main))
            .chain(self.makers.iter().map(|account| (account, None)))
            .chain(accounts.iter().map(|account| (account, None)));
        for (account, own_main) in accounts {
            let Some(mut endpoint) = super::endpoint_of(account, "") else {
                continue;
            };
            let provider = endpoint.provider.provider.clone();
            let allowed = self.allowed_at(account, catalogs, (&provider, own_main));
            if allowed.is_empty() {
                continue;
            }
            if let Some(configured) = self.configured.as_ref().filter(|_| own_main.is_some()) {
                endpoint.provider.idle_timeout = configured.provider.idle_timeout;
            }
            let handle: Arc<dyn glave_gateway::Model> = Arc::new(Model::for_endpoint(&endpoint)?);
            let catalog = super::catalog_of(account, catalogs);
            let providers: Arc<[CatalogProvider]> =
                catalog.map_or_else(Arc::default, |catalog| catalog.providers.clone().into());
            let mut kept = None;
            for model in allowed {
                let target = target_at(&handle, &provider, model, catalog, &providers);
                let target = free_if_here(prices.priced(target), &endpoint);
                // Where people pay for what they use, no call to a model no one can price is
                // sent, so none is offered.
                if self.credits && target.price.is_none() {
                    continue;
                }
                kept.get_or_insert(model);
                about.insert(target.name.clone(), (catalog, service_name(&provider)));
                targets.push((rank(account.kind), target));
            }
            if media.is_empty() && account.kind == ProviderKind::Openrouter {
                media = super::media::routes(&handle, catalog, &providers, &self.constraints);
            }
            if let Some(model) = kept {
                model.clone_into(&mut endpoint.model);
                first.get_or_insert(endpoint);
            }
        }
        // Stable: each service's models keep their order.
        targets.sort_by_key(|(rank, _)| *rank);
        let Some(endpoint) = self.configured.clone().or(first) else {
            return Ok(Built::default());
        };
        let allowed = self.allowed(&prices);
        let judge = self.judge.model(&endpoint.model);
        let mut gateway = gateway(
            Model::for_endpoint(&endpoint)?,
            &endpoint,
            judge.as_deref(),
            &self.entries,
            targets.into_iter().map(|(_, target)| target).collect(),
            &allowed,
        )?;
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
}

/// The endpoint model calls go to: the model chosen's, if any is.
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
    /// service's card, `about` says which, or another's of the same model, and with who serves
    /// it through the first that is a router.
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
        describe::info(id, &cards, providers, name, first.copied(), routed)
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
