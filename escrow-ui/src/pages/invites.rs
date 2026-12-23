use escrow_api::{Invite, ProblemCode, SignUps};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yewi::prelude::*;

use crate::api;
use crate::app::use_session;
use crate::browser::date;
use crate::components::{Load, NotFound, Page, ProblemAlert, use_load};
use crate::pages::join::invite_link;

#[component]
pub fn Invites() -> Html {
    let session = use_session();
    let allowed =
        session.me.as_ref().is_some_and(|me| me.admin) && session.info.sign_ups != SignUps::Closed;
    if allowed {
        html! { <InviteList /> }
    } else {
        html! { <NotFound /> }
    }
}

#[component]
fn InviteList() -> Html {
    let session = use_session();
    let list = use_load((), |()| api::invites());
    // The server can't show a link again, so it is here only until the page is closed.
    let link = use_state(|| None::<(i64, AttrValue)>);
    let problem = use_state(|| None);
    let busy = use_state(|| false);
    let cancelling = use_state(|| None::<Invite>);

    {
        let set_me = session.set_me.clone();
        use_effect_with(list.state.clone(), move |state| {
            if let Load::Failed(problem) = state
                && problem.code == ProblemCode::SignInRequired
            {
                set_me.emit(None);
            }
        });
    }

    let create = {
        let (link, problem, busy) = (link.clone(), problem.clone(), busy.clone());
        let reload = list.reload.clone();
        Callback::from(move |_: MouseEvent| {
            let (link, problem, busy) = (link.clone(), problem.clone(), busy.clone());
            let reload = reload.clone();
            busy.set(true);
            problem.set(None);
            spawn_local(async move {
                match api::create_invite().await {
                    Ok(new) => {
                        link.set(Some((new.invite.id, invite_link(&new.token).into())));
                        reload.emit(());
                    }
                    Err(err) => problem.set(Some(err)),
                }
                busy.set(false);
            });
        })
    };
    let cancel_invite = {
        let (link, problem, busy) = (link.clone(), problem.clone(), busy.clone());
        let (cancelling, reload) = (cancelling.clone(), list.reload.clone());
        Callback::from(move |()| {
            let Some(invite) = (*cancelling).clone() else {
                return;
            };
            let (link, problem, busy) = (link.clone(), problem.clone(), busy.clone());
            let (cancelling, reload) = (cancelling.clone(), reload.clone());
            busy.set(true);
            problem.set(None);
            spawn_local(async move {
                match api::remove_invite(invite.id).await {
                    Ok(()) => {
                        if link.as_ref().is_some_and(|(id, _)| *id == invite.id) {
                            link.set(None);
                        }
                    }
                    Err(err) => problem.set(Some(err)),
                }
                reload.emit(());
                busy.set(false);
                cancelling.set(None);
            });
        })
    };

    let body = match &list.state {
        Load::Loading => {
            html! { <Loading label="Getting your invites" layout={LoadingLayout::Block} /> }
        }
        Load::Failed(problem) => html! {
            <ErrorState title="We couldn't get your invites" on_retry={list.reload.clone()}>{ problem.message.clone() }</ErrorState>
        },
        Load::Done(invites) if invites.is_empty() => html! {
            <Card><EmptyState title="No invites yet" icon={icons::USER_PLUS}>{ "Make one, and send the link to the person you want to invite." }</EmptyState></Card>
        },
        Load::Done(invites) => html! {
            { for invites.iter().map(|invite| {
                let (cancelling, chosen) = (cancelling.clone(), invite.clone());
                html! {
                    <Card key={invite.id} title={format!("Made on {}", date(invite.created_at))} level={2} actions={html! {
                        if !invite.used {
                            <Button size={Size::Small} on_click={move |_| cancelling.set(Some(chosen.clone()))}>{ "Cancel…" }</Button>
                        }
                    }}>
                        if invite.used {
                            { "Used. It can't be used again." }
                        } else {
                            { format!("Not used yet. It works until {}.", date(invite.expires_at)) }
                        }
                    </Card>
                }
            }) }
        },
    };
    let keep = {
        let cancelling = cancelling.clone();
        Callback::from(move |()| cancelling.set(None))
    };
    html! {
        <Page title="Invite people" narrow=true>
            <PageHeader title="Invite people" subtitle="Each link lets one person make an account. It works for a week." actions={html! {
                <Button variant={ButtonVariant::Primary} icon={icons::PLUS} loading={*busy && cancelling.is_none()} on_click={create}>{ "Make an invite" }</Button>
            }} />
            <ProblemAlert problem={(*problem).clone()} />
            if let Some((_, link)) = &*link {
                <Card title="Send this link to one person" level={2} subtitle="Copy it now, because we can't show it again. It works for whoever uses it first." actions={html! {
                    <CopyButton variant={ButtonVariant::Primary} value={link.clone()}>{ "Copy link" }</CopyButton>
                }}>
                    <div class="message"><b>{ link.clone() }</b></div>
                </Card>
            }
            { body }
            <ConfirmDialog open={cancelling.is_some()} title="Cancel this invite?" confirm_label="Cancel invite" cancel_label="Keep it" danger=true busy={*busy} on_confirm={cancel_invite} on_cancel={keep}>
                { "Its link will stop working. You can always make another." }
            </ConfirmDialog>
        </Page>
    }
}
