use escrow_api::{Custody, Escrow, Opening, OriginalKind, Problem, ProblemCode, Release, State};
use escrow_proof::{KeyFile, Salt, Words};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yewi::prelude::*;

use crate::api::{self, problem};
use crate::app::{Route, use_session};
use crate::browser::{date_time, describe_size, exact_time};
use crate::components::{
    Load, NotFound, Page, SealName, Shared, Technical, message, save_key_file, short_link, use_load,
};
use crate::contents::{ContentsView, use_contents};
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
            <Page title="Not yours" narrow=true>
                <EmptyState title="This isn't one of your seals" icon={icons::STAMP} actions={html! {
                    <Button href={NavTarget::route(Route::Permalink { words: own.escrow.proof.words().to_string() })}>{ "See its public page" }</Button>
                }} />
            </Page>
        },
        (_, Load::Failed(problem)) if problem.code == ProblemCode::NotFound => {
            html! { <NotFound /> }
        }
        (_, Load::Failed(problem)) => html! {
            <Page title="Problem" narrow=true>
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
    let asking = use_state(|| None::<Asking>);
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
    let sealed = escrow.state == State::Sealed;

    let ask = |what: Asking| {
        let (asking, failed) = (asking.clone(), failed.clone());
        Callback::from(move |_: MouseEvent| {
            failed.set(None);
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
        Callback::from(move |()| {
            let Some(what) = *asking else { return };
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

    let actions = match escrow.state {
        State::Sealed => html! {
            <><Button on_click={ask(Asking::Withdraw)}>{ "Withdraw…" }</Button>
            <Button variant={ButtonVariant::Primary} icon={icons::LOCK_OPEN} on_click={ask(Asking::Open)}>{ "Open the seal…" }</Button></>
        },
        State::Released => html! {
            <Button on_click={ask(Asking::Erase)}>{ if has_original { "Delete the original…" } else { "Delete the key…" } }</Button>
        },
        State::Withdrawn | State::Erased => Html::default(),
    };
    let original = match (
        opening.and_then(|opening| opening.original.as_ref()),
        &contents.state,
    ) {
        (None, _) => {
            let text = match escrow.state {
                State::Withdrawn | State::Erased => "Escrow has deleted what it had.",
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
    let open_seal = NavTarget::route(Route::Permalink {
        words: words.to_string(),
    });

    html! {
        <Page title={escrow.label.clone()}>
            <PageHeader title={escrow.label.clone()} meta={state_pill(escrow.state)} {actions} />
            <div class="split">
                <Card title={if sealed { "Only you can see this" } else if escrow.state == State::Released { "Everyone with your link can see this" } else { "The original" }} level={2}>
                    { original }
                </Card>
                <Card title="What's happened" level={2}>
                    <Timeline label="What's happened" run_off={TimelineRunOff::None}>
                        <TimelineItem title="Sealed" tone={Tone::Info} meta={date_time(escrow.created_at)} />
                        if escrow.custody == Custody::Held {
                            <TimelineItem title="Escrow checked that the original matches the seal" tone={Tone::Ok} meta={date_time(escrow.created_at)} />
                        }
                        if let Some(at) = escrow.released_at {
                            <TimelineItem title="Opened to everyone with your link" tone={Tone::Ok} meta={date_time(at)} />
                        }
                        if let Some(at) = escrow.ended_at {
                            <TimelineItem title={if escrow.state == State::Withdrawn { "Withdrawn, and deleted from Escrow" } else { "Deleted from Escrow" }} meta={date_time(at)} />
                        }
                    </Timeline>
                </Card>
            </div>
            <Card title="Your seal" level={2} actions={html! {
                <CopyButton variant={ButtonVariant::Default} value={if sealed { message(words) } else { short_link(words) }}>{ if sealed { "Copy message" } else { "Copy link" } }</CopyButton>
            }} footer={html! {
                <Cluster>
                    <Button icon={icons::EYE} href={open_seal}>{ "See what others see" }</Button>
                    if let Some(save_key) = save_key {
                        <Button icon={icons::DOWNLOAD} on_click={save_key}>{ "Save key file" }</Button>
                    }
                </Cluster>
            }}>
                <SealName {proof} />
            </Card>
            <Technical {proof} link=true salt={opening.map(|opening| AttrValue::from(opening.salt.expose_hex().to_string()))}>
                <DescriptionItem term="Sealed at">{ exact_time(escrow.created_at) }</DescriptionItem>
            </Technical>

            <ConfirmDialog open={*asking == Some(Asking::Open)} title="Open the seal?" confirm_label="Show everyone"
                acknowledge="I understand I can't close it again" busy={*busy} error={(*failed).clone()}
                disabled={needs_key && key.is_none()} on_confirm={confirm.clone()} on_cancel={cancel.clone()}>
                <Stack>
                    if has_original {
                        <Text tag={TextTag::P}>{ "Anyone with your link will be able to read what you sealed, and may keep a copy." }</Text>
                    } else {
                        <Text tag={TextTag::P}>{ if guessable {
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
                </Stack>
            </ConfirmDialog>
            <ConfirmDialog open={*asking == Some(Asking::Withdraw)} title="Withdraw this seal?" danger=true
                confirm_label={if has_original { "Delete the original" } else { "Withdraw it" }} busy={*busy} error={(*failed).clone()}
                on_confirm={confirm.clone()} on_cancel={cancel.clone()}>
                <Text tag={TextTag::P}>{ if has_original {
                    "Escrow deletes the original. Your link will keep working and will say that you withdrew it."
                } else {
                    "You won't be able to open it here any more. Your link will keep working and will say that you withdrew it."
                } }</Text>
            </ConfirmDialog>
            <ConfirmDialog open={*asking == Some(Asking::Erase)} title={if has_original { "Delete the original?" } else { "Delete the key?" }} danger=true
                confirm_label={if has_original { "Delete the original" } else { "Delete the key" }} busy={*busy} error={(*failed).clone()}
                on_confirm={confirm} on_cancel={cancel}>
                <Text tag={TextTag::P}>{ "People won't be able to see it here any more, but some may have kept a copy. Your link will say that it was opened and then deleted. This can't be undone." }</Text>
            </ConfirmDialog>
        </Page>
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
