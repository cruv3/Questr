//! Finds the IMAP and SMTP servers of an email address, as mail programs do:
//! Thunderbird's provider list (ISPDB), the domain's own autoconfig file,
//! the provider behind the domain's MX records, and at last the usual host
//! names.

use std::time::Duration;

use regex::Regex;
use serde::Serialize;
use ts_rs::TS;

use super::account::{Security, Server};

const ISPDB: &str = "https://autoconfig.thunderbird.net/v1.1/";

#[derive(Serialize, TS, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Discovery {
    pub imap: Option<Server>,
    pub smtp: Option<Server>,
    /// The login name, usually the address.
    pub username: String,
    /// The provider's name, when known.
    pub provider: Option<String>,
    /// Something the user must do first or know, for example "use an app
    /// password".
    pub hint: Option<String>,
    /// A page that explains the hint.
    pub hint_url: Option<String>,
    /// Questr cannot connect this address (it says why).
    pub unsupported: Option<String>,
}

/// What the domain part of an address tells before any lookup.
struct Known {
    hint: &'static str,
    url: Option<&'static str>,
    unsupported: bool,
}

fn known(domain: &str, mx: &[String]) -> Option<Known> {
    let d = domain.to_ascii_lowercase();
    let mx_has = |suffix: &str| mx.iter().any(|m| m.ends_with(suffix));
    let microsoft = ["outlook.", "hotmail.", "live.", "msn.com", "passport.com"]
        .iter()
        .any(|p| d.starts_with(p) || d == *p)
        || mx_has(".mail.protection.outlook.com")
        || mx_has(".olc.protection.outlook.com");
    if microsoft {
        return Some(Known {
            hint: "Microsoft (Outlook.com, Hotmail, Microsoft 365) allows no app passwords for mail programs any more. Questr cannot connect it yet.",
            url: None,
            unsupported: true,
        });
    }
    if mx_has(".mx.cloudflare.net") {
        return Some(Known {
            hint: "Mail to this domain is forwarded by Cloudflare Email Routing: there is no mailbox to connect. Connect a real mailbox for this address (at a mail provider), or connect the mailbox the mail is forwarded to.",
            url: None,
            unsupported: true,
        });
    }
    if d == "gmail.com" || d == "googlemail.com" || mx_has("google.com") || mx_has("googlemail.com") {
        return Some(Known {
            hint: "Google needs an app password: turn on 2-Step Verification in your Google account, then create an app password and enter it here (not your normal password).",
            url: Some("https://myaccount.google.com/apppasswords"),
            unsupported: false,
        });
    }
    if ["icloud.com", "me.com", "mac.com"].contains(&d.as_str()) {
        return Some(Known {
            hint: "Apple needs an app-specific password: create one at account.apple.com (Sign-In and Security, App-Specific Passwords).",
            url: Some("https://account.apple.com"),
            unsupported: false,
        });
    }
    if d.starts_with("yahoo.") || d == "ymail.com" || d == "aol.com" {
        return Some(Known {
            hint: "Yahoo and AOL need an app password: create one in the account security settings.",
            url: Some("https://login.yahoo.com/account/security"),
            unsupported: false,
        });
    }
    if ["gmx.de", "gmx.net", "gmx.at", "gmx.ch", "web.de"].contains(&d.as_str()) {
        return Some(Known {
            hint: "Turn on IMAP first: in the web mail, Settings, POP3/IMAP, allow access by mail programs.",
            url: None,
            unsupported: false,
        });
    }
    None
}

pub async fn discover(address: &str) -> anyhow::Result<Discovery> {
    let address = address.trim();
    let Some((local, domain)) = address.rsplit_once('@') else {
        anyhow::bail!("That is not an email address.");
    };
    if local.is_empty() || !domain.contains('.') {
        anyhow::bail!("That is not an email address.");
    }
    let domain = domain.to_ascii_lowercase();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()?;
    let mx = mx_hosts(&domain).await;

    let mut found = None;
    let mut urls = vec![
        format!("{ISPDB}{domain}"),
        format!("https://autoconfig.{domain}/mail/config-v1.1.xml?emailaddress={address}"),
        format!("https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml"),
    ];
    // The provider behind the MX records, for example "your-server.de" for
    // a domain whose mail Hetzner hosts.
    for host in &mx {
        for base in base_domains(host) {
            let url = format!("{ISPDB}{base}");
            if !urls.contains(&url) {
                urls.push(url);
            }
        }
    }
    for url in &urls {
        if let Some(c) = fetch_config(&http, url).await {
            found = Some(c);
            break;
        }
    }
    let mut d = match found {
        Some(c) => c,
        None => guess(&domain).await,
    };
    d.username = d
        .username
        .replace("%EMAILADDRESS%", address)
        .replace("%EMAILLOCALPART%", local)
        .replace("%EMAILDOMAIN%", &domain);
    if d.username.is_empty() {
        d.username = address.to_string();
    }
    if let Some(k) = known(&domain, &mx) {
        d.hint = Some(k.hint.to_string());
        d.hint_url = k.url.map(str::to_string);
        if k.unsupported {
            d.unsupported = d.hint.take();
        }
    }
    Ok(d)
}

/// The MX host names of a domain, lowercase without the final dot.
async fn mx_hosts(domain: &str) -> Vec<String> {
    let Ok(builder) = hickory_resolver::TokioResolver::builder_tokio() else {
        return Vec::new();
    };
    let Ok(resolver) = builder.build() else {
        return Vec::new();
    };
    let Ok(Ok(lookup)) = tokio::time::timeout(Duration::from_secs(5), resolver.mx_lookup(domain)).await
    else {
        return Vec::new();
    };
    let mut hosts: Vec<(u16, String)> = lookup
        .answers()
        .iter()
        .filter_map(|r| match &r.data {
            hickory_resolver::proto::rr::RData::MX(mx) => Some((
                mx.preference,
                mx.exchange.to_ascii().trim_end_matches('.').to_ascii_lowercase(),
            )),
            _ => None,
        })
        .collect();
    hosts.sort();
    hosts.into_iter().map(|(_, h)| h).collect()
}

/// "mx00.ionos.de" → ["ionos.de"], "a.b.co.uk" → ["co.uk", "b.co.uk"]: the
/// last two and three labels.
fn base_domains(host: &str) -> Vec<String> {
    let labels: Vec<&str> = host.split('.').filter(|l| !l.is_empty()).collect();
    let mut out = Vec::new();
    for n in [2, 3] {
        if labels.len() >= n {
            out.push(labels[labels.len() - n..].join("."));
        }
    }
    out
}

async fn fetch_config(http: &reqwest::Client, url: &str) -> Option<Discovery> {
    let res = http.get(url).send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    let xml = res.text().await.ok()?;
    parse_config(&xml)
}

/// Reads a Thunderbird autoconfig file.
fn parse_config(xml: &str) -> Option<Discovery> {
    let imap = servers(xml, "incomingServer", "imap");
    let smtp = servers(xml, "outgoingServer", "smtp");
    let pick = |list: &[(Server, String)]| {
        list.iter()
            .find(|(s, _)| s.security == Security::Tls)
            .or_else(|| list.first())
            .cloned()
    };
    let (imap, username) = pick(&imap)?;
    let (smtp, _) = pick(&smtp)?;
    let provider = tag(xml, "displayName");
    Some(Discovery {
        imap: Some(imap),
        smtp: Some(smtp),
        username,
        provider,
        ..Default::default()
    })
}

fn tag(xml: &str, name: &str) -> Option<String> {
    let re = Regex::new(&format!(r"(?s)<{name}(?:\s[^>]*)?>(.*?)</{name}>")).ok()?;
    re.captures(xml)
        .map(|c| c[1].trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The servers of one kind, with their user name, that Questr can use
/// (SSL or STARTTLS, not plain).
fn servers(xml: &str, element: &str, kind: &str) -> Vec<(Server, String)> {
    let Ok(re) = Regex::new(&format!(r#"(?s)<{element}\s+type="{kind}"\s*>(.*?)</{element}>"#)) else {
        return Vec::new();
    };
    re.captures_iter(xml)
        .filter_map(|c| {
            let block = &c[1];
            let host = tag(block, "hostname")?;
            let port: u16 = tag(block, "port")?.parse().ok()?;
            let security = match tag(block, "socketType")?.to_ascii_uppercase().as_str() {
                "SSL" | "TLS" => Security::Tls,
                "STARTTLS" => Security::Starttls,
                _ => return None,
            };
            let username = tag(block, "username").unwrap_or_default();
            Some((Server { host, port, security }, username))
        })
        .collect()
}

/// The usual host names, when no list knows the domain: the first that
/// answers on its port.
async fn guess(domain: &str) -> Discovery {
    let imap = first_open(&[
        (format!("imap.{domain}"), 993, Security::Tls),
        (format!("mail.{domain}"), 993, Security::Tls),
    ])
    .await;
    let smtp = first_open(&[
        (format!("smtp.{domain}"), 465, Security::Tls),
        (format!("smtp.{domain}"), 587, Security::Starttls),
        (format!("mail.{domain}"), 465, Security::Tls),
        (format!("mail.{domain}"), 587, Security::Starttls),
    ])
    .await;
    Discovery {
        imap,
        smtp,
        ..Default::default()
    }
}

async fn first_open(candidates: &[(String, u16, Security)]) -> Option<Server> {
    for (host, port, security) in candidates {
        let connect = tokio::net::TcpStream::connect((host.as_str(), *port));
        if let Ok(Ok(_)) = tokio::time::timeout(Duration::from_secs(3), connect).await {
            return Some(Server {
                host: host.clone(),
                port: *port,
                security: *security,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const GMAIL: &str = r#"<?xml version="1.0"?>
<clientConfig version="1.1">
  <emailProvider id="googlemail.com">
    <domain>gmail.com</domain>
    <displayName>Google Mail</displayName>
    <incomingServer type="imap">
      <hostname>imap.gmail.com</hostname>
      <port>993</port>
      <socketType>SSL</socketType>
      <username>%EMAILADDRESS%</username>
      <authentication>OAuth2</authentication>
      <authentication>password-cleartext</authentication>
    </incomingServer>
    <incomingServer type="pop3">
      <hostname>pop.gmail.com</hostname>
      <port>995</port>
      <socketType>SSL</socketType>
    </incomingServer>
    <outgoingServer type="smtp">
      <hostname>smtp.gmail.com</hostname>
      <port>587</port>
      <socketType>STARTTLS</socketType>
    </outgoingServer>
    <outgoingServer type="smtp">
      <hostname>smtp.gmail.com</hostname>
      <port>465</port>
      <socketType>SSL</socketType>
    </outgoingServer>
  </emailProvider>
</clientConfig>"#;

    #[test]
    fn reads_autoconfig_and_prefers_tls() {
        let d = parse_config(GMAIL).unwrap();
        assert_eq!(d.provider.as_deref(), Some("Google Mail"));
        assert_eq!(d.username, "%EMAILADDRESS%");
        assert_eq!(
            d.imap.unwrap(),
            Server {
                host: "imap.gmail.com".into(),
                port: 993,
                security: Security::Tls
            }
        );
        assert_eq!(
            d.smtp.unwrap(),
            Server {
                host: "smtp.gmail.com".into(),
                port: 465,
                security: Security::Tls
            }
        );
        assert!(parse_config("<html>not found</html>").is_none());
    }

    #[test]
    fn base_domains_of_mx_hosts() {
        assert_eq!(
            base_domains("www763.your-server.de"),
            vec!["your-server.de", "www763.your-server.de"]
        );
        assert_eq!(base_domains("mx.example"), vec!["mx.example"]);
    }

    #[test]
    fn knows_the_hard_cases() {
        assert!(known("outlook.com", &[]).unwrap().unsupported);
        assert!(
            known("firma.de", &["firma-de.mail.protection.outlook.com".into()])
                .unwrap()
                .unsupported
        );
        assert!(
            known("example.org", &["route1.mx.cloudflare.net".into()])
                .unwrap()
                .unsupported
        );
        let g = known("gmail.com", &[]).unwrap();
        assert!(!g.unsupported && g.url.is_some());
        assert!(known("example.org", &["mx.example.org".into()]).is_none());
    }
}

#[cfg(test)]
mod live {
    /// `cargo test -- --ignored discover_live --nocapture`
    #[tokio::test]
    #[ignore = "needs the network"]
    async fn discover_live() {
        for a in [
            "someone@gmail.com",
            "someone@web.de",
            "someone@posteo.de",
            "someone@example.net",
            "job@example.org",
            "x@outlook.com",
        ] {
            println!("{a}: {:?}", super::discover(a).await);
        }
    }
}
