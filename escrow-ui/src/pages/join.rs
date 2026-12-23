use escrow_api::{SignUps, StartRegistration};
use yew::prelude::*;
use yew_router::prelude::Redirect;
use yewi::prelude::*;

use crate::app::{Route, use_session};
use crate::browser::{origin, window};
use crate::components::{Page, ProblemAlert};
use crate::pages::sign_in::{Entry, NoPassword, SignIn, use_door};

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
            <Page title="Invite" narrow=true>
                <PageHeader title="You already have an account" subtitle="You're signed in, so you don't need this invite. Someone else can still use it." />
                <Cluster><Button variant={ButtonVariant::Primary} href={NavTarget::route(Route::Home)}>{ "Go to my seals" }</Button></Cluster>
            </Page>
        };
    }
    if session.me.is_some() {
        // This replaces the page, so the invite doesn't stay in the browser's history.
        return html! { <Redirect<Route> to={Route::Home} /> };
    }
    if token.is_empty() || session.info.sign_ups == SignUps::Closed {
        return html! {
            <Page title="Invite" narrow=true>
                <PageHeader title="This invite doesn't work" subtitle={if token.is_empty() {
                    "Part of the link is missing. Copy the whole of it, or ask for a new one."
                } else {
                    "This site isn't accepting new accounts."
                }} />
                <Cluster><Button href={NavTarget::route(Route::Home)}>{ "Go to the start page" }</Button></Cluster>
            </Page>
        };
    }

    let start = StartRegistration {
        invite: Some((*token).clone()),
        ..Default::default()
    };
    html! {
        <Page title="Invite" narrow=true>
            <PageHeader title="You've been invited to Escrow" subtitle="Lock in what you know today, and show it later. Anyone can then tell it hasn't changed." />
            <ProblemAlert problem={door.problem.clone()} />
            <Card>
                <Stack>
                    <Text>{ "We won't ask for your name or email. The person who invited you will see that the invite was used, but not which account is yours." }</Text>
                    <Cluster><Button variant={ButtonVariant::Primary} size={Size::Large} icon={icons::USER_PLUS} loading={door.trying.is_some()}
                        on_click={door.enter.reform(move |_: MouseEvent| Entry::Create(start.clone()))}>{ "Create my account" }</Button></Cluster>
                    <NoPassword />
                </Stack>
            </Card>
        </Page>
    }
}
