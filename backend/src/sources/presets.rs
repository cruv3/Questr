//! Sources Questr knows already, so they need no learning. Any other site is
//! learned by an agent when the user adds it.

use std::collections::BTreeMap;

use serde::Serialize;
use ts_rs::TS;

use super::recipe::{Fields, Format, Recipe};

pub struct Preset {
    pub key: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    /// Hosts that mean this preset when the user adds an address.
    pub hosts: &'static [&'static str],
    pub description: &'static str,
    /// `None`: an agent searches on every scan (the web, or the site in
    /// the browser when `browser` is set).
    pub recipe: Option<Recipe>,
    pub browser: bool,
    pub interval_hours: Option<i64>,
}

/// What the Sources page offers to add with one click.
#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PresetView {
    pub key: String,
    pub name: String,
    pub url: String,
    pub description: String,
}

pub const WEB_SEARCH_URL: &str = "questr:web-search";
pub const EMAIL_ALERTS_URL: &str = "questr:email-alerts";

pub fn all() -> Vec<Preset> {
    vec![
        bundesagentur(),
        stepstone(),
        arbeitnow(),
        workable(),
        freehire(),
        berlin_startup_jobs(),
        himalayas(),
        web_search(),
        linkedin(),
        xing(),
        indeed(),
        email_alerts(),
    ]
}

pub fn find(key: &str) -> Option<Preset> {
    all().into_iter().find(|p| p.key == key)
}

/// The preset for an address the user gives, if Questr knows the site.
pub fn for_address(address: &str) -> Option<Preset> {
    let host = reqwest::Url::parse(address)
        .ok()?
        .host_str()?
        .to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    all().into_iter().find(|p| p.hosts.contains(&host.as_str()))
}

impl Preset {
    pub fn view(&self) -> PresetView {
        PresetView {
            key: self.key.into(),
            name: self.name.into(),
            url: self.url.into(),
            description: self.description.into(),
        }
    }
}

/// The Bundesagentur für Arbeit's job board, through the public API its own
/// web app uses (`rest.arbeitsagentur.de`, key `jobboerse-jobsuche`).
/// `pav=false` leaves out private recruitment agencies; postings of the last
/// 14 days, 50 per page.
pub fn bundesagentur() -> Preset {
    Preset {
        key: "bundesagentur",
        name: "Bundesagentur für Arbeit",
        url: "https://www.arbeitsagentur.de/jobsuche/",
        hosts: &["arbeitsagentur.de", "rest.arbeitsagentur.de"],
        description: "Germany's largest job board, run by the federal employment agency. Read through its public API.",
        browser: false,
        recipe: Some(Recipe {
            url: "https://rest.arbeitsagentur.de/jobboerse/jobsuche-service/pc/v6/jobs?was={query}&wo={location}&umkreis={radius}&angebotsart=1&veroeffentlichtseit=14&pav=false&size=50&page={page}".into(),
            remote_url: None,
            headers: BTreeMap::from([("X-API-Key".to_string(), "jobboerse-jobsuche".to_string())]),
            format: Format::Json,
            items: "ergebnisliste".into(),
            fields: Fields {
                url: "https://www.arbeitsagentur.de/jobsuche/jobdetail/{referenznummer}".into(),
                title: "{stellenangebotsTitel}".into(),
                company: Some("{firma}".into()),
                location: Some("{stellenlokationen.0.adresse.ort}".into()),
                description: None,
                posted: Some("{datumErsteVeroeffentlichung}".into()),
                id: Some("{referenznummer}".into()),
                remote: Some("{homeofficemoeglich}".into()),
            },
            link_pattern: None,
            item_pattern: None,
            first_page: 1,
            max_pages: Some(2),
            notes: "Public API of the job board (v6). The posting page carries the full text. Remote searches cover all of Germany and keep postings with home office.".into(),
        }),
        interval_hours: None,
    }
}

/// Arbeitnow's public job board API. It has no search, only a feed of new
/// postings (mostly Germany, many in English); Questr keeps those whose
/// title matches a search term.
pub fn arbeitnow() -> Preset {
    Preset {
        key: "arbeitnow",
        name: "Arbeitnow",
        url: "https://www.arbeitnow.com/",
        hosts: &["arbeitnow.com"],
        description: "Jobs in Germany and Europe, many in English, often with visa sponsorship. A feed of new postings.",
        browser: false,
        recipe: Some(Recipe {
            url: "https://www.arbeitnow.com/api/job-board-api?page={page}".into(),
            remote_url: None,
            headers: BTreeMap::new(),
            format: Format::Json,
            items: "data".into(),
            fields: Fields {
                url: "{url}".into(),
                title: "{title}".into(),
                company: Some("{company_name}".into()),
                location: Some("{location}".into()),
                description: Some("{description}".into()),
                posted: Some("{created_at}".into()),
                id: Some("{slug}".into()),
                remote: Some("{remote}".into()),
            },
            link_pattern: None,
            item_pattern: None,
            first_page: 1,
            max_pages: Some(3),
            notes: "No search: a feed of new postings, 100 per page, newest first. Questr keeps postings whose title matches a search term.".into(),
        }),
        interval_hours: None,
    }
}

/// An agent searches the web for postings, mostly on companies' own career
/// pages, which job boards often miss. Costs tokens, so it runs once a day.
pub fn web_search() -> Preset {
    Preset {
        key: "web_search",
        name: "Web search (career pages)",
        url: WEB_SEARCH_URL,
        hosts: &[],
        description: "An agent searches the web for postings on companies' own career pages. Uses tokens, so it runs once a day.",
        browser: false,
        recipe: None,
        interval_hours: Some(24),
    }
}

/// LinkedIn's job search, in Questr's Chrome with the user's login.
pub fn linkedin() -> Preset {
    Preset {
        key: "linkedin",
        name: "LinkedIn",
        url: "https://www.linkedin.com/jobs/",
        hosts: &["linkedin.com", "de.linkedin.com"],
        description: "Searched by an agent in Questr's browser with your login. Log in once on the Browser page. Uses tokens, so it runs once a day.",
        browser: true,
        recipe: None,
        interval_hours: Some(24),
    }
}

/// XING's job search, in Questr's Chrome with the user's login.
pub fn xing() -> Preset {
    Preset {
        key: "xing",
        name: "XING",
        url: "https://www.xing.com/jobs/",
        hosts: &["xing.com"],
        description: "Searched by an agent in Questr's browser with your login. Log in once on the Browser page. Uses tokens, so it runs once a day.",
        browser: true,
        recipe: None,
        interval_hours: Some(24),
    }
}

/// The jobs in the job alert mails LinkedIn, Indeed, StepStone, XING and
/// others send, read during each inbox check (see `super::alerts`).
pub fn email_alerts() -> Preset {
    Preset {
        key: "email_alerts",
        name: "Job alerts by email",
        url: EMAIL_ALERTS_URL,
        hosts: &[],
        description: "Reads the job alerts that LinkedIn, Indeed, StepStone, XING and others send to your mailbox, during the inbox check. Set up the alerts on those sites first, to an address that reaches your connected mailbox.",
        browser: false,
        recipe: None,
        interval_hours: None,
    }
}

/// A JSON recipe with the usual defaults.
fn json_recipe(
    url: &str,
    remote_url: Option<&str>,
    items: &str,
    fields: Fields,
    max_pages: u32,
    notes: &str,
) -> Recipe {
    Recipe {
        url: url.into(),
        remote_url: remote_url.map(Into::into),
        headers: BTreeMap::new(),
        format: Format::Json,
        items: items.into(),
        fields,
        link_pattern: None,
        item_pattern: None,
        first_page: 1,
        max_pages: Some(max_pages),
        notes: notes.into(),
    }
}

/// An HTML recipe: the links that match `pattern` are the listings.
fn html_recipe(url: &str, remote_url: Option<&str>, pattern: &str, max_pages: u32, notes: &str) -> Recipe {
    Recipe {
        url: url.into(),
        remote_url: remote_url.map(Into::into),
        headers: BTreeMap::new(),
        format: Format::Html,
        items: String::new(),
        fields: Fields::default(),
        link_pattern: Some(pattern.into()),
        item_pattern: None,
        first_page: 1,
        max_pages: Some(max_pages),
        notes: notes.into(),
    }
}

/// StepStone's search pages are served as HTML: the search term and the
/// city are in the path, the radius and home office are parameters.
pub fn stepstone() -> Preset {
    Preset {
        key: "stepstone",
        name: "StepStone",
        url: "https://www.stepstone.de/",
        hosts: &["stepstone.de"],
        description: "One of Germany's largest job boards. Read from its search pages, newest first.",
        browser: false,
        recipe: Some(html_recipe(
            "https://www.stepstone.de/jobs/{query}/in-{location}?radius={radius}&sort=2&action=sort_publish&page={page}",
            Some("https://www.stepstone.de/jobs/{query}?wfh=1&sort=2&action=sort_publish&page={page}"),
            r"^https://www\.stepstone\.de/stellenangebote--.+--\d+-inline\.html",
            2,
            "HTML search pages, 25 postings each, newest first. Remote searches use the home office filter. Titles only; the posting page has the full text.",
        )),
        interval_hours: None,
    }
}

/// Workable's job search across the companies that hire with Workable. It
/// matches a city only exactly (no radius), so Questr searches all of
/// Germany and triage looks at the place.
pub fn workable() -> Preset {
    Preset {
        key: "workable",
        name: "Workable",
        url: "https://jobs.workable.com/",
        hosts: &["jobs.workable.com"],
        description: "Jobs from the thousands of companies that hire with Workable, many in tech. Read through its public API.",
        browser: false,
        recipe: Some(json_recipe(
            "https://jobs.workable.com/api/v1/jobs?query={query}&location=Germany",
            Some("https://jobs.workable.com/api/v1/jobs?query={query}&location=Germany&workplace=remote"),
            "jobs",
            Fields {
                url: "{url}".into(),
                title: "{title}".into(),
                company: Some("{company.title}".into()),
                location: Some("{location.city}".into()),
                description: Some("{description}".into()),
                posted: Some("{created}".into()),
                id: Some("{id}".into()),
                remote: Some("{workplace}".into()),
            },
            1,
            "Public API, all of Germany (it matches cities only exactly); the newest page per search.",
        )),
        interval_hours: None,
    }
}

/// FreeHire collects postings from companies' own applicant tracking
/// systems; its API searches titles by country.
pub fn freehire() -> Preset {
    Preset {
        key: "freehire",
        name: "FreeHire",
        url: "https://freehire.me/",
        hosts: &["freehire.me"],
        description: "Postings straight from companies' own career systems, searched across Germany. Read through its public API.",
        browser: false,
        recipe: Some(json_recipe(
            "https://freehire.me/api/v1/agent/jobs/search?q=%22{query}%22&q_fields=title&countries=DE&sort=created_at",
            Some(
                "https://freehire.me/api/v1/agent/jobs/search?q=%22{query}%22&q_fields=title&countries=DE&work_mode=remote&sort=created_at",
            ),
            "data",
            Fields {
                url: "https://freehire.me/jobs/{public_slug}".into(),
                title: "{title}".into(),
                company: Some("{company}".into()),
                location: Some("{location}".into()),
                description: Some("{description}".into()),
                posted: Some("{posted_at}".into()),
                id: Some("{public_slug}".into()),
                remote: Some("{remote}".into()),
            },
            1,
            "Public API, all of Germany, titles only, newest first; 20 per search.",
        )),
        interval_hours: None,
    }
}

/// Berlin Startup Jobs runs on WordPress; its REST API searches the posts.
pub fn berlin_startup_jobs() -> Preset {
    Preset {
        key: "berlin_startup_jobs",
        name: "Berlin Startup Jobs",
        url: "https://berlinstartupjobs.com/",
        hosts: &["berlinstartupjobs.com"],
        description: "Jobs at Berlin startups, some remote. Read through the site's own API.",
        browser: false,
        recipe: Some(json_recipe(
            "https://berlinstartupjobs.com/wp-json/wp/v2/posts?search={query}&per_page=30&page={page}",
            None,
            "",
            Fields {
                url: "{link}".into(),
                title: "{title.rendered}".into(),
                company: None,
                location: Some("Berlin".into()),
                description: Some("{content.rendered}".into()),
                posted: Some("{date}".into()),
                id: Some("{id}".into()),
                remote: None,
            },
            1,
            "WordPress API of the site, newest first. The company is in the title (\"Title // Company\").",
        )),
        interval_hours: None,
    }
}

/// Himalayas lists remote jobs; its search filters by the country one may
/// work from.
pub fn himalayas() -> Preset {
    let url = "https://himalayas.app/jobs/api/search?q={query}&country=Germany&sort=recent&page={page}";
    Preset {
        key: "himalayas",
        name: "Himalayas",
        url: "https://himalayas.app/",
        hosts: &["himalayas.app"],
        description: "Remote jobs open to people in Germany. Read through its public API.",
        browser: false,
        recipe: Some(json_recipe(
            url,
            Some(url),
            "jobs",
            Fields {
                url: "{guid}".into(),
                title: "{title}".into(),
                company: Some("{companyName}".into()),
                location: Some("Remote".into()),
                description: Some("{description}".into()),
                posted: Some("{pubDate}".into()),
                id: Some("{guid}".into()),
                remote: Some("true".into()),
            },
            1,
            "Public API, remote jobs only, open to people in Germany; 20 per search, newest first.",
        )),
        interval_hours: None,
    }
}

/// Indeed answers requests without a browser with 403, so an agent
/// searches it in Questr's Chrome.
pub fn indeed() -> Preset {
    Preset {
        key: "indeed",
        name: "Indeed",
        url: "https://de.indeed.com/",
        hosts: &["de.indeed.com", "indeed.com", "indeed.de"],
        description: "Searched by an agent in Questr's browser (Indeed blocks other requests). A login is not needed, but Indeed may ask for a check now and then. Uses tokens, so it runs once a day.",
        browser: true,
        recipe: None,
        interval_hours: Some(24),
    }
}
