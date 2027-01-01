use escrow_api::{Escrow, OriginalKind, ProblemCode};
use escrow_proof::{KeyFile, KeyPhraseError, Proof, Reference, ReferenceError, Salt, WordsError};
use gloo_timers::future::TimeoutFuture;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::use_location;
use yewi::prelude::*;

use crate::api;
use crate::browser::date;
use crate::check::{Verdict, judge};
use crate::components::{
    FileButton, Load, Page, Seal, SealSize, field_error, link_to, muted, six_words, use_load,
};
use crate::original::{Draft, OriginalInput, Proving, read_text, use_proof};

/// Compares something with a seal. It all happens here: the server is only asked for the seal's
/// public record, by its six words.
#[component]
pub fn Check() -> Html {
    let location = use_location();
    let link = use_state(|| {
        let query = location.and_then(|location| location.query::<Vec<(String, String)>>().ok());
        let seal = query.and_then(|query| query.into_iter().find(|(key, _)| key == "seal"));
        AttrValue::from(
            seal.map(|(_, seal)| {
                // Six words are easier to read, and to put right, with spaces.
                if seal.contains('/') {
                    seal
                } else {
                    seal.replace('-', " ")
                }
            })
            .unwrap_or_default(),
        )
    });
    // A key phrase, or the salt itself.
    let key_text = use_state(AttrValue::default);
    let adding_key = use_state(|| false);
    let key_problem = use_state(|| None::<String>);
    // The seal that the salt came with a key file for.
    let key_for = use_state(|| None::<Proof>);
    let draft = use_state(Draft::default);

    let reference = Reference::parse(&link);
    // A record of a standalone seal would be about somebody else's.
    let standalone = Reference::is_standalone(&link);
    let words = (reference.as_ref().ok())
        .filter(|_| !standalone)
        .map(Reference::words);
    let found = use_load(words, |words| async move {
        let Some(words) = words else { return Ok(None) };
        // They are probably still typing.
        TimeoutFuture::new(300).await;
        match api::escrow_by_words(words).await {
            Ok(escrow) => Ok(Some(escrow)),
            Err(err) if err.code == ProblemCode::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    });
    let record: Option<&Escrow> = match &found.state {
        Load::Done(escrow) => (**escrow).as_ref(),
        _ => None,
    };
    let given = match &reference {
        Ok(Reference::Proof(proof)) => Some(*proof),
        _ => None,
    };
    let sealed = given.or(record.map(|record| record.proof));
    // Its own record, and not one of another seal that has the same six words.
    let record = record.filter(|record| Some(record.proof) == sealed);

    let typed = read_key(&key_text);
    let public = record.and_then(|record| match &record.opening {
        Some(opening) => Some(opening.salt.clone()),
        None => record.guessable.then_some(Salt::NONE),
    });
    // Without a record there is no telling whether there is a key, and most such seals have none.
    let assumed = typed.is_none() && public.is_none();
    let salt = match &typed {
        Some(Ok(salt)) => Some(salt.clone()),
        Some(Err(_)) => None,
        None => Some(public.unwrap_or(Salt::NONE)),
    };
    let made = use_proof(&draft, salt.as_ref());

    // A key file is only for one seal, so it goes when they move on to another.
    {
        let (key_text, key_for) = (key_text.clone(), key_for.clone());
        let key_problem = key_problem.clone();
        use_effect_with(sealed, move |sealed| {
            let Some(sealed) = sealed else { return };
            if key_problem.is_some() {
                key_problem.set(None);
            }
            if key_for.is_some_and(|key| key != *sealed) {
                key_text.set(AttrValue::default());
                key_for.set(None);
            }
        });
    }

    let on_key = {
        let (link, key_text) = (link.clone(), key_text.clone());
        let (key_problem, key_for) = (key_problem.clone(), key_for.clone());
        Callback::from(move |files: Vec<SelectedFile>| {
            let Some(file) = files.into_iter().next() else {
                return;
            };
            let (link, key_text) = (link.clone(), key_text.clone());
            let (key_problem, key_for) = (key_problem.clone(), key_for.clone());
            spawn_local(async move {
                let key = read_key_file(&file).await;
                match key {
                    // Taking this one's seal instead would answer a question they didn't ask.
                    Ok(key) if sealed.is_some_and(|sealed| sealed != key.proof) => {
                        key_problem.set(Some(format!(
                            "This key file is for another seal: {}. Ask for the one that goes with this seal.",
                            key.proof.words().spaced()
                        )));
                    }
                    Ok(key) => {
                        if sealed.is_none() {
                            link.set(link_to(&key.proof).into());
                        }
                        key_for.set(Some(key.proof));
                        key_text.set(key.salt.expose_phrase().to_string().into());
                        key_problem.set(None);
                    }
                    Err(problem) => key_problem.set(Some(problem)),
                }
            });
        })
    };

    let on_key_text = {
        let (key_text, key_for) = (key_text.clone(), key_for.clone());
        let key_problem = key_problem.clone();
        Callback::from(move |text: String| {
            key_text.set(text.into());
            key_for.set(None);
            key_problem.set(None);
        })
    };

    let verdict = match (&sealed, &salt, &made) {
        (Some(sealed), Some(salt), Proving::Done(made)) => {
            Some(judge(sealed, salt, made, draft.typed()))
        }
        _ => None,
    };
    let same = matches!(verdict, Some(Verdict::Same | Verdict::Near(_)));
    let looking = matches!(found.state, Load::Loading) && (sealed.is_none() || assumed);
    // Only the record can say for certain that there is a key.
    let needs_key = record.is_some() && !looking && assumed && !same;
    // Escrow had its key as well, as far as the link says, unless it was sealed without one.
    let key_gone = sealed.is_some()
        && record.is_none()
        && !standalone
        && !looking
        && assumed
        && matches!(verdict, Some(Verdict::Different));
    // Without the salt that it was sealed with, the picture would be of something else.
    let given = match verdict {
        _ if looking => None,
        // It is the same once the spacing is put right.
        Some(Verdict::Near(_)) => sealed,
        _ if needs_key || key_gone => None,
        _ => made.proof(),
    };
    let add_key = {
        let adding_key = adding_key.clone();
        Callback::from(move |_: MouseEvent| adding_key.set(true))
    };
    let key_button = |text: &'static str, variant: ButtonVariant| {
        html! { <Button icon={icons::KEY_ROUND} {variant} on_click={add_key.clone()}>{ text }</Button> }
    };
    let show_key = *adding_key || !key_text.is_empty();
    // The button goes once the place for a key is there.
    let ask_for_key = || {
        if show_key {
            Html::default()
        } else {
            key_button("Add the key", ButtonVariant::Default)
        }
    };
    let wrong_key = match &typed {
        // They are probably still typing.
        Some(Err(KeyPhraseError::WrongCount(_))) | Some(Ok(_)) | None => String::new(),
        Some(Err(err)) => err.to_string(),
    };

    let answer = match (&reference, &found.state, sealed) {
        (Err(ReferenceError::Empty), ..) => Answer::waiting(
            "Start with the seal",
            "Paste the link you were sent, or type its six words.",
        ),
        (Err(ReferenceError::Words(WordsError::WrongCount(count))), ..) => Answer::waiting(
            "Keep going",
            format!(
                "A seal has six words, and there {} so far.",
                counted(*count)
            ),
        ),
        (Err(err), ..) => Answer::warning("We can't read that", err.to_string()),
        (Ok(_), Load::Failed(problem), None) => Answer {
            action: html! { <Button on_click={found.reload.reform(|_| ())}>{ "Try again" }</Button> },
            ..Answer::warning("We couldn't look for that seal", problem.message.clone())
        },
        _ if looking => Answer::waiting("Looking for the seal", "This only takes a moment."),
        // Six words are too few to rule out a forgery, so this is less than a yes.
        (Ok(reference), _, None)
            if made
                .proof()
                .is_some_and(|made| made.words() == reference.words()) =>
        {
            Answer {
                class: "is-info",
                icon: icons::CHECK,
                ..Answer::waiting(
                    "The six words match",
                    "What you were given makes the same picture and words. To be certain, paste the whole link if you have it.",
                )
            }
        }
        (Ok(_), _, None) => Answer::warning(
            "We can't find that seal",
            "Check the six words. Not every seal has a record here, so paste the whole link if you have it.",
        ),
        (Ok(_), _, Some(_)) => match (&verdict, &made) {
            _ if let Some(Err(err)) = &typed => match err {
                KeyPhraseError::WrongCount(count) if *count > Salt::PHRASE_WORDS => {
                    Answer::warning(
                        "That's too many words for a key",
                        format!(
                            "A key phrase has {} words, and there {}.",
                            Salt::PHRASE_WORDS,
                            counted(*count)
                        ),
                    )
                }
                KeyPhraseError::WrongCount(count) => Answer::waiting(
                    "Keep going with the key",
                    format!(
                        "A key phrase has {} words, and there {} so far.",
                        Salt::PHRASE_WORDS,
                        counted(*count)
                    ),
                ),
                _ => Answer::warning("We can't read that key", err.to_string()),
            },
            _ if needs_key => Answer {
                class: "is-info",
                icon: icons::KEY_ROUND,
                action: ask_for_key(),
                ..Answer::waiting(
                    "You also need the key",
                    if record.is_some_and(|record| record.anonymous) {
                        "The original isn't enough for this seal. Ask whoever sent it for the key."
                    } else {
                        "This seal isn't open yet, so the original isn't enough. Ask whoever sent it for the key, or wait until they open the seal."
                    },
                )
            },
            (_, Proving::Working) => {
                Answer::waiting("Reading your file", "Large files take a little longer.")
            }
            (_, Proving::Failed(problem)) => {
                Answer::warning("That didn't work", problem.message.clone())
            }
            (None, _) => Answer::waiting(
                "Now add what they gave you",
                "Paste the text exactly as you got it, or choose the file.",
            ),
            (Some(Verdict::Same), _) => Answer {
                class: "is-same",
                icon: icons::BADGE_CHECK,
                ..Answer::waiting(
                    "Yes, it's the same",
                    match record {
                        Some(record) => format!(
                            "This is exactly what was sealed on {}.",
                            date(record.created_at)
                        ),
                        None => "This is exactly what was sealed. Escrow has no record of it, so we can't say when that was.".into(),
                    },
                )
            },
            (Some(Verdict::Near(differences)), _) => {
                let why: Vec<_> = differences.iter().map(ToString::to_string).collect();
                let on = record.map(|record| format!(" on {}", date(record.created_at)));
                Answer {
                    class: "is-same",
                    icon: icons::BADGE_CHECK,
                    ..Answer::waiting(
                        "Yes, apart from spacing",
                        format!(
                            "The words are the same as what was sealed{}. The only difference: {}.",
                            on.unwrap_or_default(),
                            why.join(", and ")
                        ),
                    )
                }
            }
            // Most seals that Escrow looked after have a key, and it may have deleted the only one.
            // So this can't be called false.
            _ if key_gone => Answer {
                action: ask_for_key(),
                ..Answer::warning(
                    "We can't tell without the key",
                    "It doesn't match by itself, but it may have been sealed with a key. Escrow doesn't have that any more, so ask whoever sealed it. If there was no key, this isn't what was sealed.",
                )
            },
            // It could have been sealed with a key that they haven't mentioned.
            (Some(Verdict::Different), _) if assumed => Answer {
                class: "is-different",
                icon: icons::CIRCLE_X,
                action: ask_for_key(),
                ..Answer::waiting(
                    "It doesn't match",
                    "Either this isn't what was sealed, or there's a key that goes with it. Ask whoever sent it, and add the key if there is one.",
                )
            },
            (Some(Verdict::Different), _) => Answer {
                class: "is-different",
                icon: icons::CIRCLE_X,
                ..Answer::waiting(
                    "No, this is different",
                    format!(
                        "Something has changed since it was sealed. Ask for the original again, and copy it whole.{}{}",
                        // A key file says which seal it is for, but a phrase can't.
                        if typed.is_some() && key_for.is_none() {
                            " Make sure that the key is for this seal, too."
                        } else {
                            ""
                        },
                        if draft.kind == OriginalKind::File {
                            " Photos sent in a chat are often changed on the way, so ask for the file itself."
                        } else {
                            ""
                        }
                    ),
                )
            },
        },
    };
    let different = !looking && !needs_key && !key_gone && verdict == Some(Verdict::Different);
    let sign = if same {
        Some("is-same")
    } else {
        different.then_some("is-different")
    };

    html! {
        <Page title="Check something">
            <PageHeader title="Check something" subtitle="Compare what you were given with what was sealed. It's checked on this device and never sent to us." />
            <div class="versus">
                <Card title="What was sealed" level={2} class="roomy"><Stack gap={Space::Lg}>
                    { picture(sealed, "Its picture appears here.") }
                    <Field label="The link or six words you were sent" hint={match record {
                        Some(record) => format!("“{}”, sealed on {}.", record.label, date(record.created_at)),
                        None => "Small spelling mistakes are fine.".into(),
                    }}>
                        <TextInput size={Size::Large} autocomplete="off" value={(*link).clone()} on_input={let link = link.clone(); move |text: String| link.set(text.into())} />
                    </Field>
                </Stack></Card>
                <span class={classes!("versus__sign", sign)} aria-hidden="true"><Icon icon={if different { icons::EQUAL_NOT } else { icons::EQUAL }} /></span>
                <Card title="What you were given" level={2} class="roomy"><Stack gap={Space::Lg}>
                    { picture(given, if (needs_key || key_gone) && !draft.is_empty() { "We can't draw its picture without the key." } else { "Add it below to see its picture." }) }
                    <OriginalInput text_label="What they gave you" file_label="What they gave you" draft={(*draft).clone()} on_change={let draft = draft.clone(); move |next| draft.set(next)}
                        aside={if show_key { html! { <span /> } } else { key_button("I was given a key", ButtonVariant::Subtle) }} />
                    if show_key {
                        <Field label="The key they gave you" error={field_error(&wrong_key)} hint="Type or paste its 24 words, or add the key file.">
                            <TextArea rows={3} value={(*key_text).clone()} on_input={on_key_text} attrs={attrs! { "autocomplete" => "off", "spellcheck" => "false" }} />
                        </Field>
                        <Cluster><FileButton icon={icons::KEY_ROUND} on_files={on_key}>{ if key_for.is_some() { "Key file added" } else { "Add key file" } }</FileButton></Cluster>
                    }
                    if let Some(problem) = &*key_problem {
                        <Alert tone={Tone::Danger}>{ problem.clone() }</Alert>
                    }
                </Stack></Card>
            </div>
            <div aria-live="polite">{ answer.show() }</div>
        </Page>
    }
}

/// A seal, or why there isn't one.
fn picture(proof: Option<Proof>, waiting: &'static str) -> Html {
    html! {
        <div class="centred">
            <Seal {proof} size={SealSize::Large} />
            { proof.map_or_else(|| muted(waiting), six_words) }
        </div>
    }
}

/// Whether it is the same, or what is still missing.
struct Answer {
    class: &'static str,
    icon: IconData,
    title: &'static str,
    text: AttrValue,
    action: Html,
}

impl Answer {
    fn waiting(title: &'static str, text: impl Into<AttrValue>) -> Self {
        Self {
            class: "is-waiting",
            icon: icons::SEARCH_CHECK,
            title,
            text: text.into(),
            action: Html::default(),
        }
    }

    fn warning(title: &'static str, text: impl Into<AttrValue>) -> Self {
        Self {
            class: "is-warn",
            icon: icons::TRIANGLE_ALERT,
            ..Self::waiting(title, text)
        }
    }

    fn show(self) -> Html {
        html! {
            <div class={classes!("answer", self.class)}>
                <Icon icon={self.icon} />
                <div><b>{ self.title }</b>{ self.text }<div>{ self.action }</div></div>
            </div>
        }
    }
}

/// Reads a key that somebody typed: its 24 words, or the salt in hex.
fn read_key(text: &str) -> Option<Result<Salt, KeyPhraseError>> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.parse().or_else(|_| Salt::from_phrase(text)))
}

/// The end of "there are 3".
fn counted(count: usize) -> String {
    match count {
        1 => "is 1".into(),
        _ => format!("are {count}"),
    }
}

/// Reads a key file, or says in plain words why it can't be used.
pub async fn read_key_file(file: &SelectedFile) -> Result<KeyFile, String> {
    // A key file is a few hundred bytes. Don't read a whole film to find out that it isn't one.
    if file.size > 64 * 1024 {
        return Err("This isn't an Escrow key file.".into());
    }
    let text = read_text(file).await.ok_or("We couldn't read that file.")?;
    KeyFile::from_json(&text).map_err(|err| err.to_string())
}
