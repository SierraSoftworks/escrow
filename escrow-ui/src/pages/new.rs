use std::rc::Rc;

use escrow_api::{
    Custody, Escrow, MAX_LABEL_CHARS, Me, NewEscrow, OriginalKind, Problem, ProblemCode, SignUps,
    StartRegistration,
};
use escrow_proof::Salt;
use jiff::Timestamp;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::use_navigator;
use yewi::prelude::*;

use crate::api::{self, problem};
use crate::app::{Route, use_session};
use crate::browser::{date, describe_size, window};
use crate::components::{
    Page, ProblemAlert, Seal, SealSize, Shared, Technical, Width, field_error, six_words,
};
use crate::explain::Guessing;
use crate::keep::{Keep, KeepInput};
use crate::original::{Draft, OriginalInput, Proving, use_proof};
use crate::pages::sealed::Sealed;
use crate::pages::sign_in::{DoorButton, Entry, use_door};
use crate::passkey;

/// Text shorter than this is often one of a few possible answers, so it is worth a warning.
const SHORT: usize = 60;

/// Who looks after a seal once it is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keeper {
    /// Nobody but the author, so the server is never told about it.
    Author,
    /// The author's account.
    Escrow,
}

/// Everything about a seal that its author chooses, apart from what is in it.
#[derive(Debug, Clone, PartialEq)]
struct Choices {
    keeper: Keeper,
    /// What they said, if they said anything. Otherwise it depends on the keeper.
    prevent: Option<bool>,
    /// Whether Escrow keeps the original too.
    store: bool,
    keep: Keep,
}

impl Choices {
    /// Someone without an account has a key to look after if guessing is prevented, so that is only
    /// for those who ask. With one, Escrow looks after the key and it costs nothing.
    fn prevents_guessing(&self) -> bool {
        self.prevent.unwrap_or(self.keeper == Keeper::Escrow)
    }

    fn custody(&self) -> Custody {
        match self.keeper {
            Keeper::Author => Custody::None,
            Keeper::Escrow if self.store => Custody::Held,
            Keeper::Escrow if self.prevents_guessing() => Custody::Salt,
            // There is no salt to keep.
            Keeper::Escrow => Custody::None,
        }
    }

    /// What the author will have to do later, which is what these choices are really about.
    fn later(&self, until: Option<Timestamp>) -> String {
        let prevent = self.prevents_guessing();
        let gone = until.map_or_else(String::new, |until| {
            format!(" Escrow deletes its copy after {}.", date(until))
        });
        match (self.keeper, self.store) {
            (Keeper::Author, _) if prevent => {
                "Send people the original and your key. You get the key next. Keep both safe, because Escrow has neither.".into()
            }
            (Keeper::Author, _) => {
                "Send people the original. Keep an exact copy, because Escrow doesn't have one.".into()
            }
            (Keeper::Escrow, true) => {
                format!("Press one button, and everyone with your link can see the original.{gone}")
            }
            (Keeper::Escrow, false) if prevent => {
                "Press one button here, and send people the original. Keep an exact copy, because Escrow only has the key.".into()
            }
            (Keeper::Escrow, false) => {
                "Send people the original. Keep an exact copy, because Escrow doesn't have one.".into()
            }
        }
    }
}

#[component]
pub fn New() -> Html {
    let session = use_session();
    let navigator = use_navigator().expect("pages are always inside a router");
    let signed_in = session.me.is_some();
    let draft = use_state(Draft::default);
    let label = use_state(AttrValue::default);
    let choices = {
        let info = session.info.clone();
        // Signing in somewhere else doesn't change where this goes.
        use_state(|| Choices {
            keeper: if signed_in {
                Keeper::Escrow
            } else {
                Keeper::Author
            },
            prevent: None,
            store: true,
            keep: Keep::Days(info.default_keep_days()),
        })
    };
    // Made when the page opens, so that the seal on it is the one they will get.
    let random = use_state(|| Salt::generate().ok());
    let prevent = choices.prevents_guessing();
    let salt = if prevent {
        (*random).clone()
    } else {
        Some(Salt::NONE)
    };
    let busy = use_state(|| false);
    let failed = use_state(|| None::<Problem>);
    let tried = use_state(|| false);
    let explaining = use_state(|| false);
    let proving = use_proof(&draft, salt.as_ref());
    use_sign_in_elsewhere(!signed_in, session.set_me.clone());

    let managed = choices.keeper == Keeper::Escrow;
    let held = choices.custody() == Custody::Held;
    let limit = describe_size(session.info.max_content);
    let too_large = held && draft.size() > session.info.max_content;
    let missing_title = managed && label.trim().is_empty();
    let long_title = managed && label.trim().chars().count() > MAX_LABEL_CHARS;
    let expires_at = choices.keep.expires_at(&session.info);

    let choose = |change: Rc<dyn Fn(&mut Choices)>| {
        let (choices, failed) = (choices.clone(), failed.clone());
        move || {
            let mut next = (*choices).clone();
            change(&mut next);
            choices.set(next);
            // What went wrong may have been about what they just changed.
            failed.set(None);
        }
    };

    let seal = {
        let (draft, label, salt) = (draft.clone(), label.clone(), salt.clone());
        let (busy, failed, tried) = (busy.clone(), failed.clone(), tried.clone());
        let (set_sealed, info) = (session.set_sealed.clone(), session.info.clone());
        let choices = (*choices).clone();
        let blocked = draft.is_empty()
            || missing_title
            || long_title
            || too_large
            || managed && (!signed_in || expires_at.is_none());
        Callback::from(move |_: MouseEvent| {
            tried.set(true);
            if blocked || *busy {
                return;
            }
            let (draft, label) = ((*draft).clone(), label.trim().to_owned());
            let (salt, custody) = (salt.clone(), choices.custody());
            // Time has passed since the page was drawn.
            let expires_at = choices.keep.expires_at(&info);
            let (busy, failed) = (busy.clone(), failed.clone());
            let (set_sealed, navigator) = (set_sealed.clone(), navigator.clone());
            busy.set(true);
            failed.set(None);
            spawn_local(async move {
                let sealed = if managed {
                    submit(&draft, &label, custody, expires_at, salt).await
                } else {
                    seal_here(&draft, salt).await
                };
                match sealed {
                    Ok(sealed) => {
                        set_sealed.emit(Some(Shared::new(sealed)));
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
            "This is {}, and Escrow can keep up to {limit}. You can still seal it if you turn off “Keep the original here too”.",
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
    let easy_to_guess = !prevent
        && draft
            .typed()
            .map(|text| text.trim().chars().count())
            .is_some_and(|count| count > 0 && count < SHORT);

    let on_keeper = {
        let choose = &choose;
        let [author, escrow] = [Keeper::Author, Keeper::Escrow]
            .map(|keeper| choose(Rc::new(move |choices| choices.keeper = keeper)));
        move |value: AttrValue| {
            if value == "escrow" {
                escrow();
            } else {
                author();
            }
        }
    };
    let set_prevent = |on: bool| choose(Rc::new(move |choices| choices.prevent = Some(on)));
    let on_prevent = {
        let (on, off) = (set_prevent(true), set_prevent(false));
        move |prevent: bool| if prevent { on() } else { off() }
    };
    let prevent_it = set_prevent(true);
    let on_store = {
        let [on, off] =
            [true, false].map(|store| choose(Rc::new(move |choices| choices.store = store)));
        move |store: bool| if store { on() } else { off() }
    };
    let on_keep = {
        let choices = choices.clone();
        move |keep: Keep| {
            choices.set(Choices {
                keep,
                ..(*choices).clone()
            });
        }
    };
    let explain = |open: bool| {
        let explaining = explaining.clone();
        move || explaining.set(open)
    };
    let show_guessing = explain(true);
    let hide_guessing = explain(false);

    let guessing = html! {
        <div class="option">
            <ToggleSwitch checked={prevent} on_change={on_prevent} description={match (prevent, managed) {
                (true, true) => "Nobody can test a guess until you open the seal. Escrow looks after the key.",
                (true, false) => "Nobody can test a guess. You get a key to keep, and people need it to check the original.",
                (false, _) => "Anyone who guesses what you sealed can find out that they're right, even before you show it.",
            }}>{ "Prevent guessing" }</ToggleSwitch>
            <div class="option__more"><Button variant={ButtonVariant::Subtle} size={Size::Small} icon={icons::DICES} on_click={move |_: MouseEvent| show_guessing()}>{ "See how guessing works" }</Button></div>
            if easy_to_guess {
                <Alert tone={Tone::Warn} title="Could someone guess this?" actions={html! {
                    <Button size={Size::Small} on_click={move |_: MouseEvent| prevent_it()}>{ "Prevent guessing" }</Button>
                }}>
                    { "It's short. If there are only a few likely answers, such as a name or a score, someone could try them all." }
                </Alert>
            }
        </div>
    };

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
                    <Button variant={ButtonVariant::Primary} size={Size::Large} icon={icons::STAMP} loading={*busy} disabled={salt.is_none()} on_click={seal}>{ "Seal it" }</Button>
                </div>
            }}>
                <Stack gap={Space::Lg}>
                    <OriginalInput draft={(*draft).clone()} text_label="What do you want to seal?" file_label="What do you want to seal?" kinds={["Write text", "Choose a file"]} error={original_error}
                        hint={if held { "People with your link can't see it until you open the seal." } else { "It never leaves this device." }}
                        file_hint={if held { format!("Photos, documents, anything up to {limit}.") } else { "Photos, documents, anything.".to_owned() }}
                        on_change={let draft = draft.clone(); move |next| draft.set(next)} />
                    <Field label="Who looks after it?" group=true>
                        <RadioGroup orientation={Orientation::Horizontal} class="keepers" value={if managed { "escrow" } else { "me" }} on_change={on_keeper}>
                            <RadioCard value="me" description="Anonymous. There's no account, and Escrow keeps nothing.">{ "I will" }</RadioCard>
                            <RadioCard value="escrow" description={if signed_in { "It stays in your account, ready for you to open." } else { "You need an account. It stays there, ready for you to open." }}>{ "Escrow will" }</RadioCard>
                        </RadioGroup>
                    </Field>
                    if managed && !signed_in {
                        <SignInHere reminded={*tried} />
                    } else {
                        if managed {
                            <Field label="Title" hint="Not secret. Everyone with your link sees this." error={field_error(&title_error)}>
                                <TextInput value={(*label).clone()} on_input={let label = label.clone(); move |text: String| label.set(text.into())} />
                            </Field>
                        }
                        <div class="options">
                            { guessing }
                            if managed {
                                <div class="option">
                                    <ToggleSwitch checked={choices.store} on_change={on_store} description={if choices.store {
                                        "It's locked away until you open the seal. Then everyone with your link can see it."
                                    } else {
                                        "It never leaves this device. You'll have to send it to people yourself."
                                    }}>{ "Keep the original here too" }</ToggleSwitch>
                                </div>
                                <div class="option">
                                    <KeepInput info={session.info.clone()} keep={choices.keep.clone()} on_change={on_keep}
                                        hint={if choices.prevents_guessing() {
                                            "Then Escrow deletes everything it has. Your link only works after that with the original and a key, which you can save next. You can change this later."
                                        } else {
                                            "Then Escrow deletes everything it has. Your link still works after that, for anyone who has the original. You can change this later."
                                        }} />
                                </div>
                            }
                        </div>
                        <div class="later" aria-live="polite">
                            <Icon icon={icons::LOCK_OPEN} />
                            <p><b>{ "To show it later: " }</b>{ choices.later(expires_at) }</p>
                        </div>
                    }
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
                        <Alert tone={Tone::Danger}>{ "Your browser couldn't make a random number, so guessing can't be prevented here. Try another browser." }</Alert>
                    }
                </Stack>
            </Card>
            <Technical {proof} salt={salt.map(|salt| AttrValue::from(salt.expose_hex().to_string()))} />
            <Dialog open={*explaining} title="Why prevent guessing?" on_close={move |()| hide_guessing()}>
                <Guessing />
            </Dialog>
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
    /// They tried to seal it without signing in.
    reminded: bool,
}

/// Ways to sign in that don't lose what somebody has written.
#[component]
fn SignInHere(props: &SignInHereProps) -> Html {
    let info = use_session().info;
    let door = use_door();
    html! {
        <div class="sign-in-here">
            <p><b>{ "Sign in to let Escrow look after it." }</b>{ " What you've written stays here." }</p>
            if props.reminded && door.problem.is_none() {
                <Alert tone={Tone::Warn}>{ "Sign in first, or choose “I will” to seal it without an account." }</Alert>
            }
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

fn no_salt() -> Problem {
    problem("Your browser couldn't make a random number, so this can't be sealed.")
}

/// Seals it without telling anybody.
async fn seal_here(draft: &Draft, salt: Option<Salt>) -> api::Result<Sealed> {
    let salt = salt.ok_or_else(no_salt)?;
    Ok(Sealed {
        proof: draft.prove(&salt).await?,
        at_risk: !salt.is_none(),
        salt: Some(salt),
        name: draft.name(),
        record: None,
    })
}

/// Seals it with the server, trying again with another salt if its six words are already in use.
async fn submit(
    draft: &Draft,
    label: &str,
    custody: Custody,
    expires_at: Option<Timestamp>,
    salt: Option<Salt>,
) -> api::Result<Sealed> {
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
    let sealed = |escrow: Escrow, salt: Salt| Sealed {
        proof: escrow.proof,
        salt: Some(salt),
        name: draft.name(),
        record: Some(escrow),
        at_risk: false,
    };
    for _ in 0..3 {
        let proof = draft.prove(&salt).await?;
        let new = NewEscrow {
            proof,
            label: label.to_owned(),
            custody,
            guessable,
            expires_at,
            salt: (custody != Custody::None && !guessable).then(|| salt.clone()),
            original: original.is_some().then(|| draft.describe()),
        };
        match api::seal(&new, original.as_ref()).await {
            Ok(escrow) if escrow.proof == proof => return Ok(sealed(escrow, salt)),
            Ok(_) => return Err(problem("The server answered about a different seal.")),
            Err(err) if err.code == ProblemCode::WordsTaken && !guessable => {
                salt = Salt::generate().map_err(|_| no_salt())?;
            }
            // The last attempt may have worked although its answer never arrived.
            Err(err) if err.code == ProblemCode::AlreadySealed => {
                let escrow = api::escrow(proof).await?;
                return match (guessable, escrow.mine) {
                    // It could be from long ago, so don't call it new.
                    (true, true) => Err(problem(
                        "You've already sealed exactly this. You'll find it in My seals.",
                    )),
                    (true, false) => Err(problem(
                        "Someone else has already sealed exactly this here. Turn on “Prevent guessing” to make yours different.",
                    )),
                    // Only this page knows the salt, so it can't be anybody else's.
                    (false, true) => Ok(sealed(escrow, salt)),
                    (false, false) => Err(err),
                };
            }
            Err(err) => return Err(err),
        }
    }
    Err(problem(
        "We couldn't find six words for it. Please try again.",
    ))
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    fn choices(keeper: Keeper, prevent: Option<bool>, store: bool) -> Choices {
        Choices {
            keeper,
            prevent,
            store,
            keep: Keep::Days(90),
        }
    }

    #[rstest]
    #[case(Keeper::Author, None, false)]
    #[case(Keeper::Author, Some(true), true)]
    #[case(Keeper::Escrow, None, true)]
    #[case(Keeper::Escrow, Some(false), false)]
    fn guessing_is_prevented_by_default_only_where_it_costs_nothing(
        #[case] keeper: Keeper,
        #[case] prevent: Option<bool>,
        #[case] expected: bool,
    ) {
        assert_eq!(choices(keeper, prevent, true).prevents_guessing(), expected);
    }

    #[rstest]
    #[case(Keeper::Author, true, true, Custody::None)]
    #[case(Keeper::Escrow, true, true, Custody::Held)]
    #[case(Keeper::Escrow, false, true, Custody::Held)]
    #[case(Keeper::Escrow, true, false, Custody::Salt)]
    #[case(Keeper::Escrow, false, false, Custody::None)]
    fn escrow_keeps_no_more_than_it_was_asked_to(
        #[case] keeper: Keeper,
        #[case] prevent: bool,
        #[case] store: bool,
        #[case] expected: Custody,
    ) {
        assert_eq!(choices(keeper, Some(prevent), store).custody(), expected);
    }
}
