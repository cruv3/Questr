//! Read-only diagnostics for a single application tab. Do not return page text
//! or raw CDP errors to the step log.
use std::sync::Arc;

use anyhow::{Context, ensure};
use serde_json::{Value, json};

use super::{Browser, Cdp};

impl Browser {
    pub(crate) async fn inspect_form(self: &Arc<Self>, token: &str, url: &str) -> Option<Value> {
        let mut tabs = self.turn_tabs(token).into_iter().filter(|tab| tab.url == url);
        let tab = tabs.next()?;
        if tabs.next().is_some() || !url.starts_with("https://") {
            return None;
        }
        let cdp = self.ensure().await.ok()?;
        let attached = cdp
            .call(
                "Target.attachToTarget",
                json!({"targetId": tab.target_id, "flatten": true}),
                None,
            )
            .await
            .ok()?;
        let session = attached["sessionId"].as_str()?;
        let status = inspect(&cdp, session, url).await;
        let _ = cdp
            .call("Target.detachFromTarget", json!({"sessionId":session}), None)
            .await;
        self.has_turn(token).then_some(status.ok()?)
    }
}

async fn inspect(cdp: &Cdp, session: &str, url: &str) -> anyhow::Result<Value> {
    let session = Some(session);
    let tree = cdp.call("Page.getFrameTree", json!({}), session).await?;
    let frame = &tree["frameTree"]["frame"];
    ensure!(frame["unreachableUrl"].is_null());
    let world = cdp
        .call(
            "Page.createIsolatedWorld",
            json!({"frameId":frame["id"]}),
            session,
        )
        .await?;
    let result = cdp
        .call(
            "Runtime.callFunctionOn",
            json!({
                "executionContextId": world["executionContextId"].as_i64().context("missing context")?,
                "functionDeclaration": include_str!("form.js"),
                "arguments": [{"value": url}],
                "returnByValue": true,
            }),
            session,
        )
        .await?;
    let status = &result["result"]["value"];
    ensure!(status.is_object());
    Ok(status.clone())
}
