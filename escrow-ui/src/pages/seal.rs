use escrow_api::{Custody, Escrow, Opening, OriginalKind, Problem, ProblemCode, Release, State};
use escrow_proof::{KeyFile, Salt, Words};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::{use_location, use_navigator};
use yewi::prelude::*;

use crate::api::{self, problem};
use crate::app::{Route, use_session};
use crate::browser::{calendar_day, date, date_time, describe_size, exact_time};
use crate::components::{
    Load, NotFound, Notice, Page, Seal, SealSize, Shared, Technical, Width, link_to, message,
    muted, save_key_file, six_words, small, subheading, use_load,
};
use crate::contents::{ContentsView, use_contents};
use crate::keep::{Keep, KeepInput};
use crate::original::{Draft, OriginalInput};
use crate::pages::check::read_key_file;
use crate::pages::home::state_pill;

#[derive(Properties, PartialEq)]
pub struct SealDetailProps {
    pub words: String,
}

struct Own {
    escrow: Escrow,
    /// What the server keeps for the author, if anything.
    opening: Option<Opening>,
}

async fn find(words: String) -> Result<Own, Problem> {
    let words: Words = words.parse().map_err(|_| Problem {
        code: ProblemCode::NotFound,
        message: String::new(),
    })?;
    own(api::escrow_by_words(words).await?).await
}

async fn own(escrow: Escrow) -> Result<Own, Problem> {
    let ended = matches!(escrow.state, State::Withdrawn | State::Erased);
    let empty = escrow.custody == Custody::None && escrow.state == State::Sealed;
    let opening = if ended || empty || !escrow.mine {
        None
    } else {
        Some(api::opening(escrow.proof).await?)
    };
    Ok(Own { escrow, opening })
}

/// Somebody's own seal, where they open or withdraw it.
#[component]
pub fn SealDetail(props: &SealDetailProps) -> Html {
    let session = use_session();
    let found = use_load(props.words.clone(), find);
    let changed = use_state(|| None::<Shared<Own>>);

    {
        let set_me = session.set_me.clone();
        let changed = changed.clone();
        use_effect_with(found.state.clone(), move |state| match state {
            Load::Failed(problem) if problem.code == ProblemCode::SignInRequired => {
                set_me.emit(None);
            }
            _ => changed.set(None),
        });
    }
    let on_change = {
        let changed = changed.clone();
        Callback::from(move |own: Shared<Own>| changed.set(Some(own)))
    };

    match (&*changed, &found.state) {
        (Some(own), _) | (None, Load::Done(own)) if own.escrow.mine => {
            html! { <Detail own={own.clone()} {on_change} /> }
        }
        // Somebody else's: there is nothing more to see than on its public page.
        (_, Load::Done(own)) => html! {
            <Notice title="This isn't one of your seals" icon={icons::STAMP} actions={html! {
                <Button size={Size::Large} href={NavTarget::route(Route::Permalink { words: own.escrow.proof.words().to_string() })}>{ "See its public page" }</Button>
            }} />
        },
        (_, Load::Failed(problem)) if problem.code == ProblemCode::NotFound => {
            html! { <NotFound /> }
        }
        (_, Load::Failed(problem)) => html! {
            <Page title="Problem">
                <ErrorState title="We can't show this seal" on_retry={found.reload.clone()}>{ problem.message.clone() }</ErrorState>
            </Page>
        },
        (_, Load::Loading) => {
            html! { <Loading label="Finding your seal" layout={LoadingLayout::Block} /> }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Asking {
    Open,
    Withdraw,
    Erase,
}

#[derive(Properties, PartialEq)]
struct DetailProps {
    own: Shared<Own>,
    on_change: Callback<Shared<Own>>,
}

#[component]
fn Detail(props: &DetailProps) -> Html {
    let session = use_session();
    let escrow = &props.own.escrow;
    let opening = props.own.opening.as_ref();
    let proof = escrow.proof;
    let words = proof.words();
    let sealed = escrow.state == State::Sealed;
    // The list of seals has a button to open each one, which leads here.
    let location = use_location();
    let asking = use_state(|| {
        let query = location.and_then(|location| location.query::<Vec<(String, String)>>().ok());
        let open = query.is_some_and(|query| query.iter().any(|(key, _)| key == "open"));
        (open && sealed).then_some(Asking::Open)
    });
    {
        // It is only for arriving, and not for coming back or loading the page again.
        let navigator = use_navigator().expect("pages are always inside a router");
        let (arrived, words) = (asking.is_some(), words.to_string());
        use_effect_with((), move |()| {
            if arrived {
                navigator.replace(&Route::Seal { words });
            }
        });
    }
    // Opening can't be undone, so they have to say that they know.
    let understood = use_state(|| false);
    let reminded = use_state(|| false);
    let busy = use_state(|| false);
    let failed = use_state(|| None::<AttrValue>);
    // What the author has to bring if Escrow doesn't have it.
    let key = use_state(|| None::<Shared<KeyFile>>);
    let key_problem = use_state(|| None::<String>);
    let draft = use_state(Draft::default);
    let contents = use_contents(Some(proof), opening);

    let has_original = opening.is_some_and(|opening| opening.original.is_some());
    let guessable = escrow.guessable;
    let needs_key = escrow.custody == Custody::None && !guessable;

    let ask = |what: Asking| {
        let (asking, failed) = (asking.clone(), failed.clone());
        let (understood, reminded) = (understood.clone(), reminded.clone());
        Callback::from(move |_: MouseEvent| {
            failed.set(None);
            understood.set(false);
            reminded.set(false);
            asking.set(Some(what));
        })
    };
    let cancel = {
        let asking = asking.clone();
        Callback::from(move |()| asking.set(None))
    };
    let confirm = {
        let (asking, busy, failed) = (asking.clone(), busy.clone(), failed.clone());
        let (key, draft, on_change) = (key.clone(), draft.clone(), props.on_change.clone());
        let known_salt = opening.map(|opening| opening.salt.clone());
        let escrow = Shared::new(escrow.clone());
        let limit = session.info.max_content;
        let set_me = session.set_me.clone();
        let (understood, reminded) = (*understood, reminded.clone());
        Callback::from(move |()| {
            let Some(what) = *asking else { return };
            if what == Asking::Open && !understood {
                reminded.set(true);
                return;
            }
            let (asking, busy, failed) = (asking.clone(), busy.clone(), failed.clone());
            let (on_change, set_me) = (on_change.clone(), set_me.clone());
            let (key, draft) = ((*key).clone(), (*draft).clone());
            let (known_salt, escrow) = (known_salt.clone(), escrow.clone());
            busy.set(true);
            failed.set(None);
            spawn_local(async move {
                let result = match what {
                    Asking::Open => open(&escrow, known_salt, key, &draft, limit).await,
                    Asking::Withdraw => api::withdraw(proof).await,
                    Asking::Erase => api::erase(proof).await,
                };
                let result = match result {
                    Ok(escrow) => own(escrow).await,
                    Err(err) => Err(err),
                };
                busy.set(false);
                match result {
                    Ok(own) => {
                        asking.set(None);
                        on_change.emit(Shared::new(own));
                    }
                    Err(err) if err.code == ProblemCode::SignInRequired => set_me.emit(None),
                    Err(err) => failed.set(Some(err.message.into())),
                }
            });
        })
    };
    let on_key = {
        let (key, key_problem) = (key.clone(), key_problem.clone());
        Callback::from(move |files: Vec<SelectedFile>| {
            let Some(file) = files.into_iter().next() else {
                return;
            };
            let (key, key_problem) = (key.clone(), key_problem.clone());
            spawn_local(async move {
                let result = read_key_file(&file).await.and_then(|found| {
                    if found.proof == proof {
                        Ok(found)
                    } else {
                        Err(format!(
                            "This key file is for another seal: {}.",
                            found.proof.words().spaced()
                        ))
                    }
                });
                match result {
                    Ok(found) => {
                        key.set(Some(Shared::new(found)));
                        key_problem.set(None);
                    }
                    Err(problem) => {
                        key.set(None);
                        key_problem.set(Some(problem));
                    }
                }
            });
        })
    };

    let original = match (
        opening.and_then(|opening| opening.original.as_ref()),
        &contents.state,
    ) {
        (None, _) => {
            let text = match escrow.state {
                State::Withdrawn | State::Erased => "",
                State::Released => {
                    "Escrow doesn't have the original. Send it to people yourself, and they can check it."
                }
                State::Sealed if needs_key => {
                    "You're keeping the original and the key file. You'll need both when you open the seal."
                }
                State::Sealed if guessable => {
                    "You're keeping the original. Escrow doesn't have it, so look after an exact copy."
                }
                State::Sealed => {
                    "You're keeping the original. Escrow has the key, and publishes it when you open the seal."
                }
            };
            html! { { text } }
        }
        (Some(_), Load::Loading) => html! { <Loading label="Getting the original" /> },
        (Some(_), Load::Failed(problem)) => html! {
            <ErrorState title="We couldn't get the original" size={Size::Small} on_retry={contents.reload.clone()}>{ problem.message.clone() }</ErrorState>
        },
        (Some(original), Load::Done(contents)) => match &**contents {
            Some(contents) if contents.genuine => html! {
                <ContentsView original={original.clone()} bytes={contents.bytes.clone()} />
            },
            _ => html! {
                <Alert tone={Tone::Danger}>{ "What Escrow has doesn't match your seal any more, so people won't be able to check it." }</Alert>
            },
        },
    };
    let save_key = opening.filter(|_| !guessable).map(|opening| {
        let salt = opening.salt.clone();
        let name = opening
            .original
            .as_ref()
            .and_then(|original| original.name.clone());
        Callback::from(move |_: MouseEvent| {
            save_key_file(proof, &salt, name.clone());
        })
    });
    let open_seal = NavTarget::route(Route::FullPermalink {
        words: words.to_string(),
        proof: proof.to_hex().to_string(),
    });

    let share = |variant: ButtonVariant| {
        html! {
            <CopyButton size={Size::Large} {variant} value={if sealed { message(&link_to(&proof)) } else { link_to(&proof) }}>{ if sealed { "Copy message" } else { "Copy link" } }</CopyButton>
        }
    };
    // Nothing here should promise that people can see something that no longer matches.
    let damaged = matches!(&contents.state, Load::Done(contents)
        if contents.as_ref().as_ref().is_some_and(|contents| !contents.genuine));
    let ended_on = escrow.ended_at.map(date).unwrap_or_default();
    let next = match escrow.state {
        State::Sealed => html! {
            <Card class="roomy tinted"><Stack gap={Space::Lg}>
                <div class="stacked">
                    { subheading("Ready to show it?") }
                    { muted(if damaged {
                        "Everyone with your link will see that it was opened, but not what was inside. You can't close it again."
                    } else if has_original {
                        "Everyone with your link will see what you sealed, and that it never changed. You can't close it again."
                    } else {
                        "Everyone with your link will be able to check the original against your seal. You can't close it again."
                    }) }
                </div>
                <Cluster gap={Space::Sm}>
                    <Button size={Size::Large} variant={ButtonVariant::Primary} icon={icons::LOCK_OPEN} on_click={ask(Asking::Open)}>{ "Open the seal…" }</Button>
                    { share(ButtonVariant::Default) }
                </Cluster>
            </Stack></Card>
        },
        State::Released => html! {
            <Card class="roomy tinted tinted--ok"><div class="between">
                <div class="stacked">
                    { subheading("It's open") }
                    { muted(if damaged { "People can't see what was inside, because it doesn't match your seal any more." } else if has_original { "Everyone with your link can see what you sealed." } else { "Everyone with your link can check the original against your seal." }) }
                </div>
                { share(ButtonVariant::Primary) }
            </div></Card>
        },
        State::Withdrawn | State::Erased => html! {
            <Card class="roomy"><div class="between">
                <div class="stacked">
                    { subheading(if escrow.state == State::Withdrawn { format!("You withdrew this on {ended_on}") } else { format!("You opened this, and deleted it on {ended_on}") }) }
                    { muted(format!("It was sealed on {}. Escrow has deleted what it had, and your link says so.", date(escrow.created_at))) }
                </div>
                { share(ButtonVariant::Default) }
            </div></Card>
        },
    };
    let ended = matches!(escrow.state, State::Withdrawn | State::Erased);

    let link_says = |what: &str| match escrow.expires_at {
        Some(at) => format!("Until {}, your link will say that {what}.", date(at)),
        None => format!("Your link will say that {what}."),
    };

    html! {
        <Page title={escrow.label.clone()} width={Width::Form}>
            <Breadcrumbs separator={BreadcrumbSeparator::Chevron}>
                <Crumb href={NavTarget::route(Route::Home)}>{ "My seals" }</Crumb>
                <Crumb current=true>{ escrow.label.clone() }</Crumb>
            </Breadcrumbs>
            <div class="named">
                <Seal {proof} size={SealSize::Large} />
                <div class="stacked">
                    <div class="inline"><Heading level={HeadingLevel::H1} size={TextSize::Xxxl}>{ escrow.label.clone() }</Heading>{ state_pill(escrow.state) }</div>
                    { six_words(proof) }
                </div>
            </div>
            { next }
            if !ended {
                <Card title="What's inside" subtitle={match escrow.state {
                    _ if damaged || !has_original => "",
                    State::Sealed => "Only you can see this.",
                    _ => "Everyone with your link can see this.",
                }} level={2} class="roomy">{ original }</Card>
                <Card title="What's happened" level={2} class="roomy">
                    <Timeline label="What's happened" run_off={TimelineRunOff::None}>
                        <TimelineItem title="Sealed" tone={Tone::Info} meta={date_time(escrow.created_at)} />
                        if escrow.custody == Custody::Held {
                            <TimelineItem title="Escrow checked that the original matches the seal" tone={Tone::Info} meta={date_time(escrow.created_at)} />
                        }
                        if let Some(at) = escrow.released_at {
                            <TimelineItem title="Opened to everyone with your link" tone={Tone::Ok} meta={date_time(at)} />
                        }
                    </Timeline>
                </Card>
            }
            <KeptUntil own={props.own.clone()} on_change={props.on_change.clone()} />
            <div class="between">
                <Cluster gap={Space::Xs}>
                    <Button variant={ButtonVariant::Subtle} icon={icons::EYE} href={open_seal}>{ "See what others see" }</Button>
                    if let Some(save_key) = save_key {
                        <Button variant={ButtonVariant::Subtle} icon={icons::DOWNLOAD} on_click={save_key}>{ "Save key file" }</Button>
                    }
                </Cluster>
                if sealed {
                    <Button variant={ButtonVariant::Subtle} icon={icons::TRASH_2} on_click={ask(Asking::Withdraw)}>{ "Withdraw this seal…" }</Button>
                } else if !ended {
                    <Button variant={ButtonVariant::Subtle} icon={icons::TRASH_2} on_click={ask(Asking::Erase)}>{ if has_original { "Delete the original…" } else { "Delete the key…" } }</Button>
                }
            </div>
            <Technical {proof} link={AttrValue::from(link_to(&proof))} salt={opening.map(|opening| AttrValue::from(opening.salt.expose_hex().to_string()))}>
                <DescriptionItem term="Sealed at">{ exact_time(escrow.created_at) }</DescriptionItem>
            </Technical>

            <ConfirmDialog open={*asking == Some(Asking::Open)} title="Open the seal?" confirm_label="Show everyone"
                busy={*busy} error={(*failed).clone()} on_confirm={confirm.clone()} on_cancel={cancel.clone()}>
                <Stack>
                    if has_original {
                        <Text tag={TextTag::P}>{ "Anyone with your link will be able to read what you sealed, and may keep a copy." }</Text>
                    } else {
                        // Otherwise the first thing they would hear is Cancel.
                        <Text tag={TextTag::P} attrs={attrs! { "tabindex" => "-1", "autofocus" => "" }}>{ if guessable {
                            "Anyone who has the original can already check it. Add it here, and everyone with your link will be able to read it."
                        } else {
                            "Anyone with your link will be able to check the original against your seal."
                        } }</Text>
                        if needs_key {
                            <FileDrop size={Size::Small} on_files={on_key}
                                label={if key.is_some() { "Key file added" } else { "Add your key file" }}
                                hint={format!("It's called “{words}.escrow-key.json”.")} />
                            if let Some(problem) = &*key_problem {
                                <Alert tone={Tone::Danger}>{ problem.clone() }</Alert>
                            }
                        }
                        <Panel title="Show the original here too (optional)" collapsible=true collapsed={!guessable}>
                            <OriginalInput text_label="The original, exactly as you sealed it" draft={(*draft).clone()}
                                hint="Without it, you have to send people the original yourself."
                                file_hint={format!("Up to {}.", describe_size(session.info.max_content))}
                                on_change={let draft = draft.clone(); move |next| draft.set(next)} />
                        </Panel>
                    }
                    <div>
                        <Checkbox checked={*understood} autofocus={has_original} invalid={*reminded && !*understood}
                            on_change={let understood = understood.clone(); move |on| understood.set(on)}>{ "I understand I can't close it again" }</Checkbox>
                        if *reminded && !*understood {
                            <Text size={TextSize::Sm} tone={Tone::Danger} attrs={attrs! { "role" => "alert" }}>{ "Tick this box first." }</Text>
                        }
                    </div>
                </Stack>
            </ConfirmDialog>
            <ConfirmDialog open={*asking == Some(Asking::Withdraw)} title="Withdraw this seal?" danger=true
                confirm_label="Withdraw" busy={*busy} error={(*failed).clone()}
                on_confirm={confirm.clone()} on_cancel={cancel.clone()}>
                <Text tag={TextTag::P}>{ format!("{} {} This can't be undone.", if has_original {
                    "Escrow deletes the original, so this seal can never be opened."
                } else {
                    "You'll never be able to open this seal."
                }, link_says("you withdrew it")) }</Text>
            </ConfirmDialog>
            <ConfirmDialog open={*asking == Some(Asking::Erase)} title={if has_original { "Delete the original?" } else { "Delete the key?" }} danger=true
                confirm_label={if has_original { "Delete the original" } else { "Delete the key" }} busy={*busy} error={(*failed).clone()}
                on_confirm={confirm} on_cancel={cancel}>
                <Text tag={TextTag::P}>{ format!("People won't be able to see it here any more, but some may have kept a copy. {} This can't be undone.", link_says("it was opened and then deleted")) }</Text>
            </ConfirmDialog>
        </Page>
    }
}

/// How long Escrow keeps the seal, and where its author changes that.
#[component]
fn KeptUntil(props: &DetailProps) -> Html {
    let session = use_session();
    let info = session.info;
    let escrow = &props.own.escrow;
    let changing = use_state(|| false);
    // As it is now, so that saving without touching it changes nothing.
    let current = (escrow.expires_at)
        .map(|at| Keep::Until(calendar_day(at).into()))
        .filter(|keep| keep.expires_at(&info).is_some())
        .unwrap_or(Keep::Days(info.default_keep_days()));
    let keep = use_state(|| current.clone());
    let busy = use_state(|| false);
    let failed = use_state(|| None::<AttrValue>);
    let chosen = keep.expires_at(&info);

    let start = {
        let (changing, failed, keep) = (changing.clone(), failed.clone(), keep.clone());
        move |_: MouseEvent| {
            failed.set(None);
            keep.set(current.clone());
            changing.set(true);
        }
    };
    let cancel = {
        let changing = changing.clone();
        move |()| changing.set(false)
    };
    let save = {
        let (changing, busy, failed) = (changing.clone(), busy.clone(), failed.clone());
        let (keep, info) = (keep.clone(), info.clone());
        let (on_change, set_me) = (props.on_change.clone(), session.set_me);
        let proof = escrow.proof;
        move |()| {
            let Some(until) = keep.expires_at(&info) else {
                return;
            };
            let (changing, busy, failed) = (changing.clone(), busy.clone(), failed.clone());
            let (on_change, set_me) = (on_change.clone(), set_me.clone());
            busy.set(true);
            failed.set(None);
            spawn_local(async move {
                let result = match api::set_expiry(proof, until).await {
                    Ok(escrow) => own(escrow).await,
                    Err(err) => Err(err),
                };
                busy.set(false);
                match result {
                    Ok(own) => {
                        changing.set(false);
                        on_change.emit(Shared::new(own));
                    }
                    Err(err) if err.code == ProblemCode::SignInRequired => set_me.emit(None),
                    Err(err) => failed.set(Some(err.message.into())),
                }
            });
        }
    };

    let keeps = props.own.opening.is_some();
    let after = if escrow.guessable {
        "Your link still works after that, for anyone who has the original."
    } else if keeps {
        "Your link still works after that, for anyone who has the original and the key file. Save them now if that matters to you."
    } else {
        "Your link still works after that, for anyone who has the original and the key file."
    };
    html! {
        <Card class="roomy"><div class="between">
            <div class="stacked until">
                { subheading(match escrow.expires_at {
                    Some(at) => format!("Kept until {}", date(at)),
                    None => "Kept until you choose a day".into(),
                }) }
                if escrow.expires_at.is_some() {
                    { small(format!("Then Escrow deletes everything it has about this seal. {after}")) }
                } else {
                    { small("This seal is from before there was a time limit, so Escrow won't delete it by itself.") }
                }
            </div>
            <Button icon={icons::CALENDAR_CLOCK} on_click={start}>{ "Change…" }</Button>
            <ConfirmDialog open={*changing} title="How long should Escrow keep this?" confirm_label="Save"
                busy={*busy} disabled={chosen.is_none()} error={(*failed).clone()} on_confirm={save} on_cancel={cancel}>
                <KeepInput info={info.clone()} keep={(*keep).clone()} on_change={let keep = keep.clone(); move |next| keep.set(next)}
                    hint="You can change it again at any time before then." />
            </ConfirmDialog>
        </div></Card>
    }
}

/// Opens the seal, after checking here that everything the author brought belongs to it.
async fn open(
    escrow: &Escrow,
    known_salt: Option<Salt>,
    key: Option<Shared<KeyFile>>,
    draft: &Draft,
    limit: u64,
) -> Result<Escrow, Problem> {
    let proof = escrow.proof;
    let brought = key.map(|key| key.salt.clone());
    let none = escrow.guessable.then_some(Salt::NONE);
    let salt = known_salt.as_ref().or(none.as_ref()).or(brought.as_ref());
    let salt = salt.ok_or_else(|| problem("Add your key file first."))?;

    let original = if draft.is_empty() {
        None
    } else {
        if draft.size() > limit {
            return Err(problem(format!(
                "The original is larger than {}, so Escrow can't show it. Leave it out, and send it to people yourself.",
                describe_size(limit)
            )));
        }
        if draft.prove(salt).await? != proof {
            let what = match draft.kind {
                OriginalKind::Text => "text",
                OriginalKind::File => "file",
            };
            return Err(problem(format!(
                "That {what} isn't what you sealed. It has to be exactly the same, including spaces and line breaks."
            )));
        }
        let blob = draft.blob();
        Some(blob.ok_or_else(|| problem("Your browser couldn't prepare the original."))?)
    };
    let release = Release {
        salt: if known_salt.is_some() || escrow.guessable {
            None
        } else {
            brought.clone()
        },
        original: original.is_some().then(|| draft.describe()),
    };
    api::release(proof, &release, original.as_ref()).await
}
