//! The frame around every page, and what they share.

use escrow_api::{Me, ServerInfo};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::{BrowserRouter, Redirect, Routable, use_navigator, use_route};
use yewi::prelude::*;

use crate::api;
use crate::browser::window;
use crate::components::{Load, NotFound, Shared, use_load};
use crate::pages::account::Account;
use crate::pages::check::Check;
use crate::pages::home::Home;
use crate::pages::join::Join;
use crate::pages::new::New;
use crate::pages::permalink::{Permalink, Standalone};
use crate::pages::returned::Returned;
use crate::pages::seal::SealDetail;
use crate::pages::sealed::{Sealed, SealedPage};
use crate::pages::sign_in::{SignIn, SignInPage};

#[derive(Debug, Clone, PartialEq, Routable)]
pub enum Route {
    #[at("/")]
    Home,
    #[at("/new")]
    New,
    #[at("/new/sealed")]
    Sealed,
    #[at("/seals/:words")]
    Seal { words: String },
    #[at("/p/:words")]
    Permalink { words: String },
    #[at("/p/:words/:proof")]
    FullPermalink { words: String, proof: String },
    /// A seal that no server has a record of, so the link says everything there is to say.
    #[at("/s/:proof")]
    Standalone { proof: String },
    /// What those links were like at first, which people still have.
    #[at("/s/:words/:proof")]
    OldStandalone { words: String, proof: String },
    #[at("/check")]
    Check,
    #[at("/sign-in")]
    SignIn,
    /// The identity provider has this address, so it can't change.
    #[at("/sign-in/return")]
    Returned,
    /// The invite itself comes after a `#`, which browsers never send to a server.
    #[at("/join")]
    Join,
    #[at("/account")]
    Account,
    /// Two pages that [`Self::Account`] replaced, which people may have saved.
    #[at("/passkeys")]
    Passkeys,
    #[at("/invites")]
    Invites,
    #[not_found]
    #[at("/not-found")]
    NotFound,
}

/// What every page can see: the server, who is signed in, and the seal that was just made.
#[derive(Clone, PartialEq)]
pub struct Session {
    pub info: ServerInfo,
    pub me: Option<Me>,
    pub set_me: Callback<Option<Me>>,
    pub sealed: Option<Shared<Sealed>>,
    pub set_sealed: Callback<Option<Shared<Sealed>>>,
}

impl Session {
    /// Whether leaving now would lose the only copy of a key.
    pub fn key_at_risk(&self) -> bool {
        self.sealed.as_ref().is_some_and(|sealed| sealed.at_risk)
    }
}

#[hook]
pub fn use_session() -> Session {
    use_context::<Session>().expect("pages are always inside the app")
}

#[component]
pub fn App() -> Html {
    let start = use_load((), |()| async {
        Ok((api::info().await?, api::me().await?))
    });
    match &start.state {
        Load::Loading => html! { <Loading label="Opening Escrow" layout={LoadingLayout::Block} /> },
        Load::Failed(problem) => html! {
            <ErrorState title="We can't open Escrow" on_retry={start.reload.clone()}>{ problem.message.clone() }</ErrorState>
        },
        Load::Done(ready) => html! { <Ready info={ready.0.clone()} me={ready.1.clone()} /> },
    }
}

#[derive(Properties, PartialEq)]
struct ReadyProps {
    info: ServerInfo,
    me: Option<Me>,
}

#[component]
fn Ready(props: &ReadyProps) -> Html {
    let me = use_state(|| props.me.clone());
    let setup_required = use_state(|| props.info.setup_required);
    let sealed = use_state(|| None);
    let session = Session {
        info: ServerInfo {
            setup_required: *setup_required,
            ..props.info.clone()
        },
        me: (*me).clone(),
        set_me: {
            let sealed = sealed.clone();
            Callback::from(move |next: Option<Me>| {
                match next {
                    Some(_) => setup_required.set(false),
                    None => sealed.set(None),
                }
                me.set(next);
            })
        },
        sealed: (*sealed).clone(),
        set_sealed: Callback::from(move |next| sealed.set(next)),
    };

    use_effect_with(session.key_at_risk(), |&at_risk| {
        let warn = at_risk.then(|| {
            Closure::<dyn Fn(web_sys::Event)>::new(|event: web_sys::Event| event.prevent_default())
        });
        window().set_onbeforeunload(warn.as_ref().map(|warn| warn.as_ref().unchecked_ref()));
        move || {
            window().set_onbeforeunload(None);
            drop(warn);
        }
    });

    html! {
        <ContextProvider<Session> context={session}>
            <BrowserRouter><Frame /></BrowserRouter>
        </ContextProvider<Session>>
    }
}

#[component]
fn Frame() -> Html {
    let session = use_session();
    let route = use_route::<Route>().unwrap_or(Route::NotFound);

    // Going back in the browser must not lose a key that hasn't been saved.
    if session.key_at_risk() && route != Route::Sealed {
        return html! { <AppShell bar={html! { <AppBar class="bar" brand={brand()} /> }}><SealedPage /></AppShell> };
    }
    html! {
        <AppShell bar={html! { <Bar current={route.clone()} /> }}>{ page(route) }</AppShell>
    }
}

fn page(route: Route) -> Html {
    match route {
        Route::Home => html! { <Home /> },
        Route::New => html! { <Private unless_set_up=true><New /></Private> },
        Route::Sealed => html! { <SealedPage /> },
        Route::Seal { words } => {
            html! { <Private><SealDetail key={words.clone()} words={words.clone()} /></Private> }
        }
        Route::Permalink { words } => {
            html! { <Permalink key={words.clone()} words={words.clone()} /> }
        }
        Route::FullPermalink { words, proof } => {
            html! { <Permalink key={format!("{words}/{proof}")} words={words.clone()} proof={proof.clone()} /> }
        }
        Route::Standalone { proof } => {
            html! { <Standalone key={proof.clone()} link={format!("/s/{proof}")} /> }
        }
        Route::OldStandalone { words, proof } => {
            html! { <Standalone key={format!("{words}/{proof}")} link={format!("/s/{words}/{proof}")} /> }
        }
        Route::Check => html! { <Check /> },
        Route::SignIn => html! { <SignInPage /> },
        Route::Returned => html! { <Returned /> },
        Route::Join => html! { <Join /> },
        Route::Account => html! { <Private><Account /></Private> },
        Route::Passkeys | Route::Invites => html! { <Redirect<Route> to={Route::Account} /> },
        Route::NotFound => html! { <NotFound /> },
    }
}

#[derive(Properties, PartialEq)]
struct PrivateProps {
    /// Lets everybody in, once the server has its first account.
    #[prop_or_default]
    unless_set_up: bool,
    children: Html,
}

/// Asks for a sign-in first if there isn't one, and then carries on to the page.
#[component]
fn Private(props: &PrivateProps) -> Html {
    let Session { info, me, .. } = use_session();
    let open = props.unless_set_up && !info.setup_required;
    // The page stays as it is when they sign in on it, so they don't lose what they wrote.
    if me.is_some() || open {
        props.children.clone()
    } else {
        html! { <SignIn /> }
    }
}

fn brand() -> Html {
    html! {
        <AppBarBrand href={NavTarget::route(Route::Home)} logo={html! { <Icon icon={icons::STAMP} /> }}>{ "Escrow" }</AppBarBrand>
    }
}

#[derive(Properties, PartialEq)]
struct BarProps {
    current: Route,
}

#[component]
fn Bar(props: &BarProps) -> Html {
    let session = use_session();
    let navigator = use_navigator().expect("the bar is always inside a router");
    if session.key_at_risk() {
        return html! { <AppBar class="bar" brand={brand()} /> };
    }

    let link = |route: Route, text: &'static str| {
        let here = props.current == route;
        html! {
            <Link class="bar__page" href={NavTarget::route(route)}
                attrs={if here { attrs! { "aria-current" => "page" } } else { Attrs::default() }}>{ text }</Link>
        }
    };
    let sign_out = {
        let set_me = session.set_me.clone();
        let sealing = props.current == Route::New;
        Callback::from(move |_: MouseEvent| {
            let (set_me, navigator) = (set_me.clone(), navigator.clone());
            spawn_local(async move {
                // If it fails they are still signed in, and the page goes on saying so.
                if api::sign_out().await.is_ok() {
                    set_me.emit(None);
                    // That page would go on showing whoever is next what they were writing.
                    if sealing {
                        navigator.push(&Route::Home);
                    }
                }
            });
        })
    };
    let actions = if session.me.is_some() {
        html! {
            <>
                <Button class="bar__new" variant={ButtonVariant::Primary} icon={icons::PLUS} href={NavTarget::route(Route::New)}><span>{ "New seal" }</span></Button>
                <MenuButton label="Account menu" icon={icons::CIRCLE_USER_ROUND} icon_only=true caret=false variant={ButtonVariant::Subtle} placement={Placement::BottomEnd}>
                    <MenuItem icon={icons::KEY_ROUND} href={NavTarget::route(Route::Account)}>{ "Your account" }</MenuItem>
                    <MenuItem icon={icons::LOG_OUT} on_select={sign_out}>{ "Sign out" }</MenuItem>
                </MenuButton>
            </>
        }
    } else {
        html! { <Button size={Size::Small} href={NavTarget::route(Route::SignIn)}>{ "Sign in" }</Button> }
    };
    html! {
        <AppBar class="bar" brand={brand()} {actions}>
            <div class="bar__pages">
                if session.me.is_some() {
                    { link(Route::Home, "My seals") }
                }
                { link(Route::Check, "Check") }
            </div>
        </AppBar>
    }
}
