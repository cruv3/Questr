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
    vec![bundesagentur(), arbeitnow(), web_search(), linkedin(), xing(), email_alerts()]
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
