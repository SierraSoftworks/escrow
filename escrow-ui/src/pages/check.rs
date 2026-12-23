use escrow_api::{Escrow, OriginalKind, ProblemCode};
use escrow_proof::{KeyFile, Reference, ReferenceError, Salt, WordsError};
use gloo_timers::future::TimeoutFuture;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::use_location;
use yewi::prelude::*;

use crate::api;
use crate::browser::date;
use crate::check::{Verdict, judge};
use crate::components::{Load, Page, Seal, full_link, use_load};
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
    let key_loaded = use_state(|| false);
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

    let on_key = {
        let (link, salt_text) = (link.clone(), salt_text.clone());
        let (key_problem, key_loaded) = (key_problem.clone(), key_loaded.clone());
        Callback::from(move |files: Vec<SelectedFile>| {
            let Some(file) = files.into_iter().next() else {
                return;
            };
            let (link, salt_text) = (link.clone(), salt_text.clone());
            let (key_problem, key_loaded) = (key_problem.clone(), key_loaded.clone());
            spawn_local(async move {
                let key = read_key_file(&file).await;
                key_loaded.set(key.is_ok());
                match key {
                    Ok(key) => {
                        link.set(full_link(&key.proof).into());
                        salt_text.set(key.salt.expose_hex().to_string().into());
                        key_problem.set(None);
                    }
                    Err(problem) => key_problem.set(Some(problem)),
                }
            });
        })
    };

    let sealed_on = record.map(|record| date(record.created_at));
    let same = match &sealed_on {
        Some(date) => format!("This is exactly what was sealed on {date}."),
        None => {
            "This is exactly what was sealed. This site has no record of it, so we can't say when."
                .into()
        }
    };
    let result = match (&reference, &found.state, sealed) {
        (Err(ReferenceError::Empty), ..) => html! {
            <Alert tone={Tone::Info} title="Start with the seal">{ "Paste the link you were sent, or type its six words." }</Alert>
        },
        (Err(ReferenceError::Words(WordsError::WrongCount(count))), ..) => html! {
            <Alert tone={Tone::Info} title="Keep going">{ format!("A seal has six words, and there {} so far.", if *count == 1 { "is 1".into() } else { format!("are {count}") }) }</Alert>
        },
        (Err(err), ..) => html! {
            <Alert tone={Tone::Warn} title="We can't read that">{ format!("{err}") }</Alert>
        },
        (Ok(_), Load::Failed(problem), None) => html! {
            <Alert tone={Tone::Danger} title="We couldn't look for that seal" actions={html! {
                <Button on_click={found.reload.reform(|_| ())}>{ "Try again" }</Button>
            }}>{ problem.message.clone() }</Alert>
        },
        (Ok(_), Load::Loading, None) => html! { <Loading label="Looking for the seal" /> },
        (Ok(_), Load::Done(_), None) => html! {
            <Alert tone={Tone::Warn} title="We can't find that seal">{ "Check the six words, or paste the whole link." }</Alert>
        },
        (Ok(_), Load::Loading, Some(_)) if assumed => {
            html! { <Loading label="Looking for the seal" /> }
        }
        (Ok(_), _, Some(sealed)) => match (&salt, &made) {
            (None, _) => html! {
                <Alert tone={Tone::Warn} title="We can't read that salt">{ "It should be 64 letters and numbers. It's easier to use the key file." }</Alert>
            },
            (Some(salt), made)
                if assumed
                    && !matches!(made, Proving::Done(made) if judge(&sealed, salt, made, draft.typed()) != Verdict::Different) =>
            {
                html! {
                    <Alert tone={Tone::Info} title="You need the key file too">
                        { "This seal isn't open, so the original isn't enough to check it. Ask whoever sent it for the key file, or wait until they open the seal." }
                    </Alert>
                }
            }
            (_, Proving::Idle) => html! {
                <Alert tone={Tone::Info} title="Now add what they gave you">{ "Paste the text exactly as you got it, or choose the file." }</Alert>
            },
            (_, Proving::Working) => html! { <Loading label="Reading your file" /> },
            (_, Proving::Failed(problem)) => html! {
                <Alert tone={Tone::Danger} title="That didn't work">{ problem.message.clone() }</Alert>
            },
            (Some(salt), Proving::Done(made)) => match judge(&sealed, salt, made, draft.typed()) {
                Verdict::Same => html! {
                    <Alert tone={Tone::Ok} title="Yes, it's the same">{ same }</Alert>
                },
                Verdict::Near(differences) => {
                    let why: Vec<_> = differences.iter().map(ToString::to_string).collect();
                    html! {
                        <Alert tone={Tone::Ok} title="Yes, apart from spacing">
                            { format!("The words are the same as what was sealed{}. The only difference: {}.",
                                sealed_on.map(|date| format!(" on {date}")).unwrap_or_default(), why.join(", and ")) }
                        </Alert>
                    }
                }
                Verdict::Different => html! {
                    <Alert tone={Tone::Danger} title="No, this is different">
                        { "Something has changed since it was sealed. Ask for the original again, and copy it whole." }
                        if draft.kind == OriginalKind::File { { " Photos sent in a chat are often changed on the way, so ask for the file itself." } }
                    </Alert>
                },
            },
        },
    };

    html! {
        <Page title="Check something">
            <PageHeader title="Check something" subtitle="Find out if what you were given is what was sealed. It's checked on this device and never sent to us." />
            <div class="split">
                <Card>
                    <Stack>
                        <FileDrop size={Size::Small} on_files={on_key}
                            label={if *key_loaded { "Key file added" } else { "Were you given a key file? Add it here" }}
                            hint={if *key_loaded { "It filled in the seal below." } else { "It fills in the seal below." }} />
                        if let Some(problem) = &*key_problem {
                            <Alert tone={Tone::Danger}>{ problem.clone() }</Alert>
                        }
                        <Field label="Link or six words" hint="Small spelling mistakes are fine.">
                            <TextInput autocomplete="off" value={(*link).clone()} on_input={let link = link.clone(); move |text: String| link.set(text.into())} />
                        </Field>
                        <OriginalInput text_label="What they gave you" draft={(*draft).clone()} on_change={let draft = draft.clone(); move |next| draft.set(next)} />
                        <Panel title="Technical details" collapsible=true collapsed=true>
                            <Field label="Salt" hint="It comes from the key file, or from the seal once it's open.">
                                <TextInput mono=true autocomplete="off" value={(*salt_text).clone()} on_input={let salt_text = salt_text.clone(); move |text: String| salt_text.set(text.into())} />
                            </Field>
                        </Panel>
                    </Stack>
                </Card>
                <Stack>
                    <div aria-live="polite">{ result }</div>
                    if let Some(sealed) = sealed {
                        <Card>
                            <Cluster nowrap=true>
                                <Seal proof={sealed} />
                                <div>
                                    if let Some(record) = record { <div><b>{ record.label.clone() }</b></div> }
                                    <Text size={TextSize::Sm} color={TextColor::Muted}>{ sealed.words().spaced() }</Text>
                                </div>
                            </Cluster>
                        </Card>
                    }
                </Stack>
            </div>
        </Page>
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
