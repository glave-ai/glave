//! The gateway as a model provider: each call goes by its purpose's route, to the first target
//! that can serve it and its credits can pay for, and comes back saying who served it.

use std::sync::Arc;

use glave_event::{Cost, CostKind, Currency, Money, TokenCounts};
use glave_ports::{
    Completion, Delta, EndUser, EndUsers, EventLog, Failure, Made, MediaAsk, ModelProvider,
    ModelRequest, ProviderError, Purpose, Route, SearchAsk, SearchResults, Served, Unpaid,
};
use tracing::Instrument as _;

use crate::credits::{Charging, Credits, Paying};
use crate::estimate::Needs;
use crate::filtering::{Filtering, Keeping};
use crate::media;
use crate::plan::{candidates, prepare};
use crate::price::Price;
use crate::routes::{RouteError, Routes};
use crate::search::{self, WebSearch};
use crate::target::Target;
use crate::telemetry;
use glave_event::Filters;

/// The output a call's worst case counts when neither the request nor the target sets a limit.
const DEFAULT_OUTPUT_TOKENS: u32 = 32_768;

/// What a call asks of the target that serves it: an answer streamed as it comes, or what a
/// media tool's call makes.
enum Call<'a> {
    Answer(&'a mut (dyn FnMut(Delta) + Send)),
    Make(&'a MediaAsk),
}

/// Model calls routed by purpose, with fallback, credits and metering.
#[derive(Debug)]
pub struct Gateway {
    routes: Routes,
    /// The organizations' credits each call with a payer is charged to; none where the
    /// server keeps none.
    credits: Option<Arc<dyn Charging>>,
    /// Where each call with a payer finds its person's filters among a router's providers;
    /// none where the host keeps none.
    filters: Option<Arc<dyn Filtering>>,
    /// What the server allows for every call, whoever's it is, which nothing a person chooses
    /// loosens: where providers may be based, and that they keep nothing.
    floor: Option<Filters>,
    /// The service the web is searched through; none where the server has none.
    search: Option<WebSearch>,
    /// What tells each call's provider, anonymously, which person it works for; none where
    /// the server holds no secret to make the ids with, which sends none.
    end_users: Option<EndUsers>,
}

impl Gateway {
    /// A gateway over `routes`, charging no credits.
    pub fn new(routes: Routes) -> Self {
        Self {
            routes,
            credits: None,
            filters: None,
            floor: None,
            search: None,
            end_users: None,
        }
    }

    /// Tells each call's provider which person it works for, by the id `end_users` makes them
    /// (`specs/gateway.md`, "Whose call it is").
    #[must_use]
    pub fn with_end_users(mut self, end_users: Option<EndUsers>) -> Self {
        self.end_users = end_users;
        self
    }

    /// Searches the web through `search`, paid at its price where credits are kept.
    #[must_use]
    pub fn with_search(mut self, search: Option<WebSearch>) -> Self {
        self.search = search;
        self
    }

    /// Charges each call that says whose work it is to its organization's `credits`.
    #[must_use]
    pub fn with_credits<L: EventLog + 'static>(mut self, credits: Arc<Credits<L>>) -> Self {
        self.credits = Some(credits);
        self
    }

    /// Sends every call only to providers `floor` allows, a person's filters within it.
    #[must_use]
    pub fn with_floor(mut self, floor: Option<Filters>) -> Self {
        self.floor = floor;
        self
    }

    /// Sends each call that says whose work it is only as its person's `filters` ask.
    #[must_use]
    pub fn with_filters(mut self, filters: Arc<dyn Filtering>) -> Self {
        self.filters = Some(filters);
        self
    }

    pub fn routes(&self) -> &Routes {
        &self.routes
    }

    /// Gives `purpose` its own targets, as [`Routes::with_route`] does: a media tool's, which
    /// `main`'s never serve.
    pub fn with_route(
        mut self,
        purpose: Purpose,
        targets: Vec<Target>,
    ) -> Result<Self, RouteError> {
        self.routes = self.routes.with_route(purpose, targets)?;
        Ok(self)
    }

    /// Serves `request` on `targets`, tried in order, as `call` asks.
    async fn serve(
        &self,
        targets: &[Target],
        request: &ModelRequest,
        mut call: Call<'_>,
    ) -> Result<Made, ProviderError> {
        let needs = Needs::of(request);
        // Filters choose among a router's providers: where none is among the targets, they
        // change nothing, and are not read.
        let routed = targets.iter().any(|target| target.router.is_some());
        let filters = match (&self.filters, request.payer) {
            (Some(filters), Some(payer)) if routed => filters.filters(payer).await?,
            _ => None,
        };
        let keeping = Keeping::within(self.floor.as_ref(), filters);
        // Only a call that works for a person says whose it is: a server's own work is no
        // one's.
        let end_user = match (&self.end_users, request.payer) {
            (Some(end_users), Some(payer)) => payer.person.map(|p| end_users.id(payer.org, p)),
            _ => None,
        };
        let targets = candidates(targets, request, &keeping, &needs)?;
        let mut failed: Option<ProviderError> = None;
        let mut unpaid: Option<ProviderError> = None;
        for (target, route) in targets {
            let paying = match self.pay(request, target, &needs).await {
                Ok(paying) => paying,
                Err(error) if error.is_transient() => {
                    failed = Some(error);
                    continue;
                }
                Err(refused) => {
                    unpaid.get_or_insert(refused);
                    continue;
                }
            };
            let sent = (request, (route.as_ref(), end_user.as_ref()));
            let sent = Self::send_to(target, sent, &needs, paying.as_ref(), &mut call).await;
            match sent {
                Ok((made, reported)) => {
                    if let Some(paying) = paying {
                        let usage = &made.completion.usage;
                        let used = (usage.counts(), made.images_in, usage.estimated());
                        paying.settle(reported, used).await;
                    }
                    return Ok(made);
                }
                Err(error) => {
                    if let Some(paying) = paying {
                        paying.broke(&error).await;
                    }
                    // A failure that may pass, or a model this target doesn't have, moves on to
                    // the next target; any other is final.
                    if !error.passes_on() {
                        return Err(error);
                    }
                    failed = Some(error);
                }
            }
        }
        Err(match (failed, unpaid) {
            (Some(error), _) | (None, Some(error)) => error,
            (None, None) => ProviderError::Unserved {
                failure: Failure::Rejected,
                reason: format!("the {} route has no targets", request.purpose.id()),
            },
        })
    }
}

impl Gateway {
    /// Sends `request` to `target`, as its route's purpose and the target take it, with what
    /// `sent_with`'s route asks of a router and the person it names, noting what comes for
    /// `paying`, and says who served it, beside the cost its provider reported; its cost is its
    /// target's price when its provider reports none ([`priced`]).
    async fn send_to(
        target: &Target,
        (request, sent_with): (&ModelRequest, (Option<&Route>, Option<&EndUser>)),
        needs: &Needs<'_>,
        paying: Option<&Paying<'_>>,
        call: &mut Call<'_>,
    ) -> Result<(Made, Option<Money>), ProviderError> {
        let (sent, stripped) = prepare(request, sent_with, target, needs);
        let effort = sent.effort.clone();
        let span = telemetry::model_call(request.purpose.id(), &target.name);
        let sent = match call {
            Call::Answer(on_delta) => {
                let mut counted = |delta: Delta| {
                    if let Some(paying) = paying {
                        paying.saw(&delta);
                    }
                    on_delta(delta);
                };
                let answered = target.handle.send(&sent, &mut counted);
                let answered = answered.instrument(span.clone()).await;
                answered.map(|completion| Made {
                    files: Vec::new(),
                    completion,
                    images_in: 0,
                })
            }
            Call::Make(ask) => {
                let ask = media::sent_to(ask, target, request.purpose);
                let made = target.handle.make(&sent, &ask);
                made.instrument(span.clone()).await
            }
        };
        let sent = sent.map(
            |Made {
                 files,
                 mut completion,
                 images_in,
             }| {
                let reported = completion.cost.as_ref().map(|cost| cost.amount);
                let held = paying.map(|_| (request, needs));
                priced(target, held, &mut completion, images_in);
                completion.served = Some(Served {
                    route: request.purpose.id().to_owned(),
                    target: target.name.clone(),
                    service: target.service.clone(),
                    effort,
                    reasoning_stripped: stripped,
                });
                let made = Made {
                    files,
                    completion,
                    images_in,
                };
                (made, reported)
            },
        );
        let ended = sent.as_ref().map(|(made, _)| &made.completion);
        telemetry::model_ended(&span, request.purpose.id(), &target.name, ended);
        sent
    }

    /// Holds a call's worst case at `target` against the credits of the organization whose
    /// work it is, where this gateway keeps credits and the call says whose it is. A target
    /// with no price in dollars can't be held, so it is refused.
    async fn pay<'a>(
        &'a self,
        request: &ModelRequest,
        target: &'a Target,
        needs: &Needs<'_>,
    ) -> Result<Option<Paying<'a>>, ProviderError> {
        let (Some(credits), Some(payer)) = (self.credits.as_deref(), request.payer) else {
            return Ok(None);
        };
        let Some(price) = target
            .price
            .as_ref()
            .filter(|p| p.currency == Currency::USD)
        else {
            let model = target.model.clone();
            return Err(ProviderError::Unpaid(Unpaid::Unpriced { model }));
        };
        let worst = worst(target, request, needs, price);
        // Never more read than its window holds.
        let window = target.can.context_tokens.unwrap_or(u64::MAX);
        let input = needs.read_tokens().min(window);
        let kind = if request.purpose.is_media() {
            CostKind::Media
        } else {
            CostKind::Model
        };
        Paying::hold(credits, payer, worst, (price, input), kind)
            .await
            .map(Some)
    }
}

impl ModelProvider for Gateway {
    async fn complete(
        &self,
        request: &ModelRequest,
        on_delta: &mut (dyn FnMut(Delta) + Send),
    ) -> Result<Completion, ProviderError> {
        let targets = self.routes.for_model(request.purpose, &request.model);
        let made = self.serve(&targets, request, Call::Answer(on_delta)).await;
        made.map(|made| made.completion)
    }

    /// A media tool's call, by its purpose's own route, to its tier's targets or the first
    /// that can honour it, held and charged as `media`.
    async fn make(&self, request: &ModelRequest, ask: &MediaAsk) -> Result<Made, ProviderError> {
        let route = self.routes.targets(request.purpose);
        let targets = media::chosen(route, request, ask)?;
        self.serve(&targets, request, Call::Make(ask)).await
    }

    /// A search, through the server's search service, held and charged as `search`.
    async fn search(
        &self,
        request: &ModelRequest,
        ask: &SearchAsk,
    ) -> Result<SearchResults, ProviderError> {
        let Some(search) = &self.search else {
            return Err(search::unserved());
        };
        search.search(self.credits.as_deref(), request, ask).await
    }

    /// Whether calls for `purpose` are served: a search where the server searches, a media
    /// tool's only by a route of its own, an edit only by a target that takes images in, and,
    /// where credits are kept, only when one of those is priced, as an unpriced one is refused.
    fn serves(&self, purpose: Purpose) -> bool {
        if purpose == Purpose::WebSearch {
            return self.search.is_some();
        }
        let priced = |target: &Target| {
            (target.price.as_ref()).is_some_and(|price| price.currency == Currency::USD)
        };
        let able = |target: &&Target| purpose != Purpose::ImageEdit || media::takes_images(target);
        let route: Vec<&Target> = self.routes.targets(purpose).iter().filter(able).collect();
        let paid = self.credits.is_none() || route.iter().any(|target| priced(target));
        self.routes.serves(purpose) && (!purpose.is_media() || (!route.is_empty() && paid))
    }
}

/// The most a call to `target` could cost at its `price`, in dollars: the input, its files' too,
/// estimated cautiously but never more than the target's window holds, a media call's images
/// at the price of images in, and the longest answer allowed, a media tier's own most.
fn worst(target: &Target, request: &ModelRequest, needs: &Needs<'_>, price: &Price) -> Money {
    let output = (target.tier.as_ref().map(|tier| tier.output_tokens))
        .or(target.output_for(request, needs.reserve_tokens()))
        // A turn's cap not sent to a model nothing is known of still bounds what is held.
        .or(request.max_output_tokens)
        .or(target.can.max_output_tokens)
        .unwrap_or(DEFAULT_OUTPUT_TOKENS);
    let media = request.purpose.is_media();
    let input = needs.held_tokens(media);
    let images = if media { needs.images_held() } else { 0 };
    let counts = TokenCounts {
        input: target
            .can
            .context_tokens
            .map_or(input, |window| input.min(window)),
        output: u64::from(output),
        ..TokenCounts::default()
    };
    Money {
        nanos: price.nanos(&counts, images),
        currency: Currency::USD,
    }
}

/// Puts on `completion`, the answer of `target` that read `images_in` tokens of images, the
/// cost its receipt says where its provider said none: its usage at its price; or, for a media
/// call billed whole whose answer says nothing of what it used, where it pays from credits
/// (`held` names its request and what it needs), its hold, which is what credits charge it
/// ([`Paying::settle`]), so its receipt says what was charged. Elsewhere such an answer's
/// receipt says no cost, as nothing computes one.
fn priced(
    target: &Target,
    held: Option<(&ModelRequest, &Needs<'_>)>,
    completion: &mut Completion,
    images_in: u64,
) {
    let Some(price) = target.price.as_ref().filter(|_| completion.cost.is_none()) else {
        return;
    };
    let counts = completion.usage.counts();
    if counts != TokenCounts::default() {
        completion.cost = Some(price.cost(&counts, images_in));
    } else if let Some((request, needs)) = held.filter(|(request, _)| request.purpose.is_media()) {
        completion.cost = Some(Cost {
            amount: worst(target, request, needs, price),
            price_list: price.list.clone(),
        });
    }
}
