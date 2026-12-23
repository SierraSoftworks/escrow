use escrow_api::Problem;
use yew::prelude::*;
use yewi::prelude::*;

use crate::app::use_session;
use crate::components::{Load, Page, Width};
use crate::pages::invites::Invites;
use crate::pages::passkeys::Passkeys;

/// Everything about somebody's account. Only administrators can invite people.
#[component]
pub fn Account() -> Html {
    let session = use_session();
    let can_invite =
        session.info.accepts_invites() && session.me.as_ref().is_some_and(|me| me.admin);
    html! {
        <Page title="Your account" width={Width::Middle}>
            <Stack gap={Space::Xxl}>
                <PageHeader title="Your account" subtitle={if can_invite { "How you get in, and who you've invited." } else { "How you get in." }} />
                <Passkeys />
                if can_invite { <Invites /> }
            </Stack>
        </Page>
    }
}

/// Signs somebody out here if the server says that they are.
#[hook]
pub fn use_sign_out_when_expired<T: 'static>(state: &Load<T>) {
    let set_me = use_session().set_me;
    use_effect_with(state.clone(), move |state| {
        if let Load::Failed(Problem { code, .. }) = state
            && *code == escrow_api::ProblemCode::SignInRequired
        {
            set_me.emit(None);
        }
    });
}

#[derive(Properties, PartialEq)]
pub struct ItemProps {
    pub icon: IconData,
    pub title: AttrValue,
    pub about: AttrValue,
    /// Its state, and what can be done to it.
    #[prop_or_default]
    pub children: Html,
}

/// One line of a list on the page.
#[component]
pub fn Item(props: &ItemProps) -> Html {
    html! {
        <li class="row">
            <span class="mark"><Icon icon={props.icon} /></span>
            <div class="row__text"><h3 class="title">{ props.title.clone() }</h3><span class="dim">{ props.about.clone() }</span></div>
            <div class="row__do">{ props.children.clone() }</div>
        </li>
    }
}
