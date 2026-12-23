use std::rc::Rc;

use escrow_api::{Escrow, ProblemCode, SignUps, State};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yewi::prelude::*;

use crate::api;
use crate::app::{Route, use_session};
use crate::browser::date;
use crate::components::{Load, Page, ProblemAlert, Seal, Shared, use_load};
use crate::pages::sign_in::SignIn;

#[component]
pub fn Home() -> Html {
    let session = use_session();
    if session.me.is_some() {
        return html! { <MySeals /> };
    }
    if session.info.setup_required {
        return html! { <SignIn /> };
    }
    html! {
        <Page title="Welcome" narrow=true>
            <PageHeader title="Seal it now, show it later" subtitle="Lock in what you know today. When you show it, anyone can tell it hasn't changed." />
            <div class="split">
                <Card title="Were you sent something?" level={2} footer={html! {
                    <Button href={NavTarget::route(Route::Check)} icon={icons::SEARCH_CHECK}>{ "Check something" }</Button>
                }}>{ "Find out if what you were given is what was sealed. You don't need an account." }</Card>
                <Card title="Do you want to seal something?" level={2} footer={html! {
                    <Button href={NavTarget::route(Route::SignIn)} variant={ButtonVariant::Primary} icon={icons::STAMP}>{ if session.info.sign_ups == SignUps::Open { "Sign in or join" } else { "Sign in" } }</Button>
                }}>{ "A prediction, a document, a photo. People can see that you sealed it, but not what it is or who you are." }</Card>
            </div>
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

#[component]
fn MySeals() -> Html {
    let session = use_session();
    let first = use_load((), |()| api::escrows(None));
    let more = use_state(|| (Vec::new(), None));
    let busy = use_state(|| false);
    let problem = use_state(|| None);

    {
        let (more, set_me) = (more.clone(), session.set_me.clone());
        use_effect_with(first.state.clone(), move |state| match state {
            Load::Done(page) => {
                let rows = page.escrows.iter().cloned().map(Shared::new).collect();
                more.set((rows, page.next));
            }
            Load::Failed(problem) if problem.code == ProblemCode::SignInRequired => {
                set_me.emit(None);
            }
            _ => {}
        });
    }

    let columns = use_columns(|| {
        vec![
            Column::new("seal", "Seal", |row: &Shared<Escrow>| {
                html! { <Seal proof={row.proof} /> }
            }),
            Column::new("title", "Title", |row: &Shared<Escrow>| {
                let route = Route::Seal {
                    words: row.proof.words().to_string(),
                };
                html! { <Link variant={LinkVariant::Subtle} href={NavTarget::route(route)}>{ row.label.clone() }</Link> }
            })
            .row_header()
            .wrap(),
            Column::new("state", "State", |row: &Shared<Escrow>| state_pill(row.state)),
            Column::new("words", "Six words", |row: &Shared<Escrow>| {
                html! { { row.proof.words().spaced() } }
            })
            .wrap()
            .class("wide"),
            Column::new("at", "Sealed on", |row: &Shared<Escrow>| {
                html! { { date(row.created_at) } }
            })
            .class("wide"),
        ]
    });

    let load_more = {
        let (more, busy, problem) = (more.clone(), busy.clone(), problem.clone());
        Callback::from(move |_: MouseEvent| {
            let (more, busy, problem) = (more.clone(), busy.clone(), problem.clone());
            busy.set(true);
            problem.set(None);
            spawn_local(async move {
                match api::escrows(more.1).await {
                    Ok(page) => {
                        let mut rows: Vec<Shared<Escrow>> = more.0.clone();
                        rows.extend(page.escrows.into_iter().map(Shared::new));
                        more.set((rows, page.next));
                    }
                    Err(err) => problem.set(Some(err)),
                }
                busy.set(false);
            });
        })
    };

    let new = html! {
        <Button variant={ButtonVariant::Primary} icon={icons::PLUS} href={NavTarget::route(Route::New)}>{ "Seal something" }</Button>
    };
    let rows: Rc<[Shared<Escrow>]> = more.0.clone().into();
    let body = match &first.state {
        Load::Loading => {
            html! { <Loading label="Getting your seals" layout={LoadingLayout::Block} /> }
        }
        Load::Failed(problem) => html! {
            <ErrorState title="We couldn't get your seals" on_retry={first.reload.clone()}>{ problem.message.clone() }</ErrorState>
        },
        Load::Done(page) if page.escrows.is_empty() => html! {
            <Card><EmptyState title="You haven't sealed anything yet" icon={icons::STAMP} actions={new.clone()}>
                { "Lock in what you know today, and show it when the time comes." }
            </EmptyState></Card>
        },
        Load::Done(_) => html! {
            <>
                <Card flush=true><Table<Shared<Escrow>> label="My seals" {columns} {rows} /></Card>
                <ProblemAlert problem={(*problem).clone()} />
                if more.1.is_some() {
                    <Cluster justify={Justify::Center}><Button loading={*busy} on_click={load_more}>{ "Show more" }</Button></Cluster>
                }
            </>
        },
    };
    html! {
        <Page title="My seals">
            <PageHeader title="My seals" actions={new} />
            { body }
        </Page>
    }
}
