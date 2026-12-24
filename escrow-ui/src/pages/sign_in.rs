use escrow_api::{Problem, ProblemCode, SignUps, StartRegistration, StartSingleSignOn};
use escrow_proof::{Salt, prove};
use gloo_timers::future::TimeoutFuture;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::Redirect;
use yewi::prelude::*;

use crate::app::{Route, use_session};
use crate::components::{Page, ProblemAlert, Seal, SealSize, field_error, muted, small};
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
pub struct DoorButtonProps {
    pub door: Door,
    pub entry: Entry,
    pub icon: IconData,
    #[prop_or_default]
    pub variant: ButtonVariant,
    /// Fills the width that there is.
    #[prop_or(true)]
    pub block: bool,
    pub children: Html,
}

/// One way in, which waits while another is being tried.
#[component]
pub fn DoorButton(props: &DoorButtonProps) -> Html {
    let (door, entry) = (&props.door, props.entry.clone());
    let trying = door.trying.as_ref();
    html! {
        <Button class={classes!(props.block.then_some("block"))} size={Size::Large} variant={props.variant} icon={props.icon}
            loading={trying == Some(&entry)} disabled={trying.is_some_and(|other| *other != entry)}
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
    html! {
        <>
            <Stack>
                if passkey {
                    <DoorButton door={door.clone()} entry={Entry::Create(start.clone())} icon={icons::USER_PLUS} variant={ButtonVariant::Primary}>{ "Create my account" }</DoorButton>
                }
                if let Some(sso) = &sso {
                    <DoorButton door={door.clone()} entry={Entry::Sso(StartSingleSignOn { create: Some(start) })} icon={icons::LOG_IN}>{ format!("Create it with {}", sso.name) }</DoorButton>
                }
                if passkey { { small("Your device will ask for your face, fingerprint or PIN. That's how you get in.") } }
            </Stack>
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
        <Panel title={format!("What {name} can see")} collapsible=true collapsed=true fill={PanelFill::Plain}>
            { format!("{name} will know that you use this site. We don't ask it for your name or email, but the people who run this site and {name} could work out which account is yours.") }
        </Panel>
    }
}

/// What to expect, for the side of a card where people sign in or join.
pub fn promise() -> Html {
    let example = prove(&Salt::from_bytes([3; 32]), b"Seal it now, show it later");
    let line = |icon: IconData, text: &'static str| html! { <li><Icon {icon} /><span>{ text }</span></li> };
    html! {
        <>
            <Seal proof={example} size={SealSize::Large} />
            <Heading level={HeadingLevel::H2} size={TextSize::Xxl}>{ "Seal it now, show it later" }</Heading>
            <ul class="lines">
                { line(icons::KEY_ROUND, "No password to remember") }
                { line(icons::EYE_OFF, "We don't ask for your name or email") }
                { line(icons::SMARTPHONE, "Add a second device later, so you can't get locked out") }
            </ul>
        </>
    }
}

/// The title of a card where people sign in or join.
pub fn card_title(text: impl Into<AttrValue>) -> Html {
    html! { <Heading level={HeadingLevel::H1} size={TextSize::Xxxl}>{ text.into() }</Heading> }
}

#[component]
pub fn SignIn() -> Html {
    let session = use_session();
    let door = use_door();
    let new_here = use_state(|| false);

    if session.info.setup_required {
        return html! { <SetUp /> };
    }
    let sso = session.info.single_sign_on.clone();
    let open = session.info.is_open();
    let switch = {
        let new_here = new_here.clone();
        Callback::from(move |value: AttrValue| new_here.set(value == "new"))
    };
    html! {
        <Page title="Sign in">
            <HeroCard class="door-card" aside={promise()}>
                { card_title("Welcome") }
                if open {
                    <SegmentedControl value={if *new_here { "new" } else { "in" }} on_change={switch} block=true label="Sign in or create an account">
                        <Segment value="in">{ "Sign in" }</Segment>
                        <Segment value="new">{ "Create an account" }</Segment>
                    </SegmentedControl>
                }
                <ProblemAlert problem={door.problem.clone()} />
                if open && *new_here {
                    <JoinButtons door={door.clone()} start={StartRegistration::default()} allowed={Callback::from(|sign_ups| sign_ups == SignUps::Open)} />
                } else {
                    <Stack>
                        <DoorButton door={door.clone()} entry={Entry::SignIn} icon={icons::FINGERPRINT_PATTERN} variant={ButtonVariant::Primary}>{ "Use face, fingerprint or PIN" }</DoorButton>
                        if let Some(sso) = &sso {
                            <DoorButton door={door.clone()} entry={Entry::Sso(StartSingleSignOn::default())} icon={icons::LOG_IN}>{ format!("Use {}", sso.name) }</DoorButton>
                        }
                    </Stack>
                    if let Some(sso) = sso { <AboutSso name={sso.name} /> }
                    if !open && session.info.accepts_invites() {
                        { small("New here? You need an invite link from the person who runs this site.") }
                    }
                    if !open && !session.info.accepts_invites() {
                        { small("New here? This site isn't accepting new accounts.") }
                    }
                }
                { small(if session.info.anonymous_seals { "You don't need an account to seal something, open a link or check something." } else { "You don't need an account to open a link or check something." }) }
            </HeroCard>
        </Page>
    }
}

/// Makes the first account, for whoever can read the server's files.
#[component]
fn SetUp() -> Html {
    let session = use_session();
    let door = use_door();
    let token = use_state(String::new);
    let missing = use_state(|| false);

    let code = token.trim().to_owned();
    let start = StartRegistration {
        setup_token: Some(code.clone()),
        ..Default::default()
    };
    // Whichever way they choose, it needs the code first.
    let checked = Door {
        enter: {
            let (enter, missing) = (door.enter.clone(), missing.clone());
            Callback::from(move |entry| {
                missing.set(code.is_empty());
                if !code.is_empty() {
                    enter.emit(entry);
                }
            })
        },
        ..door.clone()
    };
    let on_submit = {
        let (enter, start) = (checked.enter.clone(), start.clone());
        Callback::from(move |event: SubmitEvent| {
            event.prevent_default();
            enter.emit(Entry::Create(start.clone()));
        })
    };
    // Only the code can be wrong in a way that they can put right.
    let wrong = door
        .problem
        .as_ref()
        .filter(|problem| problem.code == ProblemCode::Forbidden);
    let error = match wrong {
        _ if *missing => "Type the setup code first.",
        Some(problem) => &problem.message,
        None => "",
    };
    html! {
        <Page title="Set up">
            <HeroCard class="door-card" aside={promise()}>
                { card_title("Set up Escrow") }
                { muted("You're the first one here. Your account will be in charge of this site.") }
                if wrong.is_none() { <ProblemAlert problem={door.problem.clone()} /> }
                <form onsubmit={on_submit}>
                    <Field label="Setup code" hint="It's in the file called “setup-token” in the server's data folder." error={field_error(error)}>
                        <TextInput size={Size::Large} mono=true autocomplete="off" value={(*token).clone()} on_input={let token = token.clone(); move |text| token.set(text)} />
                    </Field>
                </form>
                <Stack>
                    <DoorButton door={checked.clone()} entry={Entry::Create(start.clone())} icon={icons::USER_PLUS} variant={ButtonVariant::Primary}>{ "Create my account" }</DoorButton>
                    if let Some(sso) = &session.info.single_sign_on {
                        <DoorButton door={checked} entry={Entry::Sso(StartSingleSignOn { create: Some(start) })} icon={icons::LOG_IN}>{ format!("Create it with {}", sso.name) }</DoorButton>
                    }
                    { small("Your device will ask for your face, fingerprint or PIN. That's how you get in.") }
                </Stack>
            </HeroCard>
        </Page>
    }
}
