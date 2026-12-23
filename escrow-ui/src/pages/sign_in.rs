use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::Redirect;
use yewi::prelude::*;

use crate::app::{Route, use_session};
use crate::components::{Page, ProblemAlert};
use crate::passkey;

/// The page at `/sign-in`, which moves on once there is an account.
#[component]
pub fn SignInPage() -> Html {
    if use_session().me.is_some() {
        html! { <Redirect<Route> to={Route::Home} /> }
    } else {
        html! { <SignIn /> }
    }
}

#[component]
pub fn SignIn() -> Html {
    let session = use_session();
    let busy = use_state(|| false);
    let problem = use_state(|| None);
    let token = use_state(String::new);
    let setup = session.info.setup_required;

    let go = {
        let (busy, problem, token) = (busy.clone(), problem.clone(), token.clone());
        let set_me = session.set_me.clone();
        Callback::from(move |()| {
            if *busy {
                return;
            }
            let (busy, problem, set_me) = (busy.clone(), problem.clone(), set_me.clone());
            let token = token.trim().to_owned();
            busy.set(true);
            problem.set(None);
            spawn_local(async move {
                let result = if setup {
                    passkey::create_first_account(token).await
                } else {
                    passkey::sign_in().await
                };
                busy.set(false);
                match result {
                    Ok(me) => set_me.emit(Some(me)),
                    Err(err) => problem.set(Some(err)),
                }
            });
        })
    };
    let on_click = go.reform(|_: MouseEvent| ());
    let on_submit = go.reform(|event: SubmitEvent| event.prevent_default());

    if setup {
        return html! {
            <Page title="Set up" narrow=true>
                <PageHeader title="Set up Escrow" subtitle="You're the first one here. Make your account, and only you will be able to seal things on this site." />
                <Card>
                    <form onsubmit={on_submit}><Stack>
                        <ProblemAlert problem={(*problem).clone()} />
                        <Field label="Setup code" hint="It's in the file called “setup-token” in the server's data folder.">
                            <TextInput mono=true autocomplete="off" value={(*token).clone()} on_input={let token = token.clone(); move |text| token.set(text)} />
                        </Field>
                        <Cluster><Button kind={ButtonKind::Submit} variant={ButtonVariant::Primary} icon={icons::USER_PLUS} loading={*busy} disabled={token.trim().is_empty()}>{ "Create my account" }</Button></Cluster>
                        <Text size={TextSize::Sm} color={TextColor::Muted}>{ "There's no password. Your device will ask for your face, fingerprint or PIN." }</Text>
                    </Stack></form>
                </Card>
            </Page>
        };
    }
    html! {
        <Page title="Sign in" narrow=true>
            <PageHeader title="Sign in to Escrow" subtitle="There's no password, and we don't ask who you are." />
            <Card>
                <Stack>
                    <ProblemAlert problem={(*problem).clone()} />
                    <Cluster><Button variant={ButtonVariant::Primary} size={Size::Large} icon={icons::FINGERPRINT_PATTERN} loading={*busy} {on_click}>{ "Sign in with face, fingerprint or PIN" }</Button></Cluster>
                    <Text size={TextSize::Sm} color={TextColor::Muted}>{ "You don't need an account to open a link or check something." }</Text>
                </Stack>
            </Card>
        </Page>
    }
}
