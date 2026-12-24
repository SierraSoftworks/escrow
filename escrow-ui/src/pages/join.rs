use escrow_api::{SignUps, StartRegistration};
use yew::prelude::*;
use yew_router::prelude::Redirect;
use yewi::prelude::*;

use crate::app::{Route, use_session};
use crate::browser::{origin, window};
use crate::components::{Notice, Page, ProblemAlert, muted, small};
use crate::pages::sign_in::{JoinButtons, SignIn, card_title, promise, use_door};

/// The link that somebody can use to make an account.
pub fn invite_link(token: &str) -> String {
    format!("{}/join#{token}", origin())
}

#[component]
pub fn Join() -> Html {
    let session = use_session();
    let door = use_door();
    let was_member = use_state(|| session.me.is_some());
    let token = use_state(|| {
        let hash = window().location().hash().unwrap_or_default();
        hash.trim_start_matches('#').trim().to_owned()
    });

    if session.info.setup_required {
        return html! { <SignIn /> };
    }
    if *was_member && session.me.is_some() {
        return html! {
            <Notice title="You already have an account" icon={icons::MAIL_OPEN}
                text={html! { { "You're signed in, so you don't need this invite. Someone else can still use it." } }}
                actions={html! { <Button size={Size::Large} variant={ButtonVariant::Primary} href={NavTarget::route(Route::Home)}>{ "Go to my seals" }</Button> }} />
        };
    }
    if session.me.is_some() {
        // This replaces the page, so the invite doesn't stay in the browser's history.
        return html! { <Redirect<Route> to={Route::Home} /> };
    }
    if token.is_empty() || !session.info.accepts_invites() {
        let why = if token.is_empty() {
            "Part of the link is missing. Copy the whole of it, or ask for a new one."
        } else {
            "This site isn't accepting new accounts."
        };
        return html! {
            <Notice title="This invite doesn't work" icon={icons::UNLINK} tone={Tone::Warn} text={html! { { why } }}
                actions={html! { <Button size={Size::Large} href={NavTarget::route(Route::Home)}>{ "Go to the start page" }</Button> }} />
        };
    }

    let start = StartRegistration {
        invite: Some((*token).clone()),
        ..Default::default()
    };
    html! {
        <Page title="Invite">
            <HeroCard class="door-card" aside={promise()}>
                { card_title("You've been invited") }
                { muted("Make your account in a few seconds. Whoever invited you will see that the invite was used, but not which account is yours.") }
                <ProblemAlert problem={door.problem.clone()} />
                <JoinButtons door={door.clone()} {start} allowed={Callback::from(|sign_ups| sign_ups != SignUps::Closed)} />
                { small("You don't need an account to open a link or check something.") }
            </HeroCard>
        </Page>
    }
}
