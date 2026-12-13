//! Client for the Apps Script web app in `gas/Code.js` (claude_teacher.md §1).

use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::error::Error;

/// Calls `action` on the web app and returns its JSON reply.
///
/// `params` must be a JSON object. The token goes into the body because Apps
/// Script can't read request headers, and the web app answers HTTP 200 even on
/// failure, so success is the reply's `ok` field. reqwest follows the 302 to
/// script.googleusercontent.com with a GET, as Apps Script expects.
pub fn call(
    client: &Client,
    url: &str,
    token: &str,
    action: &str,
    mut params: Value,
) -> Result<Value, Box<dyn Error>> {
    params["token"] = json!(token);
    params["action"] = json!(action);

    let response = client.post(url).json(&params).send()?;
    let status = response.status();
    let text = response.text()?;
    let reply: Value = serde_json::from_str(&text).map_err(|_| {
        format!(
            "web app answered HTTP {status} with something other than JSON; check that webapp_url \
             is the /exec URL and the deployment's access is \"Anyone\". Body starts: {}",
            text.chars()
                .take(200)
                .collect::<String>()
                .replace('\n', " ")
        )
    })?;

    if reply["ok"] != json!(true) {
        let reason = reply["error"].as_str().unwrap_or("no error message");
        return Err(format!("web app `{action}` failed: {reason}").into());
    }
    Ok(reply)
}
