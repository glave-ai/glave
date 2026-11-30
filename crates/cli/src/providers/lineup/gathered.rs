//! What a lineup gathers from the accounts, read in one order: the server's own OpenRouter (the
//! endpoint its settings choose, read as an account), its own accounts at the makers, then those
//! the person connected. A model at a service is the first such account's that offers it there,
//! so a person's account never takes the place of one of the server's own.

use std::collections::HashMap;
use std::sync::Arc;

use glave_event::{Catalog, CatalogProvider, ProviderConnected, ProviderKind};
use glave_gateway::{PriceList, Target};

use super::{Lineup, target_at};
use crate::config::Endpoint;
use crate::gateway::free_if_here;
use crate::model::Model;
use crate::providers::describe::{rank, service_name};
use crate::providers::media::{Serving, at_maker, at_openrouter};

/// Whose an account is, which says what it offers and how its models are reached.
#[derive(Clone, Copy)]
enum Whose<'a> {
    /// The server's own OpenRouter, its settings' endpoint: only the models they name, among
    /// them the one they choose.
    Settings(&'a str),
    /// One of the server's own accounts at the makers.
    Server,
    /// One the person connected.
    Person,
}

/// What a lineup gathers from its accounts.
#[derive(Default)]
pub(super) struct Gathered<'c> {
    /// Each model's target, with the [`rank`] of its service.
    pub(super) targets: Vec<(u8, Target)>,
    /// The image tiers the server's own accounts at the makers serve through their own APIs:
    /// Google's and OpenAI's.
    pub(super) own_images: Vec<Serving>,
    /// The image tiers through the first router read.
    pub(super) routed_images: Vec<Serving>,
    /// Each target's own catalog, and its service in a person's words.
    pub(super) about: HashMap<String, (Option<&'c Catalog>, String)>,
    /// The endpoint of the first account that offers a model, at that model.
    pub(super) first: Option<Endpoint>,
}

impl Lineup {
    /// What the server's own accounts, then the person's `accounts`, offer, as `catalogs`
    /// describe them, at `prices`.
    pub(super) fn gathered<'c>(
        &self,
        accounts: &[ProviderConnected],
        catalogs: &'c [Catalog],
        prices: &PriceList,
    ) -> anyhow::Result<Gathered<'c>> {
        let own = self.own_account();
        let main = self.configured.as_ref().map(|e| e.model.as_str());
        let settings =
            (own.iter().zip(main)).map(|(account, main)| (account, Whose::Settings(main)));
        let server = self.makers.iter().map(|account| (account, Whose::Server));
        let people = accounts.iter().map(|account| (account, Whose::Person));
        let mut gathered = Gathered::default();
        for (account, whose) in settings.chain(server).chain(people) {
            gathered.add(self, account, whose, catalogs, prices)?;
        }
        Ok(gathered)
    }
}

impl<'c> Gathered<'c> {
    /// The models `account`, `whose` it is, offers that `lineup` allows, priced at `prices`, but
    /// those an account read before offers at the same service.
    fn add(
        &mut self,
        lineup: &Lineup,
        account: &ProviderConnected,
        whose: Whose<'_>,
        catalogs: &'c [Catalog],
        prices: &PriceList,
    ) -> anyhow::Result<()> {
        let endpoint = match whose {
            Whose::Server => lineup.maker_endpoint(account, ""),
            Whose::Settings(_) | Whose::Person => crate::providers::endpoint_of(account, ""),
        };
        let Some(mut endpoint) = endpoint else {
            return Ok(());
        };
        let provider = endpoint.provider.provider.clone();
        let main = match whose {
            Whose::Settings(main) => Some(main),
            Whose::Server | Whose::Person => None,
        };
        let allowed = lineup.allowed_at(account, catalogs, (&provider, main));
        if allowed.is_empty() {
            return Ok(());
        }
        if let (Some(_), Some(configured)) = (main, &lineup.configured) {
            endpoint.provider.idle_timeout = configured.provider.idle_timeout;
        }
        let handle: Arc<dyn glave_gateway::Model> = Arc::new(Model::for_endpoint(&endpoint)?);
        let catalog = crate::providers::catalog_of(account, catalogs);
        let providers: Arc<[CatalogProvider]> =
            catalog.map_or_else(Arc::default, |catalog| catalog.providers.clone().into());
        let order = rank(account.kind, account.url.as_deref());
        let mut kept = None;
        for model in allowed {
            let target = target_at(&handle, &provider, model, catalog, &providers);
            let target = free_if_here(prices.priced(target), &endpoint);
            // Where people pay for what they use, no call to a model no one can price is sent,
            // so none is offered; and an account read before keeps a model at its service.
            let unpriced = lineup.credits && target.held_price().is_none();
            if unpriced || self.about.contains_key(&target.name) {
                continue;
            }
            kept.get_or_insert(model);
            self.about
                .insert(target.name.clone(), (catalog, service_name(&provider)));
            self.targets.push((order, target));
        }
        // One account of the server's own at each maker, so each maker's tiers come once.
        if matches!(whose, Whose::Server) {
            (self.own_images).extend(at_maker(&handle, &provider, catalog, prices));
        }
        if self.routed_images.is_empty() && account.kind == ProviderKind::Openrouter {
            self.routed_images = at_openrouter(&handle, catalog, &providers);
        }
        if let Some(model) = kept {
            model.clone_into(&mut endpoint.model);
            self.first.get_or_insert(endpoint);
        }
        Ok(())
    }
}
