//! Web search through the gateway (`specs/gateway.md`, "Web search"): served only where the
//! server has a search service, and, where credits are kept, each search held at its price for
//! one, the server's own else glave's list's, and charged as `search`; refused with a sentence
//! when the balance can't pay.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use glave_event::{Body, CostKind, Principal};
use glave_gateway::{Gateway, PriceList, Routes, WebSearch};
use glave_ports::settings::PriceEntry;
use glave_ports::testing::FaultyLog;
use glave_ports::{EventLog as _, ModelProvider, ProviderError, Purpose, Scope, SearchAsk, Unpaid};

use crate::support::{Fake, balance, block_on, dollars, funded_on, org, paid, person, request};

/// Brave's search, as the price list names it.
const BRAVE: &str = "api.search.brave.com";

/// What one search at Brave costs, as glave's list says: half a cent, $5 for 1,000.
const PRICE: i64 = 5_000_000;

fn ask() -> SearchAsk {
    SearchAsk {
        query: "rust async runtimes".into(),
        count: 5,
    }
}

/// A gateway searching through `fake` at what `prices` say a search at Brave costs.
fn searching_at(fake: &Arc<Fake>, prices: &PriceList) -> Gateway {
    let routes = Routes::new(vec![Fake::new("chat").target("m")]).unwrap();
    Gateway::new(routes).with_search(Some(WebSearch {
        handle: Arc::clone(fake) as Arc<dyn glave_gateway::Model>,
        price: prices.search_price(BRAVE).unwrap(),
    }))
}

/// A gateway searching through `fake` at glave's own price for a search at Brave.
fn searching(fake: &Arc<Fake>) -> Gateway {
    searching_at(fake, &PriceList::built_in().unwrap())
}

/// Each charge's kind and amount in `log`'s credits ledger, in order.
fn charges(log: &FaultyLog) -> Vec<(CostKind, i64)> {
    let scope = Scope::of_organization(org());
    let ledger = glave_ports::stream::Reserved::Credits.id();
    let events = block_on!(log.read(&scope, ledger, None, 100)).unwrap();
    events
        .into_iter()
        .filter_map(|raw| match glave_event::decode(raw).unwrap().body {
            Body::CreditsCharged(charged) => Some((charged.kind, charged.amount.nanos.get())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_search_is_served_only_where_the_server_has_a_search_service() {
    let chat = Fake::new("chat");
    let without = Gateway::new(Routes::new(vec![chat.target("m")]).unwrap());
    assert!(!without.serves(Purpose::WebSearch), "never main's route");
    let refused = block_on!(without.search(&request(Purpose::WebSearch), &ask())).unwrap_err();
    assert!(
        matches!(&refused, ProviderError::Unserved { reason, .. } if reason.contains("web search")),
        "{refused:?}"
    );
    assert_eq!(chat.calls.load(Ordering::SeqCst), 0);

    let service = Fake::new("search");
    let with = searching(&service);
    assert!(with.serves(Purpose::WebSearch) && with.serves(Purpose::Main));
    let found = block_on!(with.search(&request(Purpose::WebSearch), &ask())).unwrap();
    assert_eq!(found.hits[0].title, "rust async runtimes");
    assert_eq!(service.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn a_search_is_held_at_its_price_charged_as_search_and_refused_when_nothing_is_left() {
    let log = FaultyLog::default();
    let credits = funded_on(&log, 0);
    let service = Fake::new("search");
    let gateway = searching(&service).with_credits(Arc::clone(&credits));
    let out = block_on!(gateway.search(&paid(request(Purpose::WebSearch)), &ask())).unwrap_err();
    assert!(
        matches!(out, ProviderError::Unpaid(Unpaid::Spent)),
        "out of credits: {out:?}"
    );
    assert!(out.to_string().contains("balance is used up"), "{out}");
    assert_eq!(service.calls.load(Ordering::SeqCst), 0, "never sent");

    let by = Principal::person(person());
    block_on!(credits.add(org(), dollars(PRICE * 3), "order-2", by)).unwrap();
    block_on!(gateway.search(&paid(request(Purpose::WebSearch)), &ask())).unwrap();
    assert_eq!(balance(&credits), PRICE * 2);
    assert_eq!(charges(&log), [(CostKind::Search, PRICE)]);

    // Where no one says whose work it is, nothing is held or charged.
    block_on!(gateway.search(&request(Purpose::WebSearch), &ask())).unwrap();
    assert_eq!(balance(&credits), PRICE * 2);
}

#[test]
fn a_search_refused_is_charged_nothing_and_one_left_unanswered_its_price() {
    let log = FaultyLog::default();
    let credits = funded_on(&log, PRICE * 4);
    let limited = ProviderError::Http {
        status: 429,
        body: "rate limited".into(),
    };
    let gateway = searching(&Fake::failing("search", limited)).with_credits(Arc::clone(&credits));
    assert!(block_on!(gateway.search(&paid(request(Purpose::WebSearch)), &ask())).is_err());
    assert_eq!(
        balance(&credits),
        PRICE * 4,
        "a refused search is not billed"
    );
    let silent = ProviderError::Timeout { seconds: 30 };
    let gateway = searching(&Fake::failing("search", silent)).with_credits(Arc::clone(&credits));
    assert!(block_on!(gateway.search(&paid(request(Purpose::WebSearch)), &ask())).is_err());
    assert_eq!(balance(&credits), PRICE * 3, "it may have been billed");
}

#[test]
fn a_search_is_charged_at_the_server_s_own_price_where_its_settings_set_one() {
    // As `[[prices]]` in the server's own settings writes it: a cent a search.
    let own: PriceEntry = toml::from_str(
        "service = \"api.search.brave.com\"\nmodel = \"search\"\nper_request = \"0.01\"\n\
         date = \"2026-11-29\"\npage = \"https://example.com/pricing\"",
    )
    .unwrap();
    let prices = PriceList::built_in().unwrap().under(vec![own]).unwrap();
    let log = FaultyLog::default();
    let credits = funded_on(&log, PRICE * 4);
    let gateway = searching_at(&Fake::new("search"), &prices).with_credits(Arc::clone(&credits));
    block_on!(gateway.search(&paid(request(Purpose::WebSearch)), &ask())).unwrap();
    assert_eq!(charges(&log), [(CostKind::Search, PRICE * 2)]);
    assert_eq!(balance(&credits), PRICE * 2);
}
