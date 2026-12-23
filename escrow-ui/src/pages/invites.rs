use escrow_api::Invite;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yewi::prelude::*;

use crate::api;
use crate::browser::date;
use crate::components::{Load, ProblemAlert, muted, small, subheading, use_load};
use crate::pages::account::{Item, use_sign_out_when_expired};
use crate::pages::join::invite_link;

/// The part of the account page where administrators let other people in.
#[component]
pub fn Invites() -> Html {
    let list = use_load((), |()| api::invites());
    // The server can't show a link again, so it is here only until the page is closed.
    let link = use_state(|| None::<(i64, AttrValue)>);
    let problem = use_state(|| None);
    let busy = use_state(|| false);
    let cancelling = use_state(|| None::<Invite>);

    use_sign_out_when_expired(&list.state);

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

    let ask_to_cancel = |invite: &Invite| {
        let (cancelling, invite) = (cancelling.clone(), invite.clone());
        Callback::from(move |_: MouseEvent| cancelling.set(Some(invite.clone())))
    };
    let body = match &list.state {
        Load::Loading => {
            html! { <Loading label="Getting your invites" layout={LoadingLayout::Block} /> }
        }
        Load::Failed(problem) => html! {
            <ErrorState title="We couldn't get your invites" on_retry={list.reload.clone()}>{ problem.message.clone() }</ErrorState>
        },
        Load::Done(invites) => {
            // The new one is shown above, with its link.
            let shown = link.as_ref().map(|(id, _)| *id);
            let mut rest = invites
                .iter()
                .filter(|invite| Some(invite.id) != shown || invite.used)
                .peekable();
            if rest.peek().is_none() {
                if shown.is_some() {
                    Html::default()
                } else {
                    muted(
                        "Make one to let somebody join. Each link lets one person make an account, and works for a week.",
                    )
                }
            } else {
                html! {
                    <Card flush=true><ul class="list">{ for rest.map(|invite| {
                        let title = format!("Made on {}", date(invite.created_at));
                        if invite.used {
                            html! {
                                <Item key={invite.id} icon={icons::MAIL_CHECK} {title} about="It can't be used again."><Pill>{ "Used" }</Pill></Item>
                            }
                        } else {
                            html! {
                                <Item key={invite.id} icon={icons::MAIL} {title} about={format!("Works until {}.", date(invite.expires_at))}>
                                    <Pill tone={Tone::Info}>{ "Not used yet" }</Pill>
                                    <Button size={Size::Small} on_click={ask_to_cancel(invite)}>{ "Cancel…" }</Button>
                                </Item>
                            }
                        }
                    }) }</ul></Card>
                }
            }
        }
    };
    let new = link.as_ref().map(|(id, link)| {
        let invite = match &list.state {
            Load::Done(invites) => invites.iter().find(|invite| invite.id == *id),
            _ => None,
        };
        html! {
            <Card class="roomy tinted"><Stack>
                <div class="stacked">
                    { subheading("Send this link to one person") }
                    { small("Copy it now, because we can't show it again. It works for whoever uses it first, for a week.") }
                </div>
                <Field label="Invite link" hide_label=true>
                    <div class="ask">
                        <TextInput size={Size::Large} readonly=true value={link.clone()} />
                        <CopyButton size={Size::Large} variant={ButtonVariant::Primary} value={link.clone()}>{ "Copy link" }</CopyButton>
                    </div>
                </Field>
                if let Some(invite) = invite.filter(|invite| !invite.used) {
                    <Cluster><Button size={Size::Small} on_click={ask_to_cancel(invite)}>{ "Cancel this invite…" }</Button></Cluster>
                }
            </Stack></Card>
        }
    });
    let keep = {
        let cancelling = cancelling.clone();
        Callback::from(move |()| cancelling.set(None))
    };
    html! {
        <section class="group">
            <div class="between">
                { subheading("Invites") }
                <Button icon={icons::PLUS} loading={*busy && cancelling.is_none()} on_click={create}>{ "Make an invite" }</Button>
            </div>
            <ProblemAlert problem={(*problem).clone()} />
            { for new }
            { body }
            <ConfirmDialog open={cancelling.is_some()} title="Cancel this invite?" confirm_label="Cancel invite" cancel_label="Keep it" danger=true busy={*busy} on_confirm={cancel_invite} on_cancel={keep}>
                { "Its link will stop working. You can always make another." }
            </ConfirmDialog>
        </section>
    }
}
