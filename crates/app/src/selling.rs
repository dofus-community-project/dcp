//! The player's own listings at the marketplace.
//!
//! The game sends them when the selling side of the marketplace opens, then tells of each
//! one added, repriced or taken back. They never leave this machine as such: only their
//! kind, price and roll are shown to the price service, to ask where each stands against
//! what is on sale.

use std::collections::HashMap;

use protocol::Value;
use serde::Serialize;

/// One listing: the kind of item, its price and its roll as (effect, value) pairs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Listing {
    pub gid: u64,
    pub price: u64,
    pub effects: Vec<(u64, u64)>,
    #[serde(skip)]
    pub quantity: u64,
}

/// The player's listings, by the identifier the game gives each.
#[derive(Debug, Default)]
pub struct Selling {
    listings: HashMap<u64, Listing>,
}

fn listed(item: &Value, price: u64) -> Option<(u64, Listing)> {
    let effects = item
        .get("effects")
        .map(Value::list)
        .unwrap_or_default()
        .iter()
        .filter_map(|effect| Some((effect.get("effect")?.number()?, effect.get("value").and_then(Value::number).unwrap_or(0))))
        .collect();
    let quantity = item.get("quantity").and_then(Value::number).unwrap_or(1);
    Some((item.get("instance")?.number()?, Listing { gid: item.get("type")?.number()?, price, effects, quantity }))
}

impl Selling {
    /// Takes a message about the player's listings in. True when they changed.
    pub fn observe(&mut self, name: &str, content: &Value) -> bool {
        match name {
            "own_listings" => {
                self.listings = content
                    .get("listings")
                    .map(Value::list)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|listing| listed(listing.get("item")?, listing.get("price")?.number()?))
                    .collect();
                true
            }
            "listing_added" => {
                let added = content.get("item").zip(content.get("price").and_then(Value::number)).and_then(|(item, price)| listed(item, price));
                added.map(|(instance, listing)| self.listings.insert(instance, listing)).is_some()
            }
            "listing_changed" => {
                let Some(listing) = content.get("listing") else {
                    return false;
                };
                let (Some(was), Some(instance), Some(price)) =
                    (listing.get("was").and_then(Value::number), listing.get("instance").and_then(Value::number), listing.get("price").and_then(Value::number))
                else {
                    return false;
                };
                // The game gives a repriced listing a new identifier.
                let Some(mut known) = self.listings.remove(&was) else {
                    return false;
                };
                known.price = price;
                self.listings.insert(instance, known);
                true
            }
            // A message this plain could be something else: it only counts for a listing
            // that is known.
            "listing_removed" => content.get("instance").and_then(Value::number).is_some_and(|instance| self.listings.remove(&instance).is_some()),
            _ => false,
        }
    }

    /// The listings of single items, the only ones compared for now, in a steady order.
    pub fn single(&self) -> Vec<Listing> {
        let mut out: Vec<Listing> = self.listings.values().filter(|listing| listing.quantity <= 1).cloned().collect();
        out.sort_by(|a, b| (a.gid, a.price, &a.effects).cmp(&(b.gid, b.price, &b.effects)));
        out
    }
}

/// Where the player's listings stand, as the overlay shows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Standing {
    /// Listings compared.
    pub count: usize,
    /// No item at least as good is on sale for less.
    pub best: usize,
    /// The item's prices have never been read on this server.
    pub unread: usize,
    /// Those an item at least as good undercuts, the dearest gap first.
    pub beaten: Vec<Beaten>,
    /// Every listing whose item has been read: its kind, its price, and the cheapest item at
    /// least as good if there is one for less.
    pub listings: Vec<Stand>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stand {
    pub gid: u64,
    pub price: u64,
    pub rival: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Beaten {
    pub name: String,
    pub price: u64,
    /// The cheapest item at least as good.
    pub rival: u64,
    /// How old the reading of the market is, in hours.
    pub hours: f64,
}

impl Standing {
    /// Reads the service's answer; `now` is in seconds.
    pub fn from_answer(answer: &serde_json::Value, now: f64) -> Option<Self> {
        let rows = answer["listings"].as_array()?;
        let mut standing = Standing { count: rows.len(), ..Standing::default() };
        for row in rows {
            let Some(seen) = row["seen"].as_f64() else {
                standing.unread += 1;
                continue;
            };
            if let (Some(gid), Some(price)) = (row["gid"].as_u64(), row["price"].as_u64()) {
                standing.listings.push(Stand { gid, price, rival: row["best"].as_u64() });
            }
            match (row["best"].as_u64(), row["price"].as_u64()) {
                (Some(rival), Some(price)) => standing.beaten.push(Beaten {
                    name: row["name"].as_str().unwrap_or_default().to_owned(),
                    price,
                    rival,
                    hours: ((now - seen) / 3600.0).max(0.0),
                }),
                _ => standing.best += 1,
            }
        }
        standing.beaten.sort_by(|a, b| (b.price - b.rival.min(b.price)).cmp(&(a.price - a.rival.min(a.price))));
        Some(standing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_of_the_service_is_sorted_into_what_the_player_needs() {
        let answer = serde_json::json!({ "listings": [
            { "gid": 1, "price": 3400, "name": "Larvacoiffe", "seen": 1000.0, "cheaper": 0, "best": null },
            { "gid": 2, "price": 3_799_999, "name": "Coiffe Ranshi", "seen": 1000.0, "cheaper": 1, "best": 2_350_000 },
            { "gid": 3, "price": 500, "name": "Autre", "seen": 4600.0, "cheaper": 2, "best": 450 },
            { "gid": 4, "price": 10, "name": null, "seen": null },
        ] });
        let standing = Standing::from_answer(&answer, 8200.0).expect("answer");
        assert_eq!((standing.count, standing.best, standing.unread), (4, 1, 1));
        assert_eq!(standing.beaten.iter().map(|beaten| beaten.name.as_str()).collect::<Vec<_>>(), vec!["Coiffe Ranshi", "Autre"]);
        assert_eq!((standing.beaten[0].rival, standing.beaten[0].hours), (2_350_000, 2.0));
        assert_eq!(standing.listings.len(), 3);
        assert_eq!(standing.listings[1], Stand { gid: 2, price: 3_799_999, rival: Some(2_350_000) });
    }
}
