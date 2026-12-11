//! A recipe says how Questr reads a job site by itself: which address gives
//! the results of one search, and how to find the listings in the answer.
//! An agent learns it once per site ("learning a source"); after that the
//! backend searches without the agent and without tokens.
//!
//! Every recipe is checked by running it: it counts only when it finds
//! listings.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::browser::{self, Browser};

/// Result pages read per search, at most.
pub const MAX_PAGES: u32 = 5;
const DEFAULT_PAGES: u32 = 2;
const MAX_BYTES: usize = 8 * 1024 * 1024;
/// Pauses before trying a failed request again.
const RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(5)];
/// How long a page may take in Questr's browser, bot check included.
const BROWSER_WAIT: Duration = Duration::from_secs(45);
pub(crate) const USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    /// A JSON API: `items` and `fields` say where the listings are.
    #[default]
    Json,
    /// An HTML page: links that match `linkPattern` are the listings, or
    /// the matches of `itemPattern` when the listings are not plain links.
    Html,
}

/// Where a listing's values are in one JSON item. Each value is a template:
/// `{path}` is replaced by the value at that dot path in the item
/// (`{company.name}`, `{locations.0.city}`); other text stays as it is, so
/// `https://example.com/jobs/{id}` builds a link from an id.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Fields {
    /// The link to the posting. Required.
    pub url: String,
    /// The job title. Required.
    pub title: String,
    pub company: Option<String>,
    /// City or region.
    pub location: Option<String>,
    /// The posting text, if the results carry it.
    pub description: Option<String>,
    /// When it was published.
    pub posted: Option<String>,
    /// The site's own id for the posting.
    pub id: Option<String>,
    /// Whether remote work is possible: "true"/"false" (or yes/no, 1/0).
    pub remote: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Recipe {
    /// The address of one result page. Placeholders: {query} (one search
    /// term), {location} (a city, empty for remote searches), {radius}
    /// (km) and {page}. Query parameters left empty are dropped. Without
    /// {query} the address is a feed: Questr keeps the listings whose title
    /// matches a search term.
    pub url: String,
    /// The address for remote searches, with the same placeholders, if the
    /// site has a remote filter. Without it remote searches use `url` with
    /// an empty {location} and keep listings whose `remote` field is true.
    #[serde(default)]
    pub remote_url: Option<String>,
    /// HTTP headers the site needs, for example an API key it publishes in
    /// its own web app. Never cookies or personal logins.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub format: Format,
    /// JSON: dot path to the array of listings ("" when the answer is the
    /// array itself).
    #[serde(default)]
    pub items: String,
    /// JSON: where each listing's values are.
    #[serde(default)]
    pub fields: Fields,
    /// HTML: a regular expression that the absolute link of every listing
    /// matches, and no other link on the page.
    #[serde(default)]
    pub link_pattern: Option<String>,
    /// HTML, instead of `linkPattern`, for pages whose listings are not plain
    /// links (cards with `href="#"` that JavaScript opens): a regular
    /// expression that matches once per listing, with named groups such as
    /// `(?P<id>\d+)` and `(?P<title>[^<]+)`. Each match is one item for
    /// `fields`: `"url": "https://example.com/job?id={id}"`,
    /// `"title": "{title}"`. Use `(?s)` to let `.` match line breaks.
    #[serde(default)]
    pub item_pattern: Option<String>,
    /// The number {page} has on the first page: 0 or 1.
    #[serde(default = "one")]
    pub first_page: u32,
    /// Result pages to read per search, 1 to 5. Default 2.
    #[serde(default)]
    pub max_pages: Option<u32>,
    /// Anything worth knowing about the site, in English.
    #[serde(default)]
    pub notes: String,
}

fn one() -> u32 {
    1
}

/// One posting as a source lists it.
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub url: String,
    pub title: String,
    pub company: Option<String>,
    pub location: Option<String>,
    #[serde(skip_serializing)]
    pub description: Option<String>,
    pub posted: Option<String>,
    pub external_id: Option<String>,
    pub remote: Option<bool>,
}

/// One search: a term in one place.
#[derive(Clone, Debug, Default)]
pub struct Search {
    pub query: String,
    pub location: String,
    pub radius_km: u32,
    pub remote: bool,
}

impl Recipe {
    /// Checks the shape before anything is fetched.
    pub fn validate(&self) -> Result<(), String> {
        for (name, template) in [("url", Some(&self.url)), ("remoteUrl", self.remote_url.as_ref())] {
            let Some(template) = template else { continue };
            let sample = fill(template, &Search::default(), 1);
            let parsed =
                reqwest::Url::parse(&sample).map_err(|e| format!("{name} is not a valid address: {e}"))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(format!("{name} must start with https://"));
            }
            if !parsed.username().is_empty() || parsed.password().is_some() {
                return Err(format!("{name} must not contain a login"));
            }
        }
        let has_query = |t: &str| t.contains("{query}");
        if let Some(remote) = &self.remote_url
            && has_query(remote) != has_query(&self.url)
        {
            return Err("url and remoteUrl must both have {query}, or both be feeds without it.".into());
        }
        for key in self.headers.keys() {
            let k = key.to_ascii_lowercase();
            if k == "cookie" || k == "authorization" {
                return Err(format!("The header {key} is not allowed: recipes use no logins."));
            }
        }
        match self.format {
            Format::Json => {
                if self.fields.url.trim().is_empty() || self.fields.title.trim().is_empty() {
                    return Err("fields.url and fields.title are required for JSON.".into());
                }
            }
            Format::Html => match (&self.link_pattern, &self.item_pattern) {
                (Some(_), Some(_)) => {
                    return Err("Give linkPattern or itemPattern for HTML, not both.".into());
                }
                (None, None) => return Err("linkPattern or itemPattern is required for HTML.".into()),
                (Some(pattern), None) => {
                    Regex::new(pattern)
                        .map_err(|e| format!("linkPattern is not a valid regular expression: {e}"))?;
                }
                (None, Some(pattern)) => {
                    let regex = Regex::new(pattern)
                        .map_err(|e| format!("itemPattern is not a valid regular expression: {e}"))?;
                    let groups: Vec<&str> = regex.capture_names().flatten().collect();
                    if groups.is_empty() {
                        return Err(
                            "itemPattern needs named groups, such as (?P<id>\\d+) and (?P<title>[^<]+)."
                                .into(),
                        );
                    }
                    if self.fields.url.trim().is_empty() || self.fields.title.trim().is_empty() {
                        return Err("fields.url and fields.title are required with itemPattern.".into());
                    }
                    for (name, template) in [("url", &self.fields.url), ("title", &self.fields.title)] {
                        for c in PLACEHOLDER.captures_iter(template) {
                            if !groups.contains(&&c[1]) {
                                return Err(format!(
                                    "fields.{name} uses {{{}}}, but itemPattern has no group of that name. Its groups: {}",
                                    &c[1],
                                    groups.join(", ")
                                ));
                            }
                        }
                    }
                }
            },
        }
        if self.first_page > 1 {
            return Err("firstPage must be 0 or 1.".into());
        }
        if self.max_pages.is_some_and(|p| p == 0 || p > MAX_PAGES) {
            return Err(format!("maxPages must be between 1 and {MAX_PAGES}."));
        }
        Ok(())
    }

    pub fn is_feed(&self) -> bool {
        !self.url.contains("{query}")
    }

    pub fn pages(&self) -> u32 {
        if !self.url.contains("{page}") && !self.remote_url.as_deref().is_some_and(|u| u.contains("{page}")) {
            return 1;
        }
        self.max_pages.unwrap_or(DEFAULT_PAGES).clamp(1, MAX_PAGES)
    }

    /// The address of one result page. `page` counts from 0.
    pub fn address(&self, search: &Search, page: u32) -> String {
        let template = match (&self.remote_url, search.remote) {
            (Some(remote), true) => remote,
            _ => &self.url,
        };
        let location_search = Search {
            location: if search.remote && self.remote_url.is_none() {
                String::new()
            } else {
                search.location.clone()
            },
            ..search.clone()
        };
        drop_empty_params(&fill(template, &location_search, page + self.first_page))
    }
}

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::limited(5))
        // Some sites stall a reused connection; a scan makes few requests.
        .pool_max_idle_per_host(0)
        .build()
        .expect("HTTP client")
}

/// Why a result page gave no listings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchError {
    pub message: String,
    /// The answer looks like a search without results (an HTTP 404, or an
    /// HTML page without a single listing link) rather than a broken
    /// recipe. Many sites answer so when nothing matches one term.
    pub maybe_empty: bool,
    /// The page shows a check that a person has to pass in Questr's
    /// browser: this address.
    pub needs_person: Option<String>,
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<String> for FetchError {
    fn from(message: String) -> Self {
        FetchError {
            message,
            maybe_empty: false,
            needs_person: None,
        }
    }
}

/// Reads result pages: over plain HTTP, and through Questr's browser for a
/// site that refuses plain requests (an "Access Denied", a bot check such as
/// Anubis or Cloudflare's "Just a moment" that a normal browser passes).
pub struct Fetcher {
    client: reqwest::Client,
    browser: Option<Arc<Browser>>,
    /// Hosts that refused plain requests in this run: their next pages go
    /// through the browser straight away.
    blocked: Mutex<HashSet<String>>,
}

impl Fetcher {
    /// `browser`: None reads over plain HTTP only.
    pub fn new(browser: Option<Arc<Browser>>) -> Self {
        Self {
            client: client(),
            browser,
            blocked: Mutex::new(HashSet::new()),
        }
    }

    /// Whether a page of this host was read through the browser.
    pub fn used_browser(&self) -> bool {
        !self.blocked.lock().unwrap().is_empty()
    }
}

/// The answer refuses the request rather than answering it.
pub fn refused(status: reqwest::StatusCode, text: &str) -> bool {
    use reqwest::StatusCode;
    matches!(
        status,
        StatusCode::FORBIDDEN
            | StatusCode::UNAUTHORIZED
            | StatusCode::TOO_MANY_REQUESTS
            | StatusCode::SERVICE_UNAVAILABLE
    ) && text.len() < 200_000
        || browser::looks_like_check(text)
}

/// Fetches one result page and reads its listings.
pub async fn fetch_page(
    fetcher: &Fetcher,
    recipe: &Recipe,
    address: &str,
) -> Result<Vec<Listing>, FetchError> {
    let host = reqwest::Url::parse(address)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default();
    let known_blocked = fetcher.blocked.lock().unwrap().contains(&host);
    let (status, final_url, text) = if known_blocked {
        (
            reqwest::StatusCode::OK,
            reqwest::Url::parse(address).map_err(|e| format!("{address}: {e}"))?,
            String::new(),
        )
    } else {
        fetch_http(&fetcher.client, recipe, address).await?
    };
    let via_browser = known_blocked || (recipe.format == Format::Html && refused(status, &text));
    let (status, final_url, text) = match (&fetcher.browser, via_browser) {
        (Some(browser), true) => {
            let (href, html) = browser
                .load_html(address, BROWSER_WAIT)
                .await
                .map_err(|e| FetchError {
                    message: format!("{e:#}"),
                    maybe_empty: false,
                    needs_person: e.downcast_ref::<browser::CheckRemains>().map(|c| c.url.clone()),
                })?;
            fetcher.blocked.lock().unwrap().insert(host);
            let url = reqwest::Url::parse(&href).unwrap_or(final_url);
            (reqwest::StatusCode::OK, url, html)
        }
        _ => (status, final_url, text),
    };
    let how = if via_browser && fetcher.browser.is_some() {
        " (read in Questr's browser: the site refuses plain requests)"
    } else {
        ""
    };
    if !status.is_success() {
        return Err(FetchError {
            message: format!(
                "{address}: HTTP {status}. Start of the answer: {}",
                snippet(&text, 300)
            ),
            maybe_empty: status == reqwest::StatusCode::NOT_FOUND,
            needs_person: None,
        });
    }
    match recipe.format {
        Format::Json => {
            let value: Value = serde_json::from_str(&text).map_err(|e| {
                format!(
                    "{address}: the answer is not JSON ({e}). Start: {}",
                    snippet(&text, 300)
                )
            })?;
            Ok(parse_json(recipe, &value)?)
        }
        Format::Html => parse_html(recipe, &final_url, &text).map_err(|message| FetchError {
            message: format!("{address}{how}: {message}"),
            maybe_empty: true,
            needs_person: None,
        }),
    }
}

/// One GET over plain HTTP, tried again after a server error.
async fn fetch_http(
    client: &reqwest::Client,
    recipe: &Recipe,
    address: &str,
) -> Result<(reqwest::StatusCode, reqwest::Url, String), FetchError> {
    let mut request = client.get(address);
    for (key, value) in &recipe.headers {
        request = request.header(key, value);
    }
    request = request.header(
        "Accept",
        match recipe.format {
            Format::Json => "application/json",
            Format::Html => "text/html,application/xhtml+xml",
        },
    );
    // Job sites fail for a moment now and then (an HTTP 500 from the
    // Bundesagentur, a dropped connection): try again before giving up.
    let mut attempt = 0;
    let (status, final_url, body) = loop {
        let request = request.try_clone().expect("a GET request clones");
        let result = match request.send().await {
            Ok(response) => {
                let status = response.status();
                let final_url = response.url().clone();
                match response.bytes().await {
                    Ok(body) => Ok((status, final_url, body)),
                    Err(e) => Err(format!("{address}: {e}")),
                }
            }
            Err(e) => Err(format!("{address}: {e}")),
        };
        let worth_retrying = match &result {
            Ok((status, _, _)) => {
                status.is_server_error() || *status == reqwest::StatusCode::TOO_MANY_REQUESTS
            }
            Err(_) => true,
        };
        if !worth_retrying || attempt >= RETRY_DELAYS.len() {
            break result?;
        }
        tokio::time::sleep(RETRY_DELAYS[attempt]).await;
        attempt += 1;
    };
    if body.len() > MAX_BYTES {
        return Err(format!("{address}: the answer is larger than 8 MB").into());
    }
    Ok((status, final_url, String::from_utf8_lossy(&body).into_owned()))
}

/// Reads the listings of a JSON answer.
pub fn parse_json(recipe: &Recipe, value: &Value) -> Result<Vec<Listing>, String> {
    let empty = Value::Array(Vec::new());
    let items = match lookup(value, &recipe.items) {
        Some(items) => items,
        // Many APIs leave out the list when nothing matched: the object
        // that would hold it is there, only the last key is missing.
        None if parent_is_object(value, &recipe.items) => &empty,
        None => {
            return Err(format!(
                "items \"{}\" is not in the answer. Top-level keys: {}",
                recipe.items,
                keys_of(value)
            ));
        }
    };
    let Some(items) = items.as_array() else {
        return Err(format!(
            "items \"{}\" is not an array. Its keys: {}",
            recipe.items,
            keys_of(items)
        ));
    };
    let listings = listings_from(&recipe.fields, items, None);
    if listings.is_empty() && !items.is_empty() {
        return Err(format!(
            "The answer has {} items, but none has both a link (fields.url must give an absolute http(s) link) and a title. Keys of the first item: {}",
            items.len(),
            keys_of(&items[0])
        ));
    }
    Ok(listings)
}

/// Builds listings from items with `fields`. `base`: links may be relative
/// to this page (HTML); without it they must be absolute.
fn listings_from(f: &Fields, items: &[Value], base: Option<&reqwest::Url>) -> Vec<Listing> {
    let opt = |template: &Option<String>, item: &Value| {
        template
            .as_deref()
            .map(|t| render(t, item))
            .filter(|v| !v.is_empty())
    };
    let mut listings = Vec::new();
    for item in items {
        let url = render_complete(&f.url, item).unwrap_or_default();
        let url = match base {
            Some(base) if !url.is_empty() => base.join(&url).map(|u| u.to_string()).unwrap_or_default(),
            _ => url,
        };
        // Some APIs give HTML entities in plain fields ("Go &amp; Kubernetes").
        let title = decode_entities(&render(&f.title, item));
        if !url.starts_with("http") || title.trim().is_empty() {
            continue;
        }
        let mut company = opt(&f.company, item).map(|v| clip(&decode_entities(&v), 200));
        // "Backend Developer // Acme GmbH": the company is in the title.
        let title = match (&company, title.rsplit_once(" // ")) {
            (None, Some((t, c))) if !t.trim().is_empty() && !c.trim().is_empty() => {
                company = Some(clip(c, 200));
                t.to_string()
            }
            _ => title,
        };
        listings.push(Listing {
            url,
            title: clip(&title, 300),
            company,
            location: opt(&f.location, item).map(|v| clip(&decode_entities(&v), 200)),
            description: opt(&f.description, item).map(|v| html_text(&v)),
            posted: opt(&f.posted, item).map(|v| clip(&v, 40)),
            external_id: opt(&f.id, item).map(|v| clip(&v, 120)),
            remote: opt(&f.remote, item).and_then(|v| truthy(&v)),
        });
    }
    listings
}

static ANCHOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)<a\s[^>]*?href\s*=\s*["']([^"'#]+)["'][^>]*>(.*?)</a>"#).unwrap());

/// Reads the listings of an HTML page: links that match the pattern, with
/// their text as the title.
pub fn parse_html(recipe: &Recipe, base: &reqwest::Url, html: &str) -> Result<Vec<Listing>, String> {
    if let Some(pattern) = &recipe.item_pattern {
        return parse_html_items(recipe, pattern, base, html);
    }
    let pattern = Regex::new(recipe.link_pattern.as_deref().unwrap_or("")).map_err(|e| e.to_string())?;
    let mut seen = std::collections::HashSet::new();
    let mut listings: Vec<Listing> = Vec::new();
    let mut other = Vec::new();
    for cap in ANCHOR.captures_iter(html) {
        let Ok(url) = base.join(&decode_entities(&cap[1])) else {
            continue;
        };
        let url = url.to_string();
        let title = html_text(&cap[2]);
        if !pattern.is_match(&url) {
            if other.len() < 20 && !other.contains(&url) {
                other.push(url);
            }
            continue;
        }
        if title.is_empty() {
            continue;
        }
        if seen.insert(url.clone()) {
            listings.push(Listing {
                url,
                title: clip(title.lines().next().unwrap_or(&title), 300),
                ..Default::default()
            });
        } else if let Some(l) = listings.iter_mut().find(|l| l.url == url)
            && l.title.len() < 4
        {
            l.title = clip(&title, 300);
        }
    }
    if listings.is_empty() {
        return Err(format!(
            "No link on the page matches linkPattern. If the listings are cards without real links (href=\"#\"), use itemPattern instead; if the page needs JavaScript, look for the API it calls. Some links on the page: {}",
            other.join(" ")
        ));
    }
    Ok(listings)
}

/// Reads the listings of an HTML page with `itemPattern`: each match is one
/// item, its named groups (as plain text) the values for `fields`.
fn parse_html_items(
    recipe: &Recipe,
    pattern: &str,
    base: &reqwest::Url,
    html: &str,
) -> Result<Vec<Listing>, String> {
    let regex = Regex::new(pattern).map_err(|e| e.to_string())?;
    let names: Vec<&str> = regex.capture_names().flatten().collect();
    let items: Vec<Value> = regex
        .captures_iter(html)
        .map(|cap| {
            let item: serde_json::Map<String, Value> = names
                .iter()
                .filter_map(|name| {
                    let text = html_text(cap.name(name)?.as_str());
                    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                    Some((name.to_string(), Value::String(text)))
                })
                .collect();
            Value::Object(item)
        })
        .collect();
    let mut seen = HashSet::new();
    let listings: Vec<Listing> = listings_from(&recipe.fields, &items, Some(base))
        .into_iter()
        .filter(|l| l.url.starts_with("http") && seen.insert(l.url.clone()))
        .collect();
    if items.is_empty() {
        return Err(format!(
            "itemPattern matches nothing on the page ({} KB). The page may need JavaScript; look for the API it calls.",
            html.len() / 1024
        ));
    }
    if listings.is_empty() {
        return Err(format!(
            "itemPattern matches {} times, but no match gives both a link and a title. The first match: {}",
            items.len(),
            items[0]
        ));
    }
    Ok(listings)
}

// ---------------------------------------------------------------- helpers

static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([A-Za-z0-9_.\-]*)\}").unwrap());

/// Fills the search placeholders of an address template.
fn fill(template: &str, search: &Search, page: u32) -> String {
    PLACEHOLDER
        .replace_all(template, |c: &regex::Captures| match &c[1] {
            "query" => encode(&search.query),
            "location" => encode(&search.location),
            "radius" => search.radius_km.to_string(),
            "page" => page.to_string(),
            other => format!("{{{other}}}"),
        })
        .into_owned()
}

/// Drops `name=` query parameters with no value, so an empty location does
/// not become an empty filter.
fn drop_empty_params(address: &str) -> String {
    let Some((base, query)) = address.split_once('?') else {
        return address.to_string();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|p| !p.is_empty() && !p.ends_with('='))
        .collect();
    if kept.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", kept.join("&"))
    }
}

/// Percent-encodes everything but unreserved characters.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.trim().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The value at a dot path; "" is the value itself.
fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = value;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        current = match current {
            Value::Object(map) => map.get(part)?,
            Value::Array(list) => list.get(part.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(current)
}

/// Whether everything but the last part of a dot path leads to an object.
fn parent_is_object(value: &Value, path: &str) -> bool {
    let parts: Vec<&str> = path.split('.').filter(|p| !p.is_empty()).collect();
    let Some((_, parent)) = parts.split_last() else {
        return false;
    };
    lookup(value, &parent.join(".")).is_some_and(Value::is_object)
}

/// Fills `{path}` pieces from one JSON item. A missing value is empty.
fn render(template: &str, item: &Value) -> String {
    let out = PLACEHOLDER.replace_all(template, |c: &regex::Captures| match lookup(item, &c[1]) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    });
    let out = out.trim();
    // A template made only of empty values leaves just separators.
    if out.chars().all(|c| !c.is_alphanumeric()) {
        String::new()
    } else {
        out.trim_matches([',', ' ']).to_string()
    }
}

/// Like [`render`], but nothing when any `{path}` is missing: a link with a
/// missing id would point at the wrong page.
fn render_complete(template: &str, item: &Value) -> Option<String> {
    let complete = PLACEHOLDER
        .captures_iter(template)
        .all(|c| !render(&c[0], item).is_empty());
    complete.then(|| render(template, item))
}

fn truthy(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" | "ja" | "remote" => Some(true),
        "false" | "no" | "0" | "nein" | "on_site" | "onsite" | "on-site" | "office" => Some(false),
        _ => None,
    }
}

fn keys_of(value: &Value) -> String {
    match value {
        Value::Object(map) => map.keys().take(40).cloned().collect::<Vec<_>>().join(", "),
        Value::Array(list) => format!("(an array of {})", list.len()),
        other => format!("(a {})", type_name(other)),
    }
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").unwrap());
static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t\u{a0}]+").unwrap());
static BLANK_LINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n\s*(\n\s*)+").unwrap());
static STYLE_OR_SCRIPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<style\b.*?</style\s*>|<script\b.*?</script\s*>").unwrap());
static BLOCK_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<(br|/p|/div|/li|/h[1-6]|/tr)\b[^>]*>").unwrap());

/// Plain text from a bit of HTML (or plain text, which stays as it is).
pub fn html_text(html: &str) -> String {
    let html = STYLE_OR_SCRIPT.replace_all(html, " ");
    let text = BLOCK_END.replace_all(&html, "$0\n");
    let text = TAG.replace_all(&text, " ");
    let text = decode_entities(&text);
    let text = SPACE.replace_all(&text, " ");
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    BLANK_LINES
        .replace_all(lines.join("\n").trim(), "\n\n")
        .into_owned()
}

static NUMERIC_ENTITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&#(x[0-9a-fA-F]{1,6}|[0-9]{1,7});").unwrap());

fn decode_entities(text: &str) -> String {
    // "&#8217;" and "&#x2019;" first; "&amp;" stays last below.
    let text = NUMERIC_ENTITY.replace_all(text, |c: &regex::Captures| {
        let n = &c[1];
        let code = match n.strip_prefix('x') {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => n.parse().ok(),
        };
        code.and_then(char::from_u32)
            .map_or_else(|| c[0].to_string(), |ch| ch.to_string())
    });
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(max).collect::<String>())
    }
}

pub fn snippet(text: &str, max: usize) -> String {
    clip(&text.split_whitespace().collect::<Vec<_>>().join(" "), max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ba() -> Recipe {
        super::super::presets::bundesagentur().recipe.unwrap()
    }

    #[test]
    fn presets_are_valid() {
        for preset in super::super::presets::all() {
            if let Some(recipe) = preset.recipe {
                recipe.validate().unwrap();
            }
        }
    }

    #[test]
    fn addresses_are_filled() {
        let r = ba();
        let search = Search {
            query: "Rust Entwickler".into(),
            location: "Dresden".into(),
            radius_km: 30,
            remote: false,
        };
        let a = r.address(&search, 0);
        assert!(a.contains("was=Rust%20Entwickler"), "{a}");
        assert!(a.contains("wo=Dresden"), "{a}");
        assert!(a.contains("umkreis=30"), "{a}");
        assert!(a.contains("page=1"), "{a}");
        // A remote search without a remote address drops the location.
        let remote = Search {
            remote: true,
            ..search
        };
        let a = r.address(&remote, 1);
        assert!(!a.contains("wo="), "{a}");
        assert!(a.contains("page=2"), "{a}");
    }

    #[test]
    fn json_listings_are_read() {
        let answer = json!({
            "ergebnisliste": [
                { "stellenangebotsTitel": "Rust Developer (m/w/d)", "firma": "Acme GmbH",
                  "referenznummer": "123-ABC-S", "homeofficemoeglich": true,
                  "stellenlokationen": [{ "adresse": { "ort": "Dresden", "region": "SACHSEN" } }],
                  "datumErsteVeroeffentlichung": "2026-12-01" },
                { "stellenangebotsTitel": "No id" }
            ]
        });
        let listings = parse_json(&ba(), &answer).unwrap();
        assert_eq!(listings.len(), 1);
        let l = &listings[0];
        assert_eq!(
            l.url,
            "https://www.arbeitsagentur.de/jobsuche/jobdetail/123-ABC-S"
        );
        assert_eq!(l.company.as_deref(), Some("Acme GmbH"));
        assert_eq!(l.location.as_deref(), Some("Dresden"));
        assert_eq!(l.remote, Some(true));
        assert_eq!(l.external_id.as_deref(), Some("123-ABC-S"));
    }

    #[test]
    fn json_errors_explain_the_answer() {
        // No list at all: the answer has the object, only the list is left out.
        assert_eq!(parse_json(&ba(), &json!({ "maxErgebnisse": 0 })).unwrap(), vec![]);
        let mut nested = ba();
        nested.items = "data.jobs".into();
        let err = parse_json(&nested, &json!({ "results": [] })).unwrap_err();
        assert!(err.contains("results"), "{err}");
    }

    #[test]
    fn html_links_are_read() {
        let recipe = Recipe {
            url: "https://jobs.example.com/search?q={query}".into(),
            format: Format::Html,
            link_pattern: Some(r"/job/\d+".into()),
            ..Default::default()
        };
        let base = reqwest::Url::parse("https://jobs.example.com/search?q=x").unwrap();
        let html = r#"<a href="/about">About</a>
            <a class="x" href="/job/17?ref=list"><span>Rust &amp; Go Engineer</span></a>
            <a href="https://jobs.example.com/job/17?ref=list">Rust &amp; Go Engineer</a>"#;
        let listings = parse_html(&recipe, &base, html).unwrap();
        assert_eq!(listings.len(), 1);
        assert_eq!(listings[0].title, "Rust & Go Engineer");
        assert_eq!(listings[0].url, "https://jobs.example.com/job/17?ref=list");
        let err = parse_html(&recipe, &base, r#"<a href="/x">X</a>"#).unwrap_err();
        assert!(err.contains("https://jobs.example.com/x"), "{err}");
    }

    #[test]
    fn html_items_are_read() {
        let recipe = Recipe {
            url: "https://jobs.example.com/it/jobs/{query}".into(),
            format: Format::Html,
            item_pattern: Some(
                r#"(?s)<li data-id="(?P<id>\d+)".*?<h2[^>]*>(?:<span[^>]*>[^<]*</span>)?(?P<title>[^<]+)</h2>\s*<span[^>]*>(?P<company>[^<]*)</span>"#
                    .into(),
            ),
            fields: Fields {
                url: "/job?id={id}".into(),
                title: "{title}".into(),
                company: Some("{company}".into()),
                id: Some("{id}".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        recipe.validate().unwrap();
        let base = reqwest::Url::parse("https://jobs.example.com/it/jobs/rust").unwrap();
        let html = r##"<ul><li data-id="996837415" class="x"><img alt="Logo"/>
            <h2 class="t"><span class="badge">TOP</span>Senior Rust &amp; Go Engineer (m/w/d)</h2>
            <span class="c">ACME GmbH</span><a href="#"></a></li>
            <li data-id="17"><h2>Data Engineer</h2><span>Beta AG</span></li></ul>"##;
        let listings = parse_html(&recipe, &base, html).unwrap();
        assert_eq!(listings.len(), 2);
        assert_eq!(listings[0].url, "https://jobs.example.com/job?id=996837415");
        assert_eq!(listings[0].title, "Senior Rust & Go Engineer (m/w/d)");
        assert_eq!(listings[0].company.as_deref(), Some("ACME GmbH"));
        assert_eq!(listings[0].external_id.as_deref(), Some("996837415"));
        assert!(
            parse_html(&recipe, &base, "<p>nothing</p>")
                .unwrap_err()
                .contains("matches nothing")
        );

        let mut wrong = recipe.clone();
        wrong.fields.url = "/job?id={jobId}".into();
        assert!(wrong.validate().unwrap_err().contains("jobId"));
        let mut both = recipe.clone();
        both.link_pattern = Some("/job".into());
        assert!(both.validate().is_err());
    }

    #[test]
    fn logins_are_refused() {
        let mut r = ba();
        r.headers.insert("Cookie".into(), "a=b".into());
        assert!(r.validate().is_err());
    }

    #[test]
    fn html_becomes_text() {
        assert_eq!(html_text("<p>One &amp; two</p><p>Three</p>"), "One & two\nThree");
    }
}

/// Live checks against the real sites: `cargo test live_ -- --ignored`.
#[cfg(test)]
mod live {
    use super::*;

    /// The first page for the search, or, when it is empty, for the same
    /// search in English (some sites have few German postings).
    async fn first_page(recipe: &Recipe, search: Search) -> Vec<Listing> {
        let mut listings = Vec::new();
        for query in [search.query.as_str(), "Software Engineer"] {
            let address = recipe.address(
                &Search {
                    query: query.into(),
                    ..search.clone()
                },
                0,
            );
            listings = fetch_page(&Fetcher::new(None), recipe, &address).await.unwrap();
            println!("{address}: {} listings", listings.len());
            for l in listings.iter().take(3) {
                println!("  {l:?}");
            }
            if !listings.is_empty() {
                break;
            }
        }
        listings
    }

    #[tokio::test]
    #[ignore]
    async fn live_presets_find_listings() {
        for preset in super::super::presets::all() {
            let Some(recipe) = preset.recipe else { continue };
            let city = Search {
                query: "Softwareentwickler".into(),
                location: "Dresden".into(),
                radius_km: 30,
                remote: false,
            };
            assert!(
                !first_page(&recipe, city.clone()).await.is_empty(),
                "{}",
                preset.name
            );
            if !recipe.is_feed() {
                let remote = Search {
                    remote: true,
                    location: String::new(),
                    ..city
                };
                let listings = first_page(&recipe, remote).await;
                assert!(!listings.is_empty(), "{} (remote)", preset.name);
                // A site with its own remote filter may not say so per
                // listing; otherwise the listings must.
                if recipe.fields.remote.is_some() {
                    assert!(listings.iter().any(|l| l.remote == Some(true)), "{}", preset.name);
                }
            }
        }
    }
}

#[cfg(test)]
mod browser_live {
    use super::*;

    /// Sites that refuse plain requests, read through Chrome.
    /// `CHROME_BIN=chromium QUESTR_DATA_DIR=/tmp/x cargo test -- --ignored refusing_sites --nocapture`
    #[tokio::test]
    #[ignore = "needs Chrome and the network"]
    async fn refusing_sites_are_read_in_the_browser() {
        let config = crate::config::Config::from_env().unwrap();
        let fetcher = Fetcher::new(Some(Browser::new(&config)));
        let stepstone: Recipe = serde_json::from_str(
            r#"{"url":"https://www.stepstone.de/jobs/{query}/in-{location}?radius={radius}&sort=2&action=sort_publish&page={page}","format":"html","linkPattern":"^https://www\\.stepstone\\.de/stellenangebote--.+--\\d+-inline\\.html","firstPage":1}"#,
        )
        .unwrap();
        let heise: Recipe = serde_json::from_str(
            r#"{"url":"https://jobs.heise.de/search?q={query}&loc={location}&r={radius}","format":"html","linkPattern":"^https://jobs\\.heise\\.de/.+"}"#,
        )
        .unwrap();
        let search = Search {
            query: "Softwareentwickler".into(),
            location: "Regensburg".into(),
            radius_km: 50,
            remote: false,
        };
        for recipe in [&stepstone, &heise] {
            let address = recipe.address(&search, 0);
            match fetch_page(&fetcher, recipe, &address).await {
                Ok(l) => {
                    println!(
                        "{address}: {} listings, browser: {}",
                        l.len(),
                        fetcher.used_browser()
                    );
                    for x in l.iter().take(5) {
                        println!("  {} {}", x.title, x.url);
                    }
                }
                Err(e) => println!("{address}: ERROR {e}"),
            }
        }
    }
}
