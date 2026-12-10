//! Checking search terms: how many postings a term finds right now on the
//! user's recipe sources, in the plan's places, and how many of those
//! Questr does not know yet.
//!
//! The ideas review (`ideas.rs`) calls it for the current terms and for
//! candidates, and an idea that adds or swaps terms carries these numbers
//! and a few example postings, so the user sees what a term would bring
//! before clicking Apply. Nothing is stored as a job here.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use ts_rs::TS;

use super::recipe::{self, Listing, Recipe};
use super::scanner::{REQUEST_GAP, feed_searches};
use super::{SOURCE_SELECT, SearchPlan, SourceRow, excluded, is_known, load_plan, matches_terms};
use crate::browser::Browser;
use crate::db::now;

/// Terms one check takes at most: each costs a few requests per source.
pub const MAX_CHECK: usize = 8;
/// Example postings kept per term.
const EXAMPLES: usize = 5;
/// Checks kept in the cache, newest first.
const KEEP: usize = 40;
const KEY: &str = "term_checks";

/// A posting a term found.
#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TermExample {
    pub title: String,
    pub company: Option<String>,
    pub location: Option<String>,
    pub url: String,
}

/// What one term finds now.
#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TermCheck {
    pub term: String,
    /// Postings found (one per address), after the plan's exclusions.
    pub found: u32,
    /// A source had more result pages than a scan reads: `found` is a
    /// lower bound.
    pub more: bool,
    /// Of those, postings Questr does not know yet.
    pub new: u32,
    /// Postings no other term of the same check found.
    pub only_this: u32,
    /// A few of the new postings (or of the known ones, without new).
    pub examples: Vec<TermExample>,
    pub checked_at: i64,
}

/// One term's postings with their source ids, and whether there is more.
type Found = (String, Vec<(Listing, i64)>, bool);

/// Runs every term of `terms` against the enabled recipe sources, in the
/// places of the search plan. Also keeps the results for [`cached`].
pub async fn check(
    db: &SqlitePool,
    browser: &Arc<Browser>,
    terms: &[String],
) -> anyhow::Result<Vec<TermCheck>> {
    let plan = load_plan(db).await?;
    let sources: Vec<SourceRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SOURCE_SELECT} WHERE kind = 'recipe' AND enabled = 1 AND status = 'active' ORDER BY id"
    )))
    .fetch_all(db)
    .await?;
    let recipes: Vec<(i64, Recipe)> = sources
        .iter()
        .filter_map(|s| s.recipe().map(|r| (s.id, r)))
        .collect();
    if recipes.is_empty() {
        anyhow::bail!("No active source Questr reads by itself (a recipe source); terms cannot be checked.");
    }
    let client = recipe::Fetcher::new(Some(browser.clone()));
    let mut feeds: HashMap<i64, Vec<Listing>> = HashMap::new();
    let mut requests = 0u32;

    let mut results: Vec<Found> = Vec::new();
    for term in terms.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
        let one = SearchPlan {
            terms: vec![term.to_string()],
            ..plan.clone()
        };
        let mut seen: HashSet<String> = HashSet::new();
        let mut listings = Vec::new();
        let mut more = false;
        for (source_id, recipe) in &recipes {
            let found = if recipe.is_feed() {
                if !feeds.contains_key(source_id) {
                    let all = read_feed(&client, recipe, &plan, &mut requests).await;
                    feeds.insert(*source_id, all);
                }
                feeds[source_id]
                    .iter()
                    .filter(|l| matches_terms(&one, l))
                    .cloned()
                    .collect()
            } else {
                let (found, full) = read_searches(&client, recipe, &one, &mut requests).await;
                more |= full;
                found
            };
            for listing in found {
                if !excluded(&plan, &listing) && seen.insert(listing.url.clone()) {
                    listings.push((listing, *source_id));
                }
            }
        }
        results.push((term.to_string(), listings, more));
    }

    let t = now();
    let mut out = Vec::new();
    for (i, (term, listings, more)) in results.iter().enumerate() {
        let elsewhere: HashSet<&str> = results
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .flat_map(|(_, (_, l, _))| l.iter().map(|(x, _)| x.url.as_str()))
            .collect();
        let mut new = 0;
        let mut new_examples = Vec::new();
        let mut known_examples = Vec::new();
        for (listing, source_id) in listings {
            let example = TermExample {
                title: listing.title.clone(),
                company: listing.company.clone(),
                location: listing.location.clone(),
                url: listing.url.clone(),
            };
            if is_known(db, *source_id, listing).await? {
                if known_examples.len() < EXAMPLES {
                    known_examples.push(example);
                }
            } else {
                new += 1;
                if new_examples.len() < EXAMPLES {
                    new_examples.push(example);
                }
            }
        }
        out.push(TermCheck {
            term: term.clone(),
            found: listings.len() as u32,
            more: *more,
            new,
            only_this: listings
                .iter()
                .filter(|(l, _)| !elsewhere.contains(l.url.as_str()))
                .count() as u32,
            examples: if new_examples.is_empty() {
                known_examples
            } else {
                new_examples
            },
            checked_at: t,
        });
    }
    remember(db, &out).await?;
    Ok(out)
}

/// The latest check of a term, if it is at most a day old.
pub async fn cached(db: &SqlitePool, term: &str) -> anyhow::Result<Option<TermCheck>> {
    let term = term.trim().to_lowercase();
    Ok(load(db)
        .await?
        .into_iter()
        .find(|c| c.term.to_lowercase() == term && now() - c.checked_at <= 24 * 3600))
}

async fn load(db: &SqlitePool) -> anyhow::Result<Vec<TermCheck>> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(KEY)
        .fetch_optional(db)
        .await?;
    Ok(value
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default())
}

async fn remember(db: &SqlitePool, fresh: &[TermCheck]) -> anyhow::Result<()> {
    let mut all = fresh.to_vec();
    for old in load(db).await? {
        if !all.iter().any(|c| c.term.eq_ignore_ascii_case(&old.term)) {
            all.push(old);
        }
    }
    all.truncate(KEEP);
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(KEY)
    .bind(serde_json::to_string(&all)?)
    .execute(db)
    .await?;
    Ok(())
}

async fn pause(requests: &mut u32) {
    if *requests > 0 {
        tokio::time::sleep(REQUEST_GAP).await;
    }
    *requests += 1;
}

/// Every search of a one-term plan, as a scan reads it (same pages, same
/// remote filter). Returns the postings and whether a last page was full.
async fn read_searches(
    client: &recipe::Fetcher,
    recipe: &Recipe,
    plan: &SearchPlan,
    requests: &mut u32,
) -> (Vec<Listing>, bool) {
    let mut out = Vec::new();
    let mut more = false;
    for search in plan.searches() {
        let mut size = None;
        for page in 0..recipe.pages() {
            pause(requests).await;
            let Ok(listings) = recipe::fetch_page(client, recipe, &recipe.address(&search, page)).await
            else {
                break;
            };
            if listings.is_empty() {
                break;
            }
            let n = listings.len();
            for listing in listings {
                if search.remote && recipe.fields.remote.is_some() && listing.remote != Some(true) {
                    continue;
                }
                out.push(listing);
            }
            // A page shorter than the first is the last one.
            if size.is_some_and(|s| n < s) {
                break;
            }
            let full = size.is_none_or(|s| n >= s);
            size.get_or_insert(n);
            if page + 1 == recipe.pages() && full && recipe.pages() > 1 {
                more = true;
            }
        }
    }
    (out, more)
}

/// All postings of a feed (a source without search), once per check.
async fn read_feed(
    client: &recipe::Fetcher,
    recipe: &Recipe,
    plan: &SearchPlan,
    requests: &mut u32,
) -> Vec<Listing> {
    let mut out = Vec::new();
    for search in feed_searches(plan, recipe) {
        for page in 0..recipe.pages() {
            pause(requests).await;
            match recipe::fetch_page(client, recipe, &recipe.address(&search, page)).await {
                Ok(listings) if !listings.is_empty() => out.extend(listings),
                _ => break,
            }
        }
    }
    out
}
