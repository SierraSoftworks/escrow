//! Where the identity provider sends people back to.

use escrow_api::{Problem, ProblemCode, SignUps, StartRegistration, StartSingleSignOn};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::{Redirect, Routable};
use yewi::prelude::*;

use crate::api::{self, problem};
use crate::app::{Route, use_session};
use crate::browser::window;
use crate::components::Notice;
use crate::pages::sign_in::{DoorButton, Entry, use_door};
use crate::sso;

#[derive(Clone, PartialEq)]
enum Progress {
    Working,
    Done(Route),
    Failed {
        problem: Problem,
        came_from: String,
        /// They turned back, so nothing went wrong.
        cancelled: bool,
    },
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
                let cancelled = back.answer.is_none();
                let result = match &back.answer {
                    Some(answer) => api::finish_single_sign_on(answer).await,
                    None => Err(problem(format!(
                        "You didn't finish signing in with {name}. Nothing has changed."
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
                        cancelled,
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
        Progress::Failed {
            problem,
            came_from,
            cancelled,
        } => {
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
            let (title, tone) = match () {
                () if can_join => ("You're new here", Tone::Neutral),
                () if !cancelled => ("That didn't work", Tone::Danger),
                () if session.me.is_some() => ("It isn't connected yet", Tone::Neutral),
                () => ("You're not signed in yet", Tone::Neutral),
            };
            let problem = door.problem.as_ref().unwrap_or(problem);
            html! {
                <Notice {title} {tone} icon={icons::LOG_IN} alert=true text={html! { { problem.message.clone() } }} actions={html! {
                    <>
                        if can_join {
                            <DoorButton door={door.clone()} entry={create} icon={icons::USER_PLUS} variant={ButtonVariant::Primary}>{ format!("Create my account with {name}") }</DoorButton>
                        }
                        <Button size={Size::Large} variant={if can_join { ButtonVariant::Default } else { ButtonVariant::Primary }} on_click={again}>{ "Go back and try again" }</Button>
                    </>
                }} />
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
    #[case("/account", Route::Account)]
    #[case("/join#secret", Route::Home)]
    #[case("/sign-in", Route::Home)]
    #[case("/sign-in/return", Route::Home)]
    #[case("//example.com", Route::Home)]
    #[case("", Route::Home)]
    fn people_carry_on_where_they_were(#[case] came_from: &str, #[case] expected: Route) {
        assert_eq!(next(came_from), expected);
    }
}
