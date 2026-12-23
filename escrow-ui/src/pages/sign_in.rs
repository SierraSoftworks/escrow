use escrow_api::{Problem, SignUps, StartRegistration};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::Redirect;
use yewi::prelude::*;

use crate::app::{Route, use_session};
use crate::components::{Page, ProblemAlert};
use crate::passkey;

/// The page at `/sign-in`, which moves on once there is an account.
#[component]
pub fn SignInPage() -> Html {
    if use_session().me.is_some() {
        html! { <Redirect<Route> to={Route::Home} /> }
    } else {
        html! { <SignIn /> }
    }
}

/// A way in to an account.
#[derive(Clone, PartialEq)]
pub enum Entry {
    SignIn,
    Create(StartRegistration),
}

#[derive(Clone, PartialEq)]
pub struct Door {
    /// What the browser is asking about at the moment.
    pub trying: Option<Entry>,
    pub problem: Option<Problem>,
    pub enter: Callback<Entry>,
}

/// Signs in or makes an account, one at a time.
#[hook]
pub fn use_door() -> Door {
    let set_me = use_session().set_me;
    let trying = use_state(|| None);
    let problem = use_state(|| None);
    Door {
        trying: (*trying).clone(),
        problem: (*problem).clone(),
        enter: Callback::from(move |entry: Entry| {
            if trying.is_some() {
                return;
            }
            let (trying, problem, set_me) = (trying.clone(), problem.clone(), set_me.clone());
            trying.set(Some(entry.clone()));
            problem.set(None);
            spawn_local(async move {
                let result = match entry {
                    Entry::SignIn => passkey::sign_in().await,
                    Entry::Create(start) => passkey::create_account(&start).await,
                };
                trying.set(None);
                match result {
                    Ok(me) => set_me.emit(Some(me)),
                    Err(err) => problem.set(Some(err)),
                }
            });
        }),
    }
}

#[component]
pub fn SignIn() -> Html {
    let session = use_session();
    let door = use_door();
    let token = use_state(String::new);

    if session.info.setup_required {
        let on_submit = {
            let token = token.clone();
            door.enter.reform(move |event: SubmitEvent| {
                event.prevent_default();
                Entry::Create(StartRegistration {
                    setup_token: Some(token.trim().to_owned()),
                    ..Default::default()
                })
            })
        };
        return html! {
            <Page title="Set up" narrow=true>
                <PageHeader title="Set up Escrow" subtitle="You're the first one here. Make your account, which will be in charge of this site." />
                <Card>
                    <form onsubmit={on_submit}><Stack>
                        <ProblemAlert problem={door.problem.clone()} />
                        <Field label="Setup code" hint="It's in the file called “setup-token” in the server's data folder.">
                            <TextInput mono=true autocomplete="off" value={(*token).clone()} on_input={let token = token.clone(); move |text| token.set(text)} />
                        </Field>
                        <Cluster><Button kind={ButtonKind::Submit} variant={ButtonVariant::Primary} icon={icons::USER_PLUS} loading={door.trying.is_some()} disabled={token.trim().is_empty()}>{ "Create my account" }</Button></Cluster>
                        <Text size={TextSize::Sm} color={TextColor::Muted}>{ "There's no password. Your device will ask for your face, fingerprint or PIN." }</Text>
                    </Stack></form>
                </Card>
            </Page>
        };
    }

    let create = Entry::Create(StartRegistration::default());
    let new_here = match session.info.sign_ups {
        SignUps::Open => html! {
            <Card title="New here?" level={2}>
                <Stack>
                    <Text>{ "Make an account in a few seconds. We won't ask for your name or email." }</Text>
                    <Cluster><Button icon={icons::USER_PLUS} loading={door.trying.as_ref() == Some(&create)} disabled={door.trying == Some(Entry::SignIn)}
                        on_click={door.enter.reform(move |_: MouseEvent| create.clone())}>{ "Create my account" }</Button></Cluster>
                    <NoPassword />
                </Stack>
            </Card>
        },
        SignUps::Invite => html! {
            <Text size={TextSize::Sm} color={TextColor::Muted}>{ "New here? You need an invite link from the person who runs this site." }</Text>
        },
        SignUps::Closed => Html::default(),
    };
    html! {
        <Page title="Sign in" narrow=true>
            <PageHeader title="Sign in to Escrow" subtitle="There's no password, and we don't ask who you are." />
            <ProblemAlert problem={door.problem.clone()} />
            <Card>
                <Stack>
                    <Cluster><Button variant={ButtonVariant::Primary} size={Size::Large} icon={icons::FINGERPRINT_PATTERN} loading={door.trying == Some(Entry::SignIn)} disabled={matches!(door.trying, Some(Entry::Create(_)))}
                        on_click={door.enter.reform(|_: MouseEvent| Entry::SignIn)}>{ "Sign in with face, fingerprint or PIN" }</Button></Cluster>
                    <Text size={TextSize::Sm} color={TextColor::Muted}>{ "You don't need an account to open a link or check something." }</Text>
                </Stack>
            </Card>
            { new_here }
        </Page>
    }
}

/// What to know before making an account.
#[component]
pub fn NoPassword() -> Html {
    html! {
        <Text size={TextSize::Sm} color={TextColor::Muted}>{ "There's no password. Your device will ask for your face, fingerprint or PIN, and that's the only way in. Afterwards, add a second device so you can't get locked out." }</Text>
    }
}
