use escrow_api::{Identity, Passkey};
use gloo_timers::future::TimeoutFuture;
use jiff::Timestamp;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yewi::prelude::*;

use crate::api;
use crate::app::use_session;
use crate::browser::date;
use crate::components::{Load, ProblemAlert, subheading, use_load};
use crate::pages::account::{Item, use_sign_out_when_expired};
use crate::{passkey, sso};

#[derive(Clone, PartialEq)]
enum Way {
    Passkey(Passkey),
    Identity(Identity),
}

/// The part of the account page about getting in.
#[component]
pub fn Passkeys() -> Html {
    let session = use_session();
    let list = use_load((), |()| async {
        Ok((api::passkeys().await?, api::identities().await?))
    });
    let problem = use_state(|| None);
    let adding = use_state(|| false);
    let removing = use_state(|| None::<Way>);
    let linking = use_state(|| false);
    let provider = session
        .info
        .single_sign_on
        .as_ref()
        .map(|sso| sso.name.clone());
    let busy = use_state(|| false);

    use_sign_out_when_expired(&list.state);

    let add = {
        let (adding, problem, reload) = (adding.clone(), problem.clone(), list.reload.clone());
        Callback::from(move |_: MouseEvent| {
            let (adding, problem, reload) = (adding.clone(), problem.clone(), reload.clone());
            adding.set(true);
            problem.set(None);
            spawn_local(async move {
                match passkey::add().await {
                    Ok(()) => reload.emit(()),
                    Err(err) => problem.set(Some(err)),
                }
                adding.set(false);
            });
        })
    };
    let link = {
        let (linking, problem) = (linking.clone(), problem.clone());
        Callback::from(move |_: MouseEvent| {
            let (linking, problem) = (linking.clone(), problem.clone());
            linking.set(true);
            problem.set(None);
            spawn_local(async move {
                match sso::link().await {
                    // The page is about to go. If it doesn't, they can try again.
                    Ok(()) => TimeoutFuture::new(10_000).await,
                    Err(err) => problem.set(Some(err)),
                }
                linking.set(false);
            });
        })
    };
    let remove = {
        let (removing, busy) = (removing.clone(), busy.clone());
        let (problem, reload) = (problem.clone(), list.reload.clone());
        Callback::from(move |()| {
            let Some(way) = (*removing).clone() else {
                return;
            };
            let (removing, busy) = (removing.clone(), busy.clone());
            let (problem, reload) = (problem.clone(), reload.clone());
            busy.set(true);
            problem.set(None);
            spawn_local(async move {
                let removed = match way {
                    Way::Passkey(passkey) => api::remove_passkey(&passkey.id).await,
                    Way::Identity(identity) => api::remove_identity(identity.id).await,
                };
                match removed {
                    Ok(()) => reload.emit(()),
                    Err(err) => problem.set(Some(err)),
                }
                busy.set(false);
                removing.set(None);
            });
        })
    };

    let body = match &list.state {
        Load::Loading => {
            html! { <Loading label="Getting your ways to sign in" layout={LoadingLayout::Block} /> }
        }
        Load::Failed(problem) => html! {
            <ErrorState title="We couldn't get your ways to sign in" on_retry={list.reload.clone()}>{ problem.message.clone() }</ErrorState>
        },
        Load::Done(ways) => {
            let (passkeys, identities) = &**ways;
            let usable = identities.iter().filter(|identity| identity.usable).count();
            let last = passkeys.len() + usable == 1;
            let remove_button = |way: Way| {
                let removing = removing.clone();
                html! { <Button size={Size::Small} on_click={move |_| removing.set(Some(way.clone()))}>{ "Remove…" }</Button> }
            };
            let mut warning = None;
            if last && usable == 0 {
                let why = if passkeys[0].synced {
                    "You have only one passkey. If you lose it, nobody can get you back in."
                } else {
                    "Your only passkey is on one device. If you lose that device, nobody can get you back in."
                };
                warning = Some(match &provider {
                    Some(name) => {
                        format!(
                            "{why} Add another one, for example on your phone, or connect {name}."
                        )
                    }
                    None => format!("{why} Add another one, for example on your phone."),
                });
            } else if let Some(name) = provider.as_ref().filter(|_| last) {
                warning = Some(format!(
                    "You can only sign in with {name}. If you lose your {name} account, nobody can get you back in. Add a passkey as well."
                ));
            }
            html! {
                <>
                    if let Some(warning) = warning {
                        <Alert tone={Tone::Warn} title="Add a second way in">{ warning }</Alert>
                    }
                    <Card flush=true><ul class="list">
                        { for passkeys.iter().enumerate().map(|(index, passkey)| html! {
                            <Item key={passkey.id.clone()} icon={icons::FINGERPRINT_PATTERN} title={format!("Passkey {}", index + 1)}
                                about={format!("{}{}", added(passkey.created_at, passkey.last_used_at), if passkey.synced { "Backed up by your password manager or phone." } else { "Only on the device that made it." })}>
                                if !(last && usable == 0) { { remove_button(Way::Passkey(passkey.clone())) } }
                            </Item>
                        }) }
                        { for identities.iter().map(|identity| {
                            let name = provider.clone().filter(|_| identity.usable);
                            let unusable = if identity.usable { "" } else { "This site doesn't use it any more, so you can't sign in with it." };
                            html! {
                                <Item key={identity.id} icon={icons::LOG_IN} title={name.unwrap_or_else(|| "An earlier service".into())}
                                    about={format!("{}{unusable}", added(identity.created_at, identity.last_used_at))}>
                                    if !(last && identity.usable) { { remove_button(Way::Identity(identity.clone())) } }
                                </Item>
                            }
                        }) }
                        if let Some(name) = provider.as_ref().filter(|_| usable == 0) {
                            <Item icon={icons::LOG_IN} title={name.clone()} about={format!("Not connected. {name} will know that you use this site.")}>
                                <Button size={Size::Small} loading={*linking} on_click={link}>{ format!("Connect {name}") }</Button>
                            </Item>
                        }
                    </ul></Card>
                </>
            }
        }
    };
    let cancel = {
        let removing = removing.clone();
        Callback::from(move |()| removing.set(None))
    };
    let (question, confirm) = match &*removing {
        Some(Way::Identity(_)) => ("Remove this way to sign in?", "Remove it"),
        _ => ("Remove this passkey?", "Remove passkey"),
    };
    html! {
        <section class="group">
            <div class="between">
                { subheading("Ways to sign in") }
                <Button icon={icons::PLUS} loading={*adding} on_click={add}>{ "Add a passkey" }</Button>
            </div>
            <ProblemAlert problem={(*problem).clone()} />
            { body }
            <ConfirmDialog open={removing.is_some()} title={question} confirm_label={confirm} danger=true busy={*busy} on_confirm={remove} on_cancel={cancel}>
                { "You won't be able to sign in with it any more, and anywhere it's signed in now will be signed out. Your seals aren't affected." }
            </ConfirmDialog>
        </section>
    }
}

fn added(at: Timestamp, used: Option<Timestamp>) -> String {
    let used = used.map_or_else(
        || "Not used yet. ".into(),
        |at| format!("Last used on {}. ", date(at)),
    );
    format!("Added on {}. {used}", date(at))
}
