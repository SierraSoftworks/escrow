use escrow_api::{Problem, SignUps, StartRegistration, StartSingleSignOn};
use gloo_timers::future::TimeoutFuture;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::Redirect;
use yewi::prelude::*;

use crate::app::{Route, use_session};
use crate::components::{Page, ProblemAlert};
use crate::{passkey, sso};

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
    /// Goes to the identity provider, for either.
    Sso(StartSingleSignOn),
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
                    Entry::Sso(start) => {
                        let left = sso::start(&start).await;
                        if left.is_ok() {
                            // The page is about to go. If it doesn't, they can try again.
                            TimeoutFuture::new(10_000).await;
                        }
                        trying.set(None);
                        problem.set(left.err());
                        return;
                    }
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

#[derive(Properties, PartialEq)]
pub struct SsoButtonProps {
    pub door: Door,
    pub entry: Entry,
    #[prop_or_default]
    pub size: Size,
    pub children: Html,
}

/// Goes to the identity provider.
#[component]
pub fn SsoButton(props: &SsoButtonProps) -> Html {
    let (door, entry) = (&props.door, props.entry.clone());
    let trying = door.trying.as_ref();
    html! {
        <Button icon={icons::LOG_IN} size={props.size} loading={trying == Some(&entry)} disabled={trying.is_some_and(|other| *other != entry)}
            on_click={door.enter.reform(move |_: MouseEvent| entry.clone())}>{ props.children.clone() }</Button>
    }
}

#[derive(Properties, PartialEq)]
pub struct JoinButtonsProps {
    pub door: Door,
    /// What lets them join, such as an invite.
    pub start: StartRegistration,
    /// The rules for each way that would let them in.
    pub allowed: Callback<SignUps, bool>,
}

/// Every way that this person could make an account.
#[component]
pub fn JoinButtons(props: &JoinButtonsProps) -> Html {
    let info = use_session().info;
    let (door, start) = (&props.door, props.start.clone());
    let passkey = props.allowed.emit(info.sign_ups);
    let sso = info
        .single_sign_on
        .filter(|sso| props.allowed.emit(sso.sign_ups));
    let create = Entry::Create(start.clone());
    let trying = door.trying.as_ref();
    html! {
        <>
            <Cluster>
                if passkey {
                    <Button variant={ButtonVariant::Primary} icon={icons::USER_PLUS} loading={trying == Some(&create)} disabled={trying.is_some_and(|other| *other != create)}
                        on_click={door.enter.reform({ let create = create.clone(); move |_: MouseEvent| create.clone() })}>{ "Create my account" }</Button>
                }
                if let Some(sso) = &sso {
                    <SsoButton door={door.clone()} entry={Entry::Sso(StartSingleSignOn { create: Some(start) })}>{ format!("Create it with {}", sso.name) }</SsoButton>
                }
            </Cluster>
            if passkey { <NoPassword /> }
            if let Some(sso) = sso { <AboutSso name={sso.name} /> }
        </>
    }
}

#[derive(Properties, PartialEq)]
struct AboutSsoProps {
    name: AttrValue,
}

/// What somebody who wants to be anonymous should know.
#[component]
fn AboutSso(props: &AboutSsoProps) -> Html {
    let name = &props.name;
    html! {
        <Text size={TextSize::Sm} color={TextColor::Muted}>{ format!("If you use {name}, it will know that you use this site. We don't ask it for your name or email, but the people who run this site and {name} could work out which account is yours.") }</Text>
    }
}

#[component]
pub fn SignIn() -> Html {
    let session = use_session();
    let door = use_door();
    let token = use_state(String::new);

    let sso = session.info.single_sign_on.clone();

    if session.info.setup_required {
        let with_sso = Entry::Sso(StartSingleSignOn {
            create: Some(StartRegistration {
                setup_token: Some(token.trim().to_owned()),
                ..Default::default()
            }),
        });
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
                        <Cluster>
                            <Button kind={ButtonKind::Submit} variant={ButtonVariant::Primary} icon={icons::USER_PLUS} loading={matches!(door.trying, Some(Entry::Create(_)))} disabled={token.trim().is_empty() || matches!(door.trying, Some(Entry::Sso(_)))}>{ "Create my account" }</Button>
                            if let Some(sso) = &sso {
                                if !token.trim().is_empty() {
                                    <SsoButton door={door.clone()} entry={with_sso}>{ format!("Create it with {}", sso.name) }</SsoButton>
                                }
                            }
                        </Cluster>
                        <Text size={TextSize::Sm} color={TextColor::Muted}>{ "There's no password. Your device will ask for your face, fingerprint or PIN." }</Text>
                    </Stack></form>
                </Card>
            </Page>
        };
    }

    let new_here = match () {
        () if session.info.is_open() => html! {
            <Card title="New here?" level={2}>
                <Stack>
                    <Text>{ "Make an account in a few seconds. We won't ask for your name or email." }</Text>
                    <JoinButtons door={door.clone()} start={StartRegistration::default()} allowed={Callback::from(|sign_ups| sign_ups == SignUps::Open)} />
                </Stack>
            </Card>
        },
        () if session.info.accepts_invites() => html! {
            <Text size={TextSize::Sm} color={TextColor::Muted}>{ "New here? You need an invite link from the person who runs this site." }</Text>
        },
        () => Html::default(),
    };
    html! {
        <Page title="Sign in" narrow=true>
            <PageHeader title="Sign in to Escrow" subtitle={if sso.is_some() { "There's no password to remember." } else { "There's no password, and we don't ask who you are." }} />
            <ProblemAlert problem={door.problem.clone()} />
            <Card>
                <Stack>
                    <Cluster><Button variant={ButtonVariant::Primary} size={Size::Large} icon={icons::FINGERPRINT_PATTERN} loading={door.trying == Some(Entry::SignIn)} disabled={matches!(door.trying, Some(Entry::Create(_) | Entry::Sso(_)))}
                        on_click={door.enter.reform(|_: MouseEvent| Entry::SignIn)}>{ "Sign in with face, fingerprint or PIN" }</Button></Cluster>
                    if let Some(sso) = &sso {
                        <Cluster><SsoButton door={door.clone()} size={Size::Large} entry={Entry::Sso(StartSingleSignOn::default())}>{ format!("Sign in with {}", sso.name) }</SsoButton></Cluster>
                    }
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
        <Text size={TextSize::Sm} color={TextColor::Muted}>{ "There's no password. Your device will ask for your face, fingerprint or PIN, and that's how you get in. Afterwards, add a second device so you can't get locked out." }</Text>
    }
}
