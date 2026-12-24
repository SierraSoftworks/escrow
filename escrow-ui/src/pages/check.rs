use escrow_api::{Escrow, OriginalKind, ProblemCode};
use escrow_proof::{KeyFile, Proof, Reference, ReferenceError, Salt, WordsError};
use gloo_timers::future::TimeoutFuture;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::use_location;
use yewi::prelude::*;

use crate::api;
use crate::browser::date;
use crate::check::{Verdict, judge};
use crate::components::{
    FileButton, Load, Page, Seal, SealSize, full_link, muted, six_words, use_load,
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
            seal.map(|(_, words)| words.replace('-', " "))
                .unwrap_or_default(),
        )
    });
    let salt_text = use_state(AttrValue::default);
    let key_problem = use_state(|| None::<String>);
    // The seal that the salt came with a key file for.
    let key_for = use_state(|| None::<Proof>);
    let draft = use_state(Draft::default);

    let reference = Reference::parse(&link);
    let words = reference.as_ref().ok().map(Reference::words);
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

    let typed_salt = salt_text.trim().parse::<Salt>().ok();
    let salt = typed_salt.clone().or_else(|| {
        let record = record?;
        let public = match &record.opening {
            Some(opening) => opening.salt.clone(),
            None if record.guessable => Salt::NONE,
            None => return None,
        };
        salt_text.trim().is_empty().then_some(public)
    });
    // It may have been sealed without one, somewhere that this site doesn't know about.
    let assumed = salt.is_none() && salt_text.trim().is_empty();
    let salt = salt.or_else(|| assumed.then_some(Salt::NONE));
    let made = use_proof(&draft, salt.as_ref());

    // A key file is only for one seal, so it goes when they move on to another.
    {
        let (salt_text, key_for) = (salt_text.clone(), key_for.clone());
        let key_problem = key_problem.clone();
        use_effect_with(sealed, move |sealed| {
            let Some(sealed) = sealed else { return };
            if key_problem.is_some() {
                key_problem.set(None);
            }
            if key_for.is_some_and(|key| key != *sealed) {
                salt_text.set(AttrValue::default());
                key_for.set(None);
            }
        });
    }

    let on_key = {
        let (link, salt_text) = (link.clone(), salt_text.clone());
        let (key_problem, key_for) = (key_problem.clone(), key_for.clone());
        Callback::from(move |files: Vec<SelectedFile>| {
            let Some(file) = files.into_iter().next() else {
                return;
            };
            let (link, salt_text) = (link.clone(), salt_text.clone());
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
                            link.set(full_link(&key.proof).into());
                        }
                        key_for.set(Some(key.proof));
                        salt_text.set(key.salt.expose_hex().to_string().into());
                        key_problem.set(None);
                    }
                    Err(problem) => key_problem.set(Some(problem)),
                }
            });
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
    let needs_key = sealed.is_some() && !looking && assumed && !same;
    // Without the salt that it was sealed with, the picture would be of something else.
    let given = match verdict {
        _ if looking => None,
        // It is the same once the spacing is put right.
        Some(Verdict::Near(_)) => sealed,
        _ if assumed && !same => None,
        _ => made.proof(),
    };
    let key_button = |text: &'static str, variant: ButtonVariant| {
        html! { <FileButton icon={icons::KEY_ROUND} {variant} on_files={on_key.clone()}>{ text }</FileButton> }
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
                match count {
                    1 => "is 1".into(),
                    _ => format!("are {count}"),
                }
            ),
        ),
        (Err(err), ..) => Answer::warning("We can't read that", err.to_string()),
        (Ok(_), Load::Failed(problem), None) => Answer {
            action: html! { <Button on_click={found.reload.reform(|_| ())}>{ "Try again" }</Button> },
            ..Answer::warning("We couldn't look for that seal", problem.message.clone())
        },
        _ if looking => Answer::waiting("Looking for the seal", "This only takes a moment."),
        (Ok(_), _, None) => Answer::warning(
            "We can't find that seal",
            "Check the six words, or paste the whole link.",
        ),
        (Ok(_), _, Some(_)) => match (&verdict, &made) {
            _ if salt.is_none() => Answer::warning(
                "We can't read that salt",
                "It should be 64 letters and numbers. It's easier to use the key file.",
            ),
            _ if needs_key => Answer {
                class: "is-info",
                icon: icons::KEY_ROUND,
                action: key_button("Add key file", ButtonVariant::Default),
                ..Answer::waiting(
                    "You also need the key file",
                    if record.is_some_and(|record| record.anonymous) {
                        "The original isn't enough for this seal. Ask whoever sent it for the key file."
                    } else {
                        "This seal isn't open yet, so the original isn't enough. Ask whoever sent it for the key file, or wait until they open the seal."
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
                        None => "This is exactly what was sealed. This site has no record of it, so we can't say when.".into(),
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
            (Some(Verdict::Different), _) => Answer {
                class: "is-different",
                icon: icons::CIRCLE_X,
                ..Answer::waiting(
                    "No, this is different",
                    format!(
                        "Something has changed since it was sealed. Ask for the original again, and copy it whole.{}",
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
    let different = !looking && !needs_key && verdict == Some(Verdict::Different);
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
                    { picture(given, if needs_key && !draft.is_empty() { "We can't draw its picture without the key file." } else { "Add it below to see its picture." }) }
                    <OriginalInput text_label="What they gave you" file_label="What they gave you" draft={(*draft).clone()} on_change={let draft = draft.clone(); move |next| draft.set(next)}
                        aside={key_button(if key_for.is_some() { "Key file added" } else { "I was given a key file" }, ButtonVariant::Subtle)} />
                    if let Some(problem) = &*key_problem {
                        <Alert tone={Tone::Danger}>{ problem.clone() }</Alert>
                    }
                </Stack></Card>
            </div>
            <div aria-live="polite">{ answer.show() }</div>
            <Panel title="Technical details" collapsible=true collapsed=true fill={PanelFill::Plain}>
                <Field label="Salt" hint="It comes from the key file, or from the seal once it's open.">
                    <TextInput mono=true autocomplete="off" value={(*salt_text).clone()} on_input={let salt_text = salt_text.clone(); move |text: String| salt_text.set(text.into())} />
                </Field>
            </Panel>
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
                <div><b>{ self.title }</b>{ self.text }{ self.action }</div>
            </div>
        }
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
