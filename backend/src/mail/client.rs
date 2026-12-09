//! Talking to the mail server: IMAP for reading and drafts, SMTP for
//! sending. Every use opens its own connection; Questr reads mail now and
//! then, so there is no pool.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use async_imap::Session;
use async_imap::imap_proto::NameAttribute;
use futures_util::TryStreamExt;
use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use mail_parser::MessageParser;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};

use super::account::{Account, Security, Server};

const TIMEOUT: Duration = Duration::from_secs(30);

type ImapSession = Session<TlsStream<TcpStream>>;

#[allow(deprecated)] // ring has no post-quantum key exchange; fine for mail.
fn tls() -> TlsConnector {
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config =
        ClientConfig::builder_with_provider(Arc::new(tokio_rustls::rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("TLS versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
    TlsConnector::from(Arc::new(config))
}

async fn with_timeout<T>(what: &str, f: impl Future<Output = anyhow::Result<T>>) -> anyhow::Result<T> {
    tokio::time::timeout(TIMEOUT, f)
        .await
        .map_err(|_| anyhow!("{what}: the mail server did not answer in time"))?
}

// ---------------------------------------------------------------- IMAP

pub struct Imap {
    session: ImapSession,
}

/// Logs in to the IMAP server.
pub async fn imap(account: &Account) -> anyhow::Result<Imap> {
    with_timeout(
        "IMAP",
        imap_login(&account.imap, &account.username, &account.password),
    )
    .await
}

async fn imap_login(server: &Server, username: &str, password: &str) -> anyhow::Result<Imap> {
    let host = server.host.trim();
    let tcp = TcpStream::connect((host, server.port))
        .await
        .with_context(|| format!("cannot reach {host}:{}", server.port))?;
    let name = ServerName::try_from(host.to_string()).map_err(|_| anyhow!("{host} is not a host name"))?;
    let client = match server.security {
        Security::Tls => {
            let stream = tls()
                .connect(name, tcp)
                .await
                .with_context(|| format!("TLS with {host} failed"))?;
            let mut client = async_imap::Client::new(stream);
            client
                .read_response()
                .await?
                .ok_or_else(|| anyhow!("{host} sent no greeting"))?;
            client
        }
        Security::Starttls => {
            let mut plain = async_imap::Client::new(tcp);
            plain
                .read_response()
                .await?
                .ok_or_else(|| anyhow!("{host} sent no greeting"))?;
            plain
                .run_command_and_check_ok("STARTTLS", None)
                .await
                .with_context(|| format!("{host} refused STARTTLS"))?;
            let stream = tls()
                .connect(name, plain.into_inner())
                .await
                .with_context(|| format!("TLS with {host} failed"))?;
            async_imap::Client::new(stream)
        }
    };
    let session = client
        .login(username, password)
        .await
        .map_err(|(e, _)| anyhow!("the login was refused ({e})"))?;
    Ok(Imap { session })
}

/// A mail as a list shows it.
#[derive(Clone, Debug)]
pub struct Header {
    pub uid: u32,
    /// The Message-ID, without angle brackets.
    pub message_id: Option<String>,
    /// The Message-ID of the first mail of the conversation.
    pub thread_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub from: String,
    pub to: String,
    pub subject: String,
    /// When the server received it (unix seconds).
    pub received_at: i64,
}

/// A whole mail, as text.
#[derive(Clone, Debug)]
pub struct Full {
    pub header: Header,
    pub cc: String,
    pub text: String,
    pub attachments: Vec<String>,
    /// The links of the HTML part: link text and address, each address
    /// once. The text alone loses them.
    pub links: Vec<(String, String)>,
}

/// Links in a mail's HTML: the text of each link (or "" for an image) and
/// its address, each address once, at most 200.
pub fn html_links(html: &str) -> Vec<(String, String)> {
    static LINK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?is)<a\s[^>]*?href\s*=\s*(?:"([^"]*)"|'([^']*)')[^>]*>(.*?)</a\s*>"#).unwrap()
    });
    static TAG: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?s)<[^>]*>").unwrap());
    let decode = |s: &str| {
        s.replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&nbsp;", " ")
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for c in LINK.captures_iter(html) {
        let url = decode(c.get(1).or(c.get(2)).map_or("", |m| m.as_str()).trim());
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            continue;
        }
        let text = decode(&TAG.replace_all(c.get(3).map_or("", |m| m.as_str()), " "));
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        match out.iter().position(|(_, u)| *u == url) {
            Some(i) if out[i].0.is_empty() => out[i].0 = text,
            Some(_) => {}
            None if out.len() < 200 => out.push((text, url)),
            None => break,
        }
    }
    out
}

fn strip_id(s: &str) -> String {
    s.trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim()
        .to_string()
}

fn addresses(list: Option<mail_parser::AddressList<'_>>) -> String {
    let Some(list) = list else { return String::new() };
    list.mailboxes()
        .map(|m| match (m.name(), m.address()) {
            (Some(n), Some(a)) if !n.trim().is_empty() => format!("{} <{a}>", n.trim()),
            (_, Some(a)) => a.to_string(),
            (Some(n), None) => n.to_string(),
            (None, None) => String::new(),
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn text_list(list: Option<mail_parser::TextList<'_>>) -> Vec<String> {
    let Some(list) = list else { return Vec::new() };
    (0..list.len())
        .filter_map(|i| list.get(i))
        .flat_map(|s| s.split_whitespace().map(strip_id).collect::<Vec<_>>())
        .filter(|s| !s.is_empty())
        .collect()
}

fn header_of(uid: u32, received_at: Option<i64>, raw: &[u8]) -> Header {
    let parsed = MessageParser::default().parse(raw);
    let Some(m) = parsed else {
        return Header {
            uid,
            message_id: None,
            thread_id: None,
            in_reply_to: None,
            references: Vec::new(),
            from: String::new(),
            to: String::new(),
            subject: String::new(),
            received_at: received_at.unwrap_or(0),
        };
    };
    let message_id = m.message_id().map(strip_id).filter(|s| !s.is_empty());
    let references = text_list(m.references());
    let in_reply_to = text_list(m.in_reply_to()).into_iter().next();
    let thread_id = references
        .first()
        .cloned()
        .or_else(|| in_reply_to.clone())
        .or_else(|| message_id.clone());
    Header {
        uid,
        message_id,
        thread_id,
        in_reply_to,
        references,
        from: addresses(m.from()),
        to: addresses(m.to()),
        subject: m.subject().unwrap_or("").trim().to_string(),
        received_at: received_at
            .or_else(|| m.date().map(|d| d.to_timestamp()))
            .unwrap_or(0),
    }
}

/// "9-Dec-2026" for an IMAP search.
pub fn imap_date(secs: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (y, m, d) = crate::db::civil_from_days(secs.div_euclid(86_400));
    format!("{d}-{}-{y}", MONTHS[usize::from(m.clamp(1, 12)) - 1])
}

/// A string for an IMAP command.
pub fn quote(s: &str) -> String {
    let clean: String = s.chars().filter(|c| *c != '\r' && *c != '\n').collect();
    format!("\"{}\"", clean.replace('\\', "\\\\").replace('"', "\\\""))
}

impl Imap {
    /// The folders that hold sent mail and drafts (by their special-use
    /// marks, or by the usual names).
    pub async fn special_folders(&mut self) -> anyhow::Result<(Option<String>, Option<String>)> {
        let names: Vec<_> = self
            .session
            .list(Some(""), Some("*"))
            .await?
            .try_collect()
            .await?;
        let mut sent = None;
        let mut drafts = None;
        for n in &names {
            for a in n.attributes() {
                match a {
                    NameAttribute::Sent => sent = sent.or(Some(n.name().to_string())),
                    NameAttribute::Drafts => drafts = drafts.or(Some(n.name().to_string())),
                    _ => {}
                }
            }
        }
        let by_name = |wanted: &[&str]| {
            names.iter().map(|n| n.name().to_string()).find(|name| {
                let last = name.rsplit(['/', '.']).next().unwrap_or(name).to_lowercase();
                wanted.contains(&last.as_str())
            })
        };
        let sent = sent.or_else(|| {
            by_name(&[
                "sent",
                "sent items",
                "sent messages",
                "gesendet",
                "gesendete objekte",
                "gesendete elemente",
            ])
        });
        let drafts = drafts.or_else(|| by_name(&["drafts", "entwürfe", "entwuerfe"]));
        Ok((sent, drafts))
    }

    /// The newest mails in a folder that match an IMAP search, newest first.
    pub async fn search(
        &mut self,
        folder: &str,
        criteria: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<Header>> {
        self.session
            .examine(folder)
            .await
            .with_context(|| format!("cannot open the folder {folder}"))?;
        let charset = if criteria.is_ascii() { "" } else { "CHARSET UTF-8 " };
        let mut uids: Vec<u32> = self
            .session
            .uid_search(format!("{charset}{criteria}"))
            .await?
            .into_iter()
            .collect();
        uids.sort_unstable_by(|a, b| b.cmp(a));
        uids.truncate(limit);
        self.headers(&uids).await
    }

    async fn headers(&mut self, uids: &[u32]) -> anyhow::Result<Vec<Header>> {
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        let set = uids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        let fetches: Vec<_> = self
            .session
            .uid_fetch(set, "(UID INTERNALDATE BODY.PEEK[HEADER])")
            .await?
            .try_collect()
            .await?;
        let mut out: Vec<Header> = fetches
            .iter()
            .filter_map(|f| {
                let uid = f.uid?;
                Some(header_of(
                    uid,
                    f.internal_date().map(|d| d.timestamp()),
                    f.header().unwrap_or(b""),
                ))
            })
            .collect();
        out.sort_by(|a, b| b.received_at.cmp(&a.received_at).then(b.uid.cmp(&a.uid)));
        Ok(out)
    }

    /// One mail's header.
    pub async fn header(&mut self, folder: &str, uid: u32) -> anyhow::Result<Option<Header>> {
        self.session.examine(folder).await?;
        Ok(self.headers(&[uid]).await?.into_iter().next())
    }

    /// One whole mail, as text.
    pub async fn read(&mut self, folder: &str, uid: u32) -> anyhow::Result<Option<Full>> {
        self.session.examine(folder).await?;
        let fetches: Vec<_> = self
            .session
            .uid_fetch(uid.to_string(), "(UID INTERNALDATE BODY.PEEK[])")
            .await?
            .try_collect()
            .await?;
        let Some(f) = fetches.iter().find(|f| f.uid == Some(uid)) else {
            return Ok(None);
        };
        let raw = f.body().unwrap_or(b"");
        let header = header_of(uid, f.internal_date().map(|d| d.timestamp()), raw);
        let Some(m) = MessageParser::default().parse(raw) else {
            return Ok(Some(Full {
                header,
                cc: String::new(),
                text: String::new(),
                attachments: Vec::new(),
                links: Vec::new(),
            }));
        };
        let text = m.body_text(0).map(|t| t.to_string()).unwrap_or_default();
        let attachments = m
            .attachments()
            .map(|a| a.attachment_name().unwrap_or("(unnamed)").to_string())
            .collect();
        let links = m.body_html(0).map(|h| html_links(&h)).unwrap_or_default();
        Ok(Some(Full {
            header,
            cc: addresses(m.cc()),
            text,
            attachments,
            links,
        }))
    }

    /// The UID of the mail with this Message-ID in a folder.
    pub async fn find(&mut self, folder: &str, message_id: &str) -> anyhow::Result<Option<u32>> {
        self.session.examine(folder).await?;
        let uids = self
            .session
            .uid_search(format!("HEADER Message-ID {}", quote(&strip_id(message_id))))
            .await?;
        Ok(uids.into_iter().max())
    }

    /// Stores a mail in a folder (a draft, or a copy of a sent mail).
    pub async fn append(&mut self, folder: &str, flags: &str, raw: &[u8]) -> anyhow::Result<()> {
        self.session
            .append(folder, Some(flags), None, raw)
            .await
            .with_context(|| format!("cannot save the mail in {folder}"))?;
        Ok(())
    }

    pub async fn logout(mut self) {
        let _ = self.session.logout().await;
    }
}

// ---------------------------------------------------------------- composing

/// A mail to build.
pub struct Draft<'a> {
    pub from_name: &'a str,
    pub to: &'a [String],
    pub cc: &'a [String],
    pub subject: &'a str,
    pub text: &'a str,
    pub signature: &'a [String],
    /// The mail this answers.
    pub reply_to: Option<&'a Header>,
    /// (file name, PDF bytes)
    pub attachments: Vec<(String, Vec<u8>)>,
}

pub struct Built {
    pub message: Message,
    pub raw: Vec<u8>,
    pub message_id: String,
    pub thread_id: String,
}

fn mailbox(s: &str) -> anyhow::Result<Mailbox> {
    s.trim()
        .parse::<Mailbox>()
        .map_err(|_| anyhow!("\"{}\" is not an email address", s.trim()))
}

pub fn build(account: &Account, d: &Draft<'_>) -> anyhow::Result<Built> {
    if d.to.is_empty() {
        bail!("Give at least one address in `to`.");
    }
    let from_address = account
        .address
        .parse()
        .map_err(|_| anyhow!("the mailbox address is not valid"))?;
    let name = d.from_name.trim();
    let message_id = format!("{}@{}", uuid::Uuid::new_v4().simple(), account.domain());
    let mut b = Message::builder()
        .from(Mailbox::new(
            (!name.is_empty()).then(|| name.to_string()),
            from_address,
        ))
        .subject(d.subject.trim())
        .message_id(Some(format!("<{message_id}>")));
    for to in d.to {
        b = b.to(mailbox(to)?);
    }
    for cc in d.cc {
        b = b.cc(mailbox(cc)?);
    }
    let mut thread_id = message_id.clone();
    if let Some(r) = d.reply_to
        && let Some(mid) = &r.message_id
    {
        let mut refs = r.references.clone();
        refs.push(mid.clone());
        b = b.in_reply_to(format!("<{mid}>")).references(
            refs.iter()
                .map(|r| format!("<{r}>"))
                .collect::<Vec<_>>()
                .join(" "),
        );
        thread_id = r.thread_id.clone().unwrap_or_else(|| mid.clone());
    }
    let (plain, html) = super::body(d.text, d.signature);
    let body = MultiPart::alternative_plain_html(plain, html);
    let message = if d.attachments.is_empty() {
        b.multipart(body)?
    } else {
        let mut mixed = MultiPart::mixed().multipart(body);
        for (file, bytes) in &d.attachments {
            let part: SinglePart = Attachment::new(file.clone()).body(
                bytes.clone(),
                ContentType::parse("application/pdf").expect("content type"),
            );
            mixed = mixed.singlepart(part);
        }
        b.multipart(mixed)?
    };
    let raw = message.formatted();
    Ok(Built {
        message,
        raw,
        message_id,
        thread_id,
    })
}

// ---------------------------------------------------------------- SMTP

fn smtp_transport(
    server: &Server,
    username: &str,
    password: &str,
) -> anyhow::Result<AsyncSmtpTransport<Tokio1Executor>> {
    let host = server.host.trim();
    let builder = match server.security {
        Security::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(host)?,
        Security::Starttls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)?,
    };
    Ok(builder
        .port(server.port)
        .credentials(Credentials::new(username.to_string(), password.to_string()))
        .timeout(Some(TIMEOUT))
        .build())
}

/// Sends a built mail.
pub async fn send(account: &Account, built: &Built) -> anyhow::Result<()> {
    let transport = smtp_transport(&account.smtp, &account.smtp_username, &account.smtp_password)?;
    transport
        .send_raw(built.message.envelope(), &built.raw)
        .await
        .map_err(|e| anyhow!("the mail server did not take the mail ({e})"))?;
    Ok(())
}

/// Logs in to the SMTP server without sending anything.
pub async fn test_smtp(server: &Server, username: &str, password: &str) -> anyhow::Result<()> {
    let transport = smtp_transport(server, username, password)?;
    match transport.test_connection().await {
        Ok(true) => Ok(()),
        Ok(false) => bail!("the server closed the connection"),
        Err(e) => bail!("{e}"),
    }
}

/// Logs in to the IMAP server and finds the special folders.
pub async fn test_imap(
    server: &Server,
    username: &str,
    password: &str,
) -> anyhow::Result<(Option<String>, Option<String>)> {
    with_timeout("IMAP", async {
        let mut imap = imap_login(server, username, password).await?;
        let folders = imap.special_folders().await;
        imap.logout().await;
        folders
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_links_keep_text_and_address() {
        let html = r#"<a href="https://e.example.com/c?u=1&amp;t=2"><img src="x"></a>
            <a class="t" href='https://e.example.com/c?u=1&amp;t=2'><b>Rust Developer</b> at Acme</a>
            <a href="mailto:x@example.com">Mail</a>
            <a href="https://example.com/unsubscribe">Unsubscribe</a>"#;
        assert_eq!(
            html_links(html),
            vec![
                (
                    "Rust Developer at Acme".to_string(),
                    "https://e.example.com/c?u=1&t=2".to_string()
                ),
                (
                    "Unsubscribe".to_string(),
                    "https://example.com/unsubscribe".to_string()
                ),
            ]
        );
    }

    #[test]
    fn dates_and_quotes_for_imap() {
        // 2026-12-09
        assert_eq!(imap_date(1_796_817_535), "9-Dec-2026");
        assert_eq!(quote(r#"a "b" \c"#), r#""a \"b\" \\c""#);
        assert_eq!(quote("x\r\ny"), "\"xy\"");
    }

    #[test]
    fn headers_give_the_thread() {
        let raw = b"From: \"Jane Doe\" <jane@acme.com>\r\nTo: me@example.org\r\nSubject: Re: Bewerbung\r\nMessage-ID: <c@acme.com>\r\nIn-Reply-To: <b@example.org>\r\nReferences: <a@example.org> <b@example.org>\r\nDate: Wed, 9 Dec 2026 10:00:00 +0000\r\n\r\n";
        let h = header_of(7, None, raw);
        assert_eq!(h.message_id.as_deref(), Some("c@acme.com"));
        assert_eq!(h.thread_id.as_deref(), Some("a@example.org"));
        assert_eq!(h.in_reply_to.as_deref(), Some("b@example.org"));
        assert_eq!(h.from, "Jane Doe <jane@acme.com>");
        assert_eq!(h.subject, "Re: Bewerbung");
        assert!(h.received_at > 1_700_000_000);

        let first = header_of(1, Some(5), b"Message-ID: <x@y>\r\nSubject: Hi\r\n\r\n");
        assert_eq!(first.thread_id.as_deref(), Some("x@y"));
        assert_eq!(first.received_at, 5);
    }

    fn account() -> Account {
        let server = Server {
            host: "mail.example.org".into(),
            port: 465,
            security: Security::Tls,
        };
        Account {
            address: "anna@example.org".into(),
            imap: server.clone(),
            smtp: server,
            username: "anna".into(),
            password: "x".into(),
            smtp_username: "anna".into(),
            smtp_password: "x".into(),
            sent_folder: None,
            drafts_folder: None,
            provider: None,
        }
    }

    #[test]
    fn replies_keep_the_thread() {
        let original = header_of(
            3,
            None,
            b"From: hr@acme.com\r\nMessage-ID: <q@acme.com>\r\nReferences: <root@example.org>\r\nSubject: Termin\r\n\r\n",
        );
        let to = vec!["HR <hr@acme.com>".to_string()];
        let built = build(
            &account(),
            &Draft {
                from_name: "Anna Müller",
                to: &to,
                cc: &[],
                subject: "Re: Termin",
                text: "Hallo,\n\ndanke!",
                signature: &["Anna Müller".into()],
                reply_to: Some(&original),
                attachments: vec![("CV.pdf".into(), b"%PDF-1.7".to_vec())],
            },
        )
        .unwrap();
        assert_eq!(built.thread_id, "root@example.org");
        assert!(built.message_id.ends_with("@example.org"));
        let raw = String::from_utf8_lossy(&built.raw);
        assert!(raw.contains("In-Reply-To: <q@acme.com>"), "{raw}");
        assert!(raw.contains("<root@example.org> <q@acme.com>"), "{raw}");
        assert!(raw.contains("CV.pdf"), "{raw}");
        assert!(raw.contains("text/html"), "{raw}");

        let bad = vec!["not an address".to_string()];
        let err = build(
            &account(),
            &Draft {
                from_name: "",
                to: &bad,
                cc: &[],
                subject: "x",
                text: "y",
                signature: &[],
                reply_to: None,
                attachments: Vec::new(),
            },
        );
        assert!(err.is_err());
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// `cargo test -- --ignored login_refused_live --nocapture`: TLS works and
    /// a wrong login is reported as such.
    #[tokio::test]
    #[ignore = "needs the network"]
    async fn login_refused_live() {
        for (host, port, security) in [
            ("imap.gmail.com", 993, Security::Tls),
            ("mail.your-server.de", 993, Security::Tls),
            ("mail.your-server.de", 143, Security::Starttls),
        ] {
            let r = test_imap(
                &Server {
                    host: host.into(),
                    port,
                    security,
                },
                "nobody@example.org",
                "wrong",
            )
            .await;
            println!("IMAP {host}:{port}: {r:?}");
        }
        for (host, port, security) in [
            ("smtp.gmail.com", 465, Security::Tls),
            ("smtp.gmail.com", 587, Security::Starttls),
            ("mail.your-server.de", 465, Security::Tls),
        ] {
            let r = test_smtp(
                &Server {
                    host: host.into(),
                    port,
                    security,
                },
                "nobody@example.org",
                "wrong",
            )
            .await;
            println!("SMTP {host}:{port}: {r:?}");
        }
    }
}
