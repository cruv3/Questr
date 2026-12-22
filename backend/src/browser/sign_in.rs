//! Only a turn holding the browser slot can request an automatic sign-in.
//! Neither the tool arguments nor its response contain credentials.
use std::collections::HashSet;
use std::sync::Arc;

use anyhow::{Context, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::SqlitePool;

use super::{Browser, Cdp, tab_ids};
use crate::site_logins::{Scope, reserve};

pub(super) struct BrowserTurn {
    token: String,
    excluded: HashSet<String>,
}

pub(crate) struct TurnGuard<'a> {
    browser: &'a Browser,
}

impl TurnGuard<'_> {
    pub fn contains(&self, id: &str) -> bool {
        self.browser
            .login_turn
            .lock()
            .unwrap()
            .as_ref()
            .is_none_or(|t| t.excluded.contains(id))
    }
}

impl Drop for TurnGuard<'_> {
    fn drop(&mut self) {
        self.browser.login_turn.lock().unwrap().take();
    }
}

pub fn tool() -> Value {
    json!({
        "name": "sign_in",
        "description": "On a job portal's visible existing-account sign-in form, try the user's saved login once. Pass the HTTPS origin and, if present, the company query parameter separately. Never pass a full URL or credentials. Check the page afterwards. Never read credentials or retry.",
        "inputSchema": {
            "type":"object", "additionalProperties": false, "required":["origin"],
            "properties":{
                "origin":{"type":"string","description":"Example: https://jobs.example.org"},
                "company":{"type":"string","description":"Exact company parameter of the current login URL. Required on SuccessFactors. Omit if absent."}
            }
        }
    })
}

#[derive(Serialize)]
pub(crate) struct Outcome {
    submitted: bool,
    pub message: &'static str,
}

fn stopped(message: &'static str) -> Outcome {
    Outcome {
        submitted: false,
        message,
    }
}

pub(crate) enum Access<'a> {
    Manual(i64),
    Automatic { token: &'a str, expected: &'a Scope },
}

impl Browser {
    // The form_slot permit outlives this guard, including on cancellation.
    pub(crate) fn begin_turn(&self, token: &str) -> TurnGuard<'_> {
        let mut turn = self.login_turn.lock().unwrap();
        *turn = Some(BrowserTurn {
            token: token.to_owned(),
            excluded: tab_ids(&self.tabs()),
        });
        TurnGuard { browser: self }
    }

    pub(super) fn exclude_tab(&self, id: &str) {
        if let Some(turn) = self.login_turn.lock().unwrap().as_mut() {
            turn.excluded.insert(id.to_owned());
        }
    }

    pub(crate) fn has_turn(&self, token: &str) -> bool {
        self.login_turn
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|t| t.token == token)
    }

    /// Exclude pre-existing tabs and tabs opened by viewers or background readers.
    pub(crate) fn turn_tabs(&self, token: &str) -> Vec<super::Tab> {
        let guard = self.login_turn.lock().unwrap();
        let Some(turn) = guard.as_ref().filter(|turn| turn.token == token) else {
            return Vec::new();
        };
        self.tabs()
            .into_iter()
            .filter(|tab| !turn.excluded.contains(&tab.target_id))
            .collect()
    }

    pub(crate) async fn auto_sign_in(
        self: &Arc<Self>,
        db: &SqlitePool,
        token: &str,
        origin: &str,
        company: Option<&str>,
    ) -> Outcome {
        let origin = origin.strip_suffix('/').unwrap_or(origin);
        let tab = {
            let guard = self.login_turn.lock().unwrap();
            let Some(turn) = guard.as_ref().filter(|t| t.token == token) else {
                return stopped("No active browser turn.");
            };
            let mut candidates = self.tabs().into_iter().filter(|tab| {
                !turn.excluded.contains(&tab.target_id)
                    && reqwest::Url::parse(&tab.url)
                        .is_ok_and(|url| url.origin().ascii_serialization() == origin)
            });
            let Some(tab) = candidates.next() else {
                return stopped("No matching new HTTPS tab. Continue manually.");
            };
            if candidates.next().is_some() {
                return stopped("More than one tab matches. Continue manually.");
            }
            tab
        };
        let Some(expected) = Scope::parse(&tab.url).filter(|s| s.company.as_deref() == company) else {
            return stopped("The employer could not be verified. Continue manually.");
        };
        self.sign_in(
            db,
            &tab.target_id,
            Access::Automatic {
                token,
                expected: &expected,
            },
        )
        .await
    }

    pub(crate) async fn sign_in(self: &Arc<Self>, db: &SqlitePool, id: &str, access: Access<'_>) -> Outcome {
        let _lease = self.lease();
        if !self.tabs().iter().any(|tab| tab.target_id == id) {
            return stopped("The selected tab is no longer open.");
        }
        // Never forward CDP exceptions, form values or third-party text to a log or to the caller.
        let unavailable = || stopped("Could not verify the sign-in. Check the page and continue manually.");
        let Ok(cdp) = self.ensure().await else {
            return unavailable();
        };
        let Ok(attached) = cdp
            .call(
                "Target.attachToTarget",
                json!({"targetId":id,"flatten":true}),
                None,
            )
            .await
        else {
            return unavailable();
        };
        let Some(session) = attached["sessionId"].as_str() else {
            return unavailable();
        };
        let result = self.submit(db, &cdp, session, access).await;
        let _ = cdp
            .call("Target.detachFromTarget", json!({"sessionId":session}), None)
            .await;
        result.unwrap_or_else(|_| unavailable())
    }

    async fn submit(
        &self,
        db: &SqlitePool,
        cdp: &Cdp,
        session: &str,
        access: Access<'_>,
    ) -> anyhow::Result<Outcome> {
        let tree = cdp.call("Page.getFrameTree", json!({}), Some(session)).await?;
        let frame = &tree["frameTree"]["frame"];
        let scope = Scope::parse(frame["url"].as_str().unwrap_or_default()).context("unsupported site")?;
        ensure!(frame["securityOrigin"] == scope.origin && frame["unreachableUrl"].is_null());
        let manual_id = match access {
            Access::Manual(id) => Some(id),
            Access::Automatic { token, expected } => {
                ensure!(expected == &scope && self.has_turn(token));
                None
            }
        };
        let world = cdp
            .call(
                "Page.createIsolatedWorld",
                json!({"frameId":frame["id"]}),
                Some(session),
            )
            .await?;
        let context = world["executionContextId"].as_i64().context("missing context")?;
        let inspect = |user: Option<String>, pass: Option<String>| {
            cdp.call(
                "Runtime.callFunctionOn",
                json!({
                    "executionContextId": context,
                    "functionDeclaration": include_str!("sign_in.js"),
                    "arguments": [
                        {"value": user}, {"value": pass},
                        {"value": scope.origin}, {"value": scope.company}
                    ],
                    "returnByValue": true,
                }),
                Some(session),
            )
        };
        // Unsupported pages and challenges do not consume the cooldown.
        let mut response = inspect(None, None).await?;
        if response["result"]["value"] == "ready" {
            let Some((username, password)) = reserve(db, &scope, manual_id).await? else {
                return Ok(stopped(if manual_id.is_none() {
                    "No automatic login available or already attempted recently. Continue manually."
                } else {
                    "No matching login or sign-in just attempted. Check the tab and saved login."
                }));
            };
            if let Access::Automatic { token, .. } = access {
                ensure!(self.has_turn(token));
            }
            response = inspect(Some(username), Some(password)).await?;
        }
        Ok(match response["result"]["value"].as_str() {
            Some("submitted") => Outcome {
                submitted: true,
                message: "Sign-in submitted. Check the page for a confirmation or a verification step.",
            },
            Some("challenge") => stopped("Verification required. Complete it in the browser."),
            Some("unsupported") => {
                stopped("Open a standard sign-in form with username and password, or sign in manually.")
            }
            _ => stopped("Could not verify this sign-in page. Continue manually."),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{browser::Tab, config::Config, db};

    #[tokio::test]
    async fn only_the_active_turn_can_use_unambiguous_new_tabs() {
        let browser = Browser::new(&Config::from_env().unwrap());
        let db = db::open_in_memory().await.unwrap();
        let origin = "https://career5.successfactors.eu";
        let tab = |id: &str, path: &str| Tab {
            target_id: id.into(),
            url: format!("{origin}/{path}"),
            title: String::new(),
        };
        let existing = tab("old", "?company=one");
        browser.tabs.send_replace(vec![existing.clone()]);
        let guard = browser.begin_turn("owner");
        assert!(browser.has_turn("owner"));
        assert!(!browser.has_turn("other"));
        let attempt = || browser.auto_sign_in(&db, "owner", origin, Some("one"));
        assert!(attempt().await.message.starts_with("No matching"));
        browser
            .tabs
            .send_replace(vec![existing.clone(), tab("new", "?company=two")]);
        assert!(attempt().await.message.contains("employer"));
        browser
            .tabs
            .send_replace(vec![existing, tab("new", "?company=one"), tab("ambiguous", "")]);
        assert!(attempt().await.message.starts_with("More than one"));
        browser.exclude_tab("new");
        assert!(guard.contains("new"));
        assert!(attempt().await.message.contains("employer"));
        drop(guard);
        assert!(!browser.has_turn("owner"));
        assert!(attempt().await.message.starts_with("No active"));
    }
}
