use std::collections::HashSet;

use escrow_api::{Escrow, EscrowPage, ProblemCode, State};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yewi::prelude::*;

use crate::api;
use crate::app::{Route, use_session};
use crate::browser::date;
use crate::components::{
    Load, Page, ProblemAlert, Seal, SealSize, Shared, Width, link_to, small, subheading, use_load,
};
use crate::keep::ends_soon;
use crate::pages::account::use_sign_out_when_expired;
use crate::pages::sign_in::SignIn;
use crate::pages::welcome::Welcome;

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
                <Card class="roomy" title="Nothing sealed at the moment">
                    <Stack>
                    <Steps orientation={Orientation::Vertical} size={Size::Large} label="How it works">
                        <Step title="Seal something" status={StepStatus::Current} description="A prediction, a document, a photo. Only you can see it.">
                            <Button size={Size::Large} variant={ButtonVariant::Primary} icon={icons::STAMP} href={NavTarget::route(Route::New)}>{ "Seal something" }</Button>
                        </Step>
                        <Step title="Send the link" description="People see that you sealed it, but not what." />
                        <Step title="Open it when the time comes" description="Everyone with the link sees that it never changed." />
                    </Steps>
                    { small("Seals leave this list when their time runs out, because Escrow deletes them.") }
                    </Stack>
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
                    if let Some(soon) = escrow.expires_at.and_then(ends_soon) {
                        <span><Pill tone={Tone::Warn}>{ soon }</Pill></span>
                    }
                </div>
                <div class="waiting__do">
                    <CopyButton variant={ButtonVariant::Default} value={link_to(&escrow.proof)}>{ "Copy link" }{ which.clone() }</CopyButton>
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
                if let Some(soon) = escrow.expires_at.and_then(ends_soon) { <Pill tone={Tone::Warn}>{ soon }</Pill> }
                { state_pill(escrow.state) }
                if let Some(at) = at { <span class="dim row__date">{ date(at) }</span> }
            </div>
            <Icon icon={icons::CHEVRON_RIGHT} />
        </li>
    }
}
