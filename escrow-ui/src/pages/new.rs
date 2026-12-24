use escrow_api::{
    Custody, Escrow, MAX_LABEL_CHARS, Me, NewEscrow, OriginalKind, Problem, ProblemCode, SignUps,
    StartRegistration,
};
use escrow_proof::{Proof, Salt};
use jiff::Timestamp;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::{Redirect, use_navigator};
use yewi::prelude::*;

use crate::api::{self, problem};
use crate::app::{Route, use_session};
use crate::browser::{date_time, describe_size, picture, save_blob, window};
use crate::components::{
    Page, ProblemAlert, Seal, SealSize, Shared, Technical, Width, field_error, message,
    save_key_file, short_link, six_words, small,
};
use crate::original::{Draft, OriginalInput, Proving, use_proof};
use crate::pages::sign_in::{Door, DoorButton, Entry, use_door};
use crate::passkey;

/// A seal that was made a moment ago. The salt is here only until the page is closed.
pub struct Sealed {
    pub proof: Proof,
    pub salt: Salt,
    pub custody: Custody,
    pub name: Option<String>,
    pub label: String,
    pub created_at: Timestamp,
    /// Belongs to no account, so nobody can open it here.
    pub anonymous: bool,
    /// Made without a salt, so there is no key to look after.
    pub guessable: bool,
    /// The key file is the only copy of the salt, and they haven't said that they have it.
    pub at_risk: bool,
}

#[component]
pub fn New() -> Html {
    let session = use_session();
    let navigator = use_navigator().expect("pages are always inside a router");
    let draft = use_state(Draft::default);
    let label = use_state(AttrValue::default);
    // Without an account, there is nobody that Escrow could keep it for.
    let anonymous = session.me.is_none();
    // Signing in somewhere else doesn't change where this goes.
    let chosen = use_state(|| {
        if anonymous {
            Custody::None
        } else {
            Custody::Held
        }
    });
    let prevent = use_state(|| true);
    // Made when the page opens, so that the seal on it is the one they will get.
    let random = use_state(|| Salt::generate().ok());
    let guessable = !*prevent;
    let salt = if guessable {
        Some(Salt::NONE)
    } else {
        (*random).clone()
    };
    let busy = use_state(|| false);
    let failed = use_state(|| None::<Problem>);
    let tried = use_state(|| false);
    let proving = use_proof(&draft, salt.as_ref());
    use_sign_in_elsewhere(anonymous, session.set_me.clone());

    let custody = match *chosen {
        _ if anonymous => Custody::None,
        // There is no salt to keep.
        Custody::Salt if guessable => Custody::None,
        chosen => chosen,
    };
    let held = custody == Custody::Held;
    let limit = describe_size(session.info.max_content);
    let too_large = held && draft.size() > session.info.max_content;
    let missing_title = label.trim().is_empty();
    let long_title = label.trim().chars().count() > MAX_LABEL_CHARS;

    let seal = {
        let (draft, label, salt) = (draft.clone(), label.clone(), salt.clone());
        let (busy, failed, tried) = (busy.clone(), failed.clone(), tried.clone());
        let set_sealed = session.set_sealed.clone();
        let blocked = draft.is_empty() || missing_title || long_title || too_large;
        Callback::from(move |()| {
            tried.set(true);
            if blocked || *busy {
                return;
            }
            let (draft, salt, label) = ((*draft).clone(), salt.clone(), label.trim().to_owned());
            let (busy, failed) = (busy.clone(), failed.clone());
            let (set_sealed, navigator) = (set_sealed.clone(), navigator.clone());
            busy.set(true);
            failed.set(None);
            spawn_local(async move {
                match submit(&draft, &label, custody, anonymous, salt).await {
                    Ok((escrow, used)) => {
                        let at_risk = custody == Custody::None && !guessable;
                        if at_risk {
                            save_key_file(escrow.proof, &used, draft.name());
                        }
                        set_sealed.emit(Some(Shared::new(Sealed {
                            proof: escrow.proof,
                            salt: used,
                            custody,
                            name: draft.name(),
                            label: escrow.label.clone(),
                            created_at: escrow.created_at,
                            anonymous,
                            guessable,
                            at_risk,
                        })));
                        navigator.push(&Route::Sealed);
                    }
                    Err(err) => {
                        busy.set(false);
                        failed.set(Some(err));
                    }
                }
            });
        })
    };
    let sign_in_again = {
        let (failed, set_me) = (failed.clone(), session.set_me.clone());
        Callback::from(move |_: MouseEvent| {
            let (failed, set_me) = (failed.clone(), set_me.clone());
            spawn_local(async move {
                match passkey::sign_in().await {
                    Ok(me) => {
                        failed.set(None);
                        set_me.emit(Some(me));
                    }
                    Err(err) => failed.set(Some(Problem {
                        code: ProblemCode::SignInRequired,
                        ..err
                    })),
                }
            });
        })
    };

    let title_error = match () {
        () if long_title => format!("Use {MAX_LABEL_CHARS} characters or fewer."),
        () if *tried && missing_title => "Give it a title.".into(),
        () => String::new(),
    };
    let original_error = match (&proving, draft.kind) {
        (Proving::Failed(problem), _) => problem.message.clone(),
        _ if too_large => format!(
            "This is {}, and Escrow can keep up to {limit}. You can still seal it if you keep the original yourself.",
            describe_size(draft.size())
        ),
        (_, OriginalKind::Text) if *tried && draft.is_empty() => {
            "Write what you want to seal.".into()
        }
        (_, OriginalKind::File) if *tried && draft.is_empty() => {
            "Choose the file you want to seal.".into()
        }
        _ => String::new(),
    };
    let sign_in_needed = failed
        .as_ref()
        .is_some_and(|problem| problem.code == ProblemCode::SignInRequired);
    let proof = proving.proof();

    html! {
        <Page title="Seal something" width={Width::Form}>
            <PageHeader title="Seal something" subtitle="Lock in what you know today. Show it later, and anyone can tell it hasn't changed." />
            <Card class="roomy" footer={html! {
                <div class="seal-bar">
                    <Seal {proof} size={SealSize::Row} />
                    <div class="row__text">
                        if let Some(proof) = proof {
                            <b class="title">{ "Your seal" }</b>
                            { six_words(proof) }
                        } else {
                            <b class="title">{ if proving == Proving::Working { "Reading your file…" } else { "Your seal appears here" } }</b>
                            <span class="dim">{ "Change one letter and it looks completely different." }</span>
                        }
                    </div>
                    <Button variant={ButtonVariant::Primary} size={Size::Large} icon={icons::STAMP} loading={*busy} disabled={salt.is_none()} on_click={seal.reform(|_| ())}>{ "Seal it" }</Button>
                </div>
            }}>
                <Stack gap={Space::Lg}>
                    <OriginalInput draft={(*draft).clone()} text_label="Your text" kinds={["Write text", "Choose a file"]} error={original_error}
                        hint={if guessable { "Not shown to anyone until you open the seal, but they could guess it." } else { "Kept secret until you open the seal." }}
                        file_hint={if held { format!("Photos, documents, anything up to {limit}.") } else { "Photos, documents, anything.".to_owned() }}
                        on_change={let draft = draft.clone(); move |next| draft.set(next)} />
                    <Field label="Title" hint="Not secret. People you share with will see this." error={field_error(&title_error)}>
                        <TextInput value={(*label).clone()} on_input={let label = label.clone(); move |text: String| label.set(text.into())} />
                    </Field>
                    <div class="choices">
                        <Choice icon={if held { icons::LOCK } else { icons::SMARTPHONE }} question="Who keeps the original?"
                            title={match custody {
                                Custody::Held => "Escrow keeps the original",
                                Custody::Salt => "You keep the original, and Escrow keeps the key",
                                Custody::None if guessable => "You keep the original",
                                Custody::None => "You keep the original and the key",
                            }}
                            about={match custody {
                                Custody::Held => "It's sent to us and locked away. One button shows it when you're ready.",
                                Custody::Salt => "It never leaves this device. Keep an exact copy.",
                                Custody::None if anonymous && guessable => "It never leaves this device. Sign in if you'd like Escrow to keep it.",
                                Custody::None if anonymous => "They never leave this device. Sign in if you'd like Escrow to keep them.",
                                Custody::None if guessable => "It never leaves this device. Keep an exact copy.",
                                Custody::None => "It never leaves this device. You get a key file to look after.",
                            }}>
                            <RadioGroup label="Who keeps the original?"
                                value={match custody { Custody::Held => "escrow", Custody::Salt => "key", Custody::None => "me" }}
                                on_change={let chosen = chosen.clone(); move |value: AttrValue| chosen.set(match value.as_str() {
                                    "escrow" => Custody::Held,
                                    "key" => Custody::Salt,
                                    _ => Custody::None,
                                })}>
                                <RadioCard value="escrow" disabled={anonymous} description="We lock it away. When you're ready, one button shows it to everyone you shared with.">{ if anonymous { "Escrow keeps it safe (sign in first)" } else { "Escrow keeps it safe (recommended)" } }</RadioCard>
                                if guessable {
                                    <RadioCard value="me" description="It never leaves this device. Keep an exact copy, because nobody can check your seal without it.">{ "I'll keep it myself" }</RadioCard>
                                } else {
                                    <RadioCard value="key" disabled={anonymous} description="The original never leaves this device. Keep an exact copy, because nobody can check your seal without it. There's no key file to look after.">{ if anonymous { "I'll keep it, and Escrow keeps the key (sign in first)" } else { "I'll keep it, and Escrow keeps the key" } }</RadioCard>
                                    <RadioCard value="me" description="Nothing secret leaves this device. You get a key file to look after. If you lose it, nobody can ever open the seal.">{ "I'll keep it and the key" }</RadioCard>
                                }
                            </RadioGroup>
                            if anonymous {
                                <SignInHere on_enter={let chosen = chosen.clone(); move |()| chosen.set(Custody::Held)} />
                            }
                        </Choice>
                        <Choice icon={if guessable { icons::SHIELD_OFF } else { icons::SHIELD_CHECK }} question="Can people test a guess?"
                            title={if guessable { "Guessing isn't prevented" } else { "Guessing is prevented" }}
                            about={if guessable { "Anyone who guesses what it says can find out they're right." } else { "Nobody can test a guess until you open it." }}>
                            <ToggleSwitch checked={*prevent} on_change={let prevent = prevent.clone(); move |on| prevent.set(on)}
                                description={if guessable {
                                    "Anyone who guesses what it says can find out they're right, even before you open it. In return, there's never a key file to look after."
                                } else {
                                    "Nobody can test a guess, such as a score or a name, until you open it. Turn this off for something simple that isn't sensitive."
                                }}>{ "Prevent guessing" }</ToggleSwitch>
                        </Choice>
                    </div>
                    if sign_in_needed {
                        <Alert tone={Tone::Warn} title="You've been signed out" actions={html! {
                            <>
                            <Button on_click={sign_in_again}>{ "Sign in" }</Button>
                            // Going there from here would lose what they have written.
                            if let Some(sso) = &session.info.single_sign_on {
                                <Button href={NavTarget::route(Route::SignIn).external()}>{ format!("Use {} in a new tab", sso.name) }</Button>
                            }
                            </>
                        }}>
                            { "Sign in again, and then seal it. Nothing here has been lost." }
                        </Alert>
                    } else {
                        <ProblemAlert problem={(*failed).clone()} />
                    }
                    if salt.is_none() {
                        <Alert tone={Tone::Danger}>{ "Your browser couldn't make a random number, so nothing can be sealed safely here. Try another browser." }</Alert>
                    }
                </Stack>
            </Card>
            <Technical {proof} salt={salt.map(|salt| AttrValue::from(salt.expose_hex().to_string()))} />
        </Page>
    }
}

/// Notices when somebody who isn't signed in does that in another tab.
#[hook]
fn use_sign_in_elsewhere(signed_out: bool, set_me: Callback<Option<Me>>) {
    use_effect_with(signed_out, move |&signed_out| {
        let look = signed_out.then(|| {
            let look = Closure::<dyn Fn()>::new(move || {
                let set_me = set_me.clone();
                spawn_local(async move {
                    if let Ok(Some(me)) = api::me().await {
                        set_me.emit(Some(me));
                    }
                });
            });
            let _ =
                window().add_event_listener_with_callback("focus", look.as_ref().unchecked_ref());
            look
        });
        move || {
            if let Some(look) = look {
                let _ = window()
                    .remove_event_listener_with_callback("focus", look.as_ref().unchecked_ref());
            }
        }
    });
}

#[derive(Properties, PartialEq)]
struct SignInHereProps {
    /// They want an account, so that Escrow can keep what they are sealing.
    on_enter: Callback<()>,
}

/// Ways to sign in that don't lose what somebody has written.
#[component]
fn SignInHere(props: &SignInHereProps) -> Html {
    let info = use_session().info;
    let door = use_door();
    let door = Door {
        enter: {
            let (enter, on_enter) = (door.enter.clone(), props.on_enter.clone());
            Callback::from(move |entry| {
                on_enter.emit(());
                enter.emit(entry);
            })
        },
        ..door
    };
    html! {
        <div class="sign-in-here">
            <p><b>{ "Want Escrow to look after it?" }</b>{ " Sign in, and what you've written stays here. You can also open the seal with one button." }</p>
            <ProblemAlert problem={door.problem.clone()} />
            <Cluster gap={Space::Sm}>
                <DoorButton door={door.clone()} entry={Entry::SignIn} icon={icons::FINGERPRINT_PATTERN} block=false>{ "Sign in" }</DoorButton>
                if info.sign_ups == SignUps::Open {
                    <DoorButton door={door.clone()} entry={Entry::Create(StartRegistration::default())} icon={icons::USER_PLUS} block=false>{ "Create an account" }</DoorButton>
                }
                // Going there from here would lose what they have written.
                if let Some(sso) = &info.single_sign_on {
                    <Button size={Size::Large} icon={icons::LOG_IN} href={NavTarget::route(Route::SignIn).external()}>{ format!("Use {} in a new tab", sso.name) }</Button>
                }
            </Cluster>
        </div>
    }
}

#[derive(Properties, PartialEq)]
struct ChoiceProps {
    icon: IconData,
    /// What they have chosen, and what it means.
    title: AttrValue,
    about: AttrValue,
    question: AttrValue,
    /// Where they change it.
    children: Html,
}

/// A choice that suits most people as it is, so it is one line until they want to change it.
#[component]
fn Choice(props: &ChoiceProps) -> Html {
    let open = use_state(|| false);
    let toggle = {
        let open = open.clone();
        Callback::from(move |_: MouseEvent| open.set(!*open))
    };
    html! {
        <div class="choice">
            <button type="button" class="choice__line" aria-expanded={open.to_string()} onclick={toggle}>
                <Icon icon={props.icon} />
                if *open {
                    <span class="row__text"><b>{ props.question.clone() }</b></span>
                    <span class="choice__change">{ "Done" }</span>
                } else {
                    <span class="row__text"><b>{ props.title.clone() }</b><span class="dim">{ props.about.clone() }</span></span>
                    <span class="choice__change">{ "Change" }</span>
                }
            </button>
            if *open { <div class="choice__more">{ props.children.clone() }</div> }
        </div>
    }
}

/// Seals it, trying again with another salt if its six words are already in use.
async fn submit(
    draft: &Draft,
    label: &str,
    custody: Custody,
    anonymous: bool,
    salt: Option<Salt>,
) -> api::Result<(Escrow, Salt)> {
    let no_salt =
        || problem("Your browser couldn't make a random number, so this can't be sealed.");
    let mut salt = salt.ok_or_else(no_salt)?;
    let guessable = salt.is_none();
    let original = match custody {
        Custody::Held => Some(
            draft
                .blob()
                .ok_or_else(|| problem("Your browser couldn't prepare the original."))?,
        ),
        _ => None,
    };
    for _ in 0..3 {
        let proof = draft.prove(&salt).await?;
        let new = NewEscrow {
            proof,
            label: label.to_owned(),
            custody,
            guessable,
            anonymous,
            salt: (custody != Custody::None && !guessable).then(|| salt.clone()),
            original: original.is_some().then(|| draft.describe()),
        };
        match api::seal(&new, original.as_ref()).await {
            Ok(escrow) if escrow.proof == proof => return Ok((escrow, salt)),
            Ok(_) => return Err(problem("The server answered about a different seal.")),
            Err(err) if err.code == ProblemCode::WordsTaken && !guessable => {
                salt = Salt::generate().map_err(|_| no_salt())?;
            }
            // The last attempt may have worked although its answer never arrived.
            Err(err) if err.code == ProblemCode::AlreadySealed => {
                let escrow = api::escrow(proof).await?;
                return if guessable && escrow.mine {
                    // It could be from long ago, so don't call it new.
                    Err(problem(
                        "You've already sealed exactly this. You'll find it in My seals.",
                    ))
                } else if escrow.mine || (escrow.anonymous && anonymous && !guessable) {
                    // Only this page knows the salt, so it can't be anybody else's.
                    Ok((escrow, salt))
                } else {
                    Err(err)
                };
            }
            Err(err) => return Err(err),
        }
    }
    Err(problem(
        "We couldn't find six words for it. Please try again.",
    ))
}

/// What to do with a seal once it is made.
#[component]
pub fn SealedPage() -> Html {
    let session = use_session();
    let no_picture = use_state(|| false);
    // They were at the end of a long form, and what matters most here is at the top.
    use_effect_with((), |()| window().scroll_to_with_x_and_y(0.0, 0.0));
    let Some(sealed) = session.sealed.clone() else {
        // The page was reloaded, so what it needs has gone. If they have an account, it is in their list.
        return html! { <Redirect<Route> to={Route::Home} /> };
    };
    let words = sealed.proof.words();

    let save_key = {
        let sealed = sealed.clone();
        Callback::from(move |_: MouseEvent| {
            save_key_file(sealed.proof, &sealed.salt, sealed.name.clone());
        })
    };
    let have_key = {
        let (sealed, set_sealed) = (sealed.clone(), session.set_sealed.clone());
        Callback::from(move |_: MouseEvent| {
            set_sealed.emit(Some(Shared::new(Sealed {
                proof: sealed.proof,
                salt: sealed.salt.clone(),
                custody: sealed.custody,
                name: sealed.name.clone(),
                label: sealed.label.clone(),
                created_at: sealed.created_at,
                anonymous: sealed.anonymous,
                guessable: sealed.guessable,
                at_risk: false,
            })));
        })
    };
    let save_picture = {
        let (proof, no_picture) = (sealed.proof, no_picture.clone());
        Callback::from(move |_: MouseEvent| {
            let no_picture = no_picture.clone();
            spawn_local(async move {
                let saved = picture(proof)
                    .await
                    .is_some_and(|blob| save_blob(&format!("{}.png", proof.words()), &blob));
                no_picture.set(!saved);
            });
        })
    };
    let print = Callback::from(|_: MouseEvent| {
        let _ = window().print();
    });
    let key_name = format!("{words}.escrow-key.json");

    let (spare_title, spare) = match sealed.custody {
        Custody::Held => (
            "Keep a spare key",
            "Optional. With this file and the original, you can prove your seal even if this site is gone.",
        ),
        Custody::Salt => (
            "Keep a spare key",
            "Optional, because Escrow is keeping the key. Look after the original yourself, because we don't have it.",
        ),
        Custody::None => (
            "Keep your key file safe",
            "You need it and the original to open this seal. We don't have a copy of either.",
        ),
    };

    html! {
        <Page title="It's sealed">
            <PageHeader title="It's sealed" subtitle={if sealed.guessable { "Now send it to someone. They can see that you sealed something, but not what, unless they guess." } else { "Now send it to someone. They can see that you sealed something, but not what." }} />
            if sealed.at_risk {
                <Alert tone={Tone::Warn} title="First, make sure you have your key file" actions={html! {
                    <><Button variant={ButtonVariant::Primary} on_click={have_key}>{ "I have it" }</Button><Button icon={icons::DOWNLOAD} on_click={save_key.clone()}>{ "Save it again" }</Button></>
                }}>
                    { format!("It's called “{key_name}” and should be with your other downloads. You need it and the original to open this seal. We don't have a copy of either.") }
                </Alert>
            }
            <div class="pair">
                <Card class="roomy"><div class="centred">
                    <Seal proof={sealed.proof} size={SealSize::Huge} />
                    <div class="words words--large">{ words.spaced() }</div>
                    <div>
                        { small(sealed.label.clone()) }
                        { small(format!("Sealed on {}", date_time(sealed.created_at))) }
                    </div>
                </div></Card>
                <Card title="Send it to someone" level={2} class="roomy"><Stack gap={Space::Lg}>
                    <div class="message">{ "I've sealed something and will show you later. This link proves I haven't changed it: " }<b>{ short_link(words) }</b></div>
                    <Cluster gap={Space::Sm}>
                        <CopyButton size={Size::Large} variant={if sealed.at_risk { ButtonVariant::Default } else { ButtonVariant::Primary }} value={message(words)}>{ "Copy message" }</CopyButton>
                        <CopyButton size={Size::Large} variant={ButtonVariant::Default} value={short_link(words)}>{ "Copy link only" }</CopyButton>
                    </Cluster>
                    <Divider class="no-print">{ "or show it" }</Divider>
                    <div class="qr">
                        <QrCode value={short_link(words)} size={112} label="The link, as a code to scan" />
                        <Stack gap={Space::Sm}>
                            { small("Someone beside you can scan this with their phone.") }
                            <Cluster gap={Space::Sm}>
                                <Button icon={icons::IMAGE} on_click={save_picture}>{ "Save as picture" }</Button>
                                <Button icon={icons::PRINTER} on_click={print}>{ "Print" }</Button>
                            </Cluster>
                        </Stack>
                    </div>
                    if *no_picture {
                        <Alert tone={Tone::Danger}>{ "Your browser couldn't make the picture. A screenshot works just as well." }</Alert>
                    }
                </Stack></Card>
            </div>
            if sealed.anonymous {
                <Alert tone={Tone::Info} title="How to show it later">
                    { if sealed.guessable {
                        "Send people the original, and they can check it here. Keep an exact copy, because we don't have it. Keep the link too, because you weren't signed in and we can't find it for you."
                    } else {
                        "Send people the original and the key file, and they can check them here. Keep the link too, because you weren't signed in and we can't find it for you."
                    } }
                </Alert>
            } else if sealed.guessable && sealed.custody == Custody::None {
                <Alert tone={Tone::Info} title="Keep an exact copy of the original">
                    { "It's all you need to show what you sealed, and we don't have it. Even one changed letter would make it different." }
                </Alert>
            }
            if !sealed.at_risk && !sealed.guessable {
                <Card class="no-print"><div class="between">
                    <div><h2 class="title">{ spare_title }</h2>{ small(spare) }</div>
                    <Button icon={icons::DOWNLOAD} on_click={save_key}>{ "Save key file" }</Button>
                </div></Card>
            }
            <Technical proof={sealed.proof} salt={AttrValue::from(sealed.salt.expose_hex().to_string())} link=true />
        </Page>
    }
}
