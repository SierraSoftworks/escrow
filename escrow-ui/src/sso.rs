//! Going to the identity provider and coming back.
//!
//! This leaves the page altogether, so where somebody was is kept in the tab until they return.

use escrow_api::{SingleSignOnResponse, StartSingleSignOn};
use wasm_bindgen::JsValue;
use web_sys::UrlSearchParams;

use crate::api::{self, Result, problem};
use crate::browser::window;

const CAME_FROM: &str = "escrow:came-from";

/// What came back from the identity provider.
pub struct Return {
    /// Missing if they turned back, or the provider turned them away.
    pub answer: Option<SingleSignOnResponse>,
    /// The page they left, as a path on this site.
    pub came_from: String,
}

/// Signs in or makes an account.
pub async fn start(start: &StartSingleSignOn) -> Result<()> {
    leave(&api::start_single_sign_on(start).await?.url)
}

/// Adds it to the account that is signed in.
pub async fn link() -> Result<()> {
    leave(&api::start_linking().await?.url)
}

fn leave(url: &str) -> Result<()> {
    let location = window().location();
    let path = location.pathname().unwrap_or_default();
    let hash = location.hash().unwrap_or_default();
    if let Ok(Some(storage)) = window().session_storage() {
        let _ = storage.set_item(CAME_FROM, &format!("{path}{hash}"));
    }
    // An invite is in the address, and shouldn't stay in the browser's history.
    if hash.is_empty() {
        location.assign(url)
    } else {
        location.replace(url)
    }
    .map_err(|_| problem("Your browser couldn't open the sign-in page. Please try again."))
}

/// Takes the answer out of the address, so that it isn't kept or used twice. There is none if
/// somebody opened the page themselves.
pub fn arrive() -> Option<Return> {
    let window = window();
    let query = UrlSearchParams::new_with_str(&window.location().search().ok()?).ok()?;
    let came_from = window.session_storage().ok().flatten().and_then(|storage| {
        let path = storage.get_item(CAME_FROM).ok().flatten();
        let _ = storage.remove_item(CAME_FROM);
        path
    });
    if let Ok(history) = window.history() {
        let path = window.location().pathname().ok();
        let _ = history.replace_state_with_url(&JsValue::NULL, "", path.as_deref());
    }

    let answer = query
        .get("state")
        .zip(query.get("code"))
        .map(|(state, code)| SingleSignOnResponse { state, code });
    if answer.is_none() && query.get("error").is_none() {
        return None;
    }
    Some(Return {
        answer,
        came_from: came_from.unwrap_or_else(|| "/".into()),
    })
}
