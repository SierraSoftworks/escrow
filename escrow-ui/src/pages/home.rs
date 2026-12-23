use std::collections::HashSet;

use escrow_api::{Escrow, EscrowPage, ProblemCode, State};
use escrow_proof::{Salt, prove};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yewi::prelude::*;

use crate::api;
use crate::app::{Route, use_session};
use crate::browser::date;
use crate::components::{
    Load, Page, ProblemAlert, Seal, SealSize, Shared, Width, muted, short_link, six_words,
    subheading, use_load,
};
use crate::pages::account::use_sign_out_when_expired;
use crate::pages::sign_in::SignIn;

#[component]
pub fn Home() -> Html {
    let session = use_session();
    if session.me.is_some() {
        html! { <MySeals /> }
    } else if session.info.setup_required {
        html! { <SignIn /> }
    } else {
        html! { <Welcome /> }
    }
}

const EXAMPLE: &str = "Northfield will win 2-1";

/// What it is all for, for somebody who has just arrived.
#[component]
fn Welcome() -> Html {
    let example = use_memo((), |()| {
        prove(&Salt::from_bytes([7; 32]), EXAMPLE.as_bytes())
    });
    let step = |stage: Html, title: &'static str, text: &'static str| {
        html! {
            <Card class="step">
                <div class="stage">{ stage }</div>
                { subheading(title) }
                { muted(text) }
            </Card>
        }
    };
    html! {
        <Page title="Welcome">
            <Stack gap={Space::Xxl} class="hero">
                <div class="centred">
                    <Heading level={HeadingLevel::H1} class="hero__title">{ "Seal it now, show it later" }</Heading>
                    <p class="hero__lead">{ "Lock in what you know today. When you show it, anyone can tell it hasn't changed." }</p>
                    <Cluster justify={Justify::Center} gap={Space::Md}>
                        <Button size={Size::Large} variant={ButtonVariant::Primary} icon={icons::STAMP} href={NavTarget::route(Route::New)}>{ "Seal something" }</Button>
                        <Button size={Size::Large} icon={icons::SEARCH_CHECK} href={NavTarget::route(Route::Check)}>{ "Check something" }</Button>
                    </Cluster>
                </div>
                <Grid min="17rem" gap={Space::Lg}>
                    { step(html! { <div class="stage__note">{ EXAMPLE }</div> },
                        "You seal it", "Text, a photo or any file. Nobody else can see what it is.") }
                    { step(html! { <div class="named"><Seal proof={*example} size={SealSize::Medium} />{ six_words(*example) }</div> },
                        "You share its picture and words", "They belong to exactly what you sealed. Change one letter and both change.") }
                    { step(html! { <Pill tone={Tone::Ok} bold=true>{ "Exactly what was sealed" }</Pill> },
                        "You open it when you're ready", "Everyone with your link sees it, and sees that it never changed.") }
                </Grid>
            </Stack>
        </Page>
    }
}

pub fn state_pill(state: State) -> Html {
    let (text, tone) = match state {
        State::Sealed => ("Sealed", Tone::Info),
        State::Released => ("Opened", Tone::Ok),
        State::Withdrawn => ("Withdrawn", Tone::Neutral),
        State::Erased => ("Opened, then deleted", Tone::Neutral),
    };
    html! { <Pill {tone}>{ text }</Pill> }
}

struct Lists {
    waiting: EscrowPage,
    finished: EscrowPage,
}

#[component]
fn MySeals() -> Html {
    let lists = use_load((), |()| async {
        Ok(Lists {
            waiting: api::escrows(true, None).await?,
            finished: api::escrows(false, None).await?,
        })
    });
    use_sign_out_when_expired(&lists.state);

    let body = match &lists.state {
        Load::Loading => {
            html! { <Loading label="Getting your seals" layout={LoadingLayout::Block} /> }
        }
        Load::Failed(problem) => html! {
            <ErrorState title="We couldn't get your seals" on_retry={lists.reload.clone()}>{ problem.message.clone() }</ErrorState>
        },
        Load::Done(lists)
            if lists.waiting.escrows.is_empty() && lists.finished.escrows.is_empty() =>
        {
            html! {
                <Card class="roomy" title="You haven't sealed anything yet">
                    <Steps orientation={Orientation::Vertical} size={Size::Large} label="How it works">
                        <Step title="Seal something" status={StepStatus::Current} description="A prediction, a document, a photo. Only you can see it.">
                            <Button size={Size::Large} variant={ButtonVariant::Primary} icon={icons::STAMP} href={NavTarget::route(Route::New)}>{ "Seal something" }</Button>
                        </Step>
                        <Step title="Send the link" description="People see that you sealed it, but not what." />
                        <Step title="Open it when the time comes" description="Everyone with the link sees that it never changed." />
                    </Steps>
                </Card>
            }
        }
        Load::Done(lists) => html! {
            <>
                <SealList sealed=true lists={lists.clone()} />
                <SealList sealed=false lists={lists.clone()} />
            </>
        },
    };
    html! {
        <Page title="My seals" width={Width::Middle}>
            <PageHeader title="My seals" />
            { body }
        </Page>
    }
}

#[derive(Properties, PartialEq)]
struct SealListProps {
    /// Whether these are the ones still waiting to be opened.
    sealed: bool,
    /// How each list starts.
    lists: Shared<Lists>,
}

#[component]
fn SealList(props: &SealListProps) -> Html {
    let sealed = props.sealed;
    let first = if sealed {
        &props.lists.waiting
    } else {
        &props.lists.finished
    };
    let more = use_state(|| (Vec::<Escrow>::new(), first.next));
    let busy = use_state(|| false);
    let problem = use_state(|| None);

    let load_more = {
        let (more, busy, problem) = (more.clone(), busy.clone(), problem.clone());
        Callback::from(move |_: MouseEvent| {
            let (more, busy, problem) = (more.clone(), busy.clone(), problem.clone());
            busy.set(true);
            problem.set(None);
            spawn_local(async move {
                match api::escrows(sealed, more.1).await {
                    Ok(page) => {
                        let rows = more.0.iter().cloned().chain(page.escrows).collect();
                        more.set((rows, page.next));
                    }
                    Err(err) => problem.set(Some(err)),
                }
                busy.set(false);
            });
        })
    };
    {
        let set_me = use_session().set_me;
        use_effect_with((*problem).clone(), move |problem| {
            if let Some(escrow_api::Problem { code, .. }) = problem
                && *code == ProblemCode::SignInRequired
            {
                set_me.emit(None);
            }
        });
    }

    if first.escrows.is_empty() {
        return Html::default();
    }
    // One that changes in another tab while they read can turn up twice.
    let mut seen = HashSet::new();
    let rows = first
        .escrows
        .iter()
        .chain(&more.0)
        .filter(|escrow| seen.insert(escrow.proof.to_hex()));
    html! {
        <section class="group">
            { subheading(if sealed { "Waiting to be opened" } else { "Finished" }) }
            if sealed {
                <ul class="list group">{ for rows.map(waiting) }</ul>
            } else {
                <Card flush=true><ul class="list">{ for rows.map(finished) }</ul></Card>
            }
            <ProblemAlert problem={(*problem).clone()} />
            if more.1.is_some() {
                <Cluster justify={Justify::Center}><Button loading={*busy} on_click={load_more}>{ "Show more" }</Button></Cluster>
            }
        </section>
    }
}

fn page_of(escrow: &Escrow) -> NavTarget {
    NavTarget::route(Route::Seal {
        words: escrow.proof.words().to_string(),
    })
}

fn waiting(escrow: &Escrow) -> Html {
    let words = escrow.proof.words();
    // Every seal has the same buttons, which a screen reader can list without the rest.
    let which = html! { <VisuallyHidden>{ format!(" ({})", escrow.label) }</VisuallyHidden> };
    html! {
        <li key={words.to_string()}><Card flush=true>
            <div class="waiting">
                <Seal proof={escrow.proof} size={SealSize::Medium} />
                <div class="waiting__text">
                    <h3 class="title title--large"><Link class="waiting__link" variant={LinkVariant::Subtle} href={page_of(escrow)}>{ escrow.label.clone() }</Link></h3>
                    <span class="dim">{ words.spaced() }</span>
                    <span class="dim">{ format!("Sealed on {}", date(escrow.created_at)) }</span>
                </div>
                <div class="waiting__do">
                    <CopyButton variant={ButtonVariant::Default} value={short_link(words)}>{ "Copy link" }{ which.clone() }</CopyButton>
                    <Button icon={icons::LOCK_OPEN} href={page_of(escrow).query([("open", "yes")])}>{ "Open…" }{ which }</Button>
                </div>
                <Icon icon={icons::CHEVRON_RIGHT} />
            </div>
        </Card></li>
    }
}

fn finished(escrow: &Escrow) -> Html {
    let words = escrow.proof.words();
    let at = escrow.ended_at.or(escrow.released_at);
    html! {
        <li key={words.to_string()} class="row">
            <Seal proof={escrow.proof} size={SealSize::Small} />
            <div class="row__text">
                <h3 class="title"><Link class="row__link" variant={LinkVariant::Subtle} href={page_of(escrow)}>{ escrow.label.clone() }</Link></h3>
                <span class="dim">{ words.spaced() }</span>
            </div>
            <div class="row__do">
                { state_pill(escrow.state) }
                if let Some(at) = at { <span class="dim row__date">{ date(at) }</span> }
            </div>
            <Icon icon={icons::CHEVRON_RIGHT} />
        </li>
    }
}
