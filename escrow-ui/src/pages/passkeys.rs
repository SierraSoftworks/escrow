use escrow_api::{Passkey, ProblemCode};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yewi::prelude::*;

use crate::api;
use crate::app::use_session;
use crate::browser::date;
use crate::components::{Load, Page, ProblemAlert, use_load};
use crate::passkey;

#[component]
pub fn Passkeys() -> Html {
    let session = use_session();
    let list = use_load((), |()| api::passkeys());
    let problem = use_state(|| None);
    let adding = use_state(|| false);
    let removing = use_state(|| None::<Passkey>);
    let busy = use_state(|| false);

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
    let remove = {
        let (removing, busy) = (removing.clone(), busy.clone());
        let (problem, reload) = (problem.clone(), list.reload.clone());
        Callback::from(move |()| {
            let Some(passkey) = (*removing).clone() else {
                return;
            };
            let (removing, busy) = (removing.clone(), busy.clone());
            let (problem, reload) = (problem.clone(), reload.clone());
            busy.set(true);
            problem.set(None);
            spawn_local(async move {
                match api::remove_passkey(&passkey.id).await {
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
            html! { <Loading label="Getting your passkeys" layout={LoadingLayout::Block} /> }
        }
        Load::Failed(problem) => html! {
            <ErrorState title="We couldn't get your passkeys" on_retry={list.reload.clone()}>{ problem.message.clone() }</ErrorState>
        },
        Load::Done(passkeys) => html! {
            <>
                if passkeys.len() == 1 {
                    <Alert tone={Tone::Warn} title="You have only one passkey">
                        { if passkeys[0].synced {
                            "If you lose it, nobody can get you back in. Add another one, for example on your phone."
                        } else {
                            "It's only on one device. If you lose that device, nobody can get you back in. Add another one, for example on your phone."
                        } }
                    </Alert>
                }
                { for passkeys.iter().enumerate().map(|(index, passkey)| {
                    let removing = removing.clone();
                    let chosen = passkey.clone();
                    html! {
                        <Card key={passkey.id.clone()} title={format!("Passkey {}", index + 1)} level={2} actions={html! {
                            if passkeys.len() > 1 {
                                <Button size={Size::Small} on_click={move |_| removing.set(Some(chosen.clone()))}>{ "Remove…" }</Button>
                            }
                        }}>
                            { format!("Added on {}. ", date(passkey.created_at)) }
                            { passkey.last_used_at.map_or_else(|| "Not used yet. ".into(), |at| format!("Last used on {}. ", date(at))) }
                            { if passkey.synced { "Backed up by your password manager or phone." } else { "Only on the device that made it." } }
                        </Card>
                    }
                }) }
            </>
        },
    };
    let cancel = {
        let removing = removing.clone();
        Callback::from(move |()| removing.set(None))
    };
    html! {
        <Page title="Passkeys" narrow=true>
            <PageHeader title="Passkeys" subtitle="These are how you sign in. A second one means that losing a device doesn't lock you out." actions={html! {
                <Button variant={ButtonVariant::Primary} icon={icons::PLUS} loading={*adding} on_click={add}>{ "Add a passkey" }</Button>
            }} />
            <ProblemAlert problem={(*problem).clone()} />
            { body }
            <ConfirmDialog open={removing.is_some()} title="Remove this passkey?" confirm_label="Remove passkey" danger=true busy={*busy} on_confirm={remove} on_cancel={cancel}>
                { "You won't be able to sign in with it any more. Your seals aren't affected." }
            </ConfirmDialog>
        </Page>
    }
}
