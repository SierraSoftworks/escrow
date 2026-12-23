//! Where the identity provider sends people back to.

use escrow_api::{Problem, ProblemCode, SignUps, StartRegistration, StartSingleSignOn};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::{Redirect, Routable};
use yewi::prelude::*;

use crate::api::{self, problem};
use crate::app::{Route, use_session};
use crate::browser::window;
use crate::components::{Page, ProblemAlert};
use crate::pages::sign_in::{Entry, SsoButton, use_door};
use crate::sso;

#[derive(Clone, PartialEq)]
enum Progress {
    Working,
    Done(Route),
    Failed { problem: Problem, came_from: String },
}

#[component]
pub fn Returned() -> Html {
    let session = use_session();
    let door = use_door();
    let progress = use_state(|| Progress::Working);
    let sso = session.info.single_sign_on.clone();
    let name = sso.as_ref().map_or("that", |sso| &sso.name).to_owned();

    {
        let (progress, set_me, name) = (progress.clone(), session.set_me.clone(), name.clone());
        use_effect_with((), move |()| {
            let Some(back) = sso::arrive() else {
                progress.set(Progress::Done(Route::Home));
                return;
            };
            spawn_local(async move {
                let result = match &back.answer {
                    Some(answer) => api::finish_single_sign_on(answer).await,
                    None => Err(problem(format!(
                        "You didn't finish signing in with {name}."
                    ))),
                };
                match result {
                    Ok(me) => {
                        set_me.emit(Some(me));
                        progress.set(Progress::Done(next(&back.came_from)));
                    }
                    Err(problem) => progress.set(Progress::Failed {
                        problem,
                        came_from: back.came_from,
                    }),
                }
            });
        });
    }

    match &*progress {
        Progress::Working => {
            html! { <Loading label="Signing you in" layout={LoadingLayout::Block} /> }
        }
        Progress::Done(route) => html! { <Redirect<Route> to={route.clone()} /> },
        Progress::Failed { problem, came_from } => {
            // They are new, and could simply join.
            let can_join = problem.code == ProblemCode::NotFound
                && session.info.single_sign_on_sign_ups() == SignUps::Open;
            let create = Entry::Sso(StartSingleSignOn {
                create: Some(StartRegistration::default()),
            });
            let again = {
                let came_from = came_from.clone();
                Callback::from(move |_: MouseEvent| {
                    let _ = window().location().replace(&came_from);
                })
            };
            html! {
                <Page title="Sign in" narrow=true>
                    <PageHeader title={format!("Signing in with {name}")} />
                    <ProblemAlert problem={door.problem.clone().or_else(|| Some(problem.clone()))} />
                    <Cluster>
                        <Button variant={ButtonVariant::Primary} on_click={again}>{ "Go back" }</Button>
                        if can_join {
                            <SsoButton door={door.clone()} entry={create}>{ format!("Create my account with {name}") }</SsoButton>
                        }
                    </Cluster>
                </Page>
            }
        }
    }
}

/// Carries on to the page they wanted, unless it was only a way to get in.
fn next(came_from: &str) -> Route {
    let path = came_from.split('#').next().unwrap_or_default();
    match Route::recognize(path) {
        None | Some(Route::SignIn | Route::Returned | Route::Join | Route::NotFound) => Route::Home,
        Some(route) => route,
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("/new", Route::New)]
    #[case("/passkeys", Route::Passkeys)]
    #[case("/join#secret", Route::Home)]
    #[case("/sign-in", Route::Home)]
    #[case("/sign-in/return", Route::Home)]
    #[case("//example.com", Route::Home)]
    #[case("", Route::Home)]
    fn people_carry_on_where_they_were(#[case] came_from: &str, #[case] expected: Route) {
        assert_eq!(next(came_from), expected);
    }
}
