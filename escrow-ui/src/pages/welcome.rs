use yew::prelude::*;
use yewi::prelude::*;

use crate::app::Route;
use crate::components::Page;
use crate::explain::{Guessing, HowItWorks};

/// What it is all for, for somebody who has just arrived.
#[component]
pub fn Welcome() -> Html {
    let line = |icon: IconData, text: &'static str| html! { <li><Icon {icon} /><span>{ text }</span></li> };
    html! {
        <Page title="Welcome">
            <div class="welcome">
                <div class="pitch">
                    <Heading level={HeadingLevel::H1} class="pitch__title">{ "Seal it now, " }<br />{ "show it later" }</Heading>
                    <p class="pitch__lead">{ "Lock in a prediction, a document or a photo today. When you show it, anyone can tell it hasn't changed." }</p>
                    <div class="pitch__do">
                        <Button variant={ButtonVariant::Primary} icon={icons::STAMP} href={NavTarget::route(Route::New)}>{ "Seal something" }</Button>
                        <Button icon={icons::SEARCH_CHECK} href={NavTarget::route(Route::Check)}>{ "Check something" }</Button>
                    </div>
                    <ul class="lines">
                        { line(icons::EYE_OFF, "People see that you sealed it, not what it is or who you are.") }
                        { line(icons::USER_ROUND_CHECK, "You don't need an account to seal or check something.") }
                    </ul>
                </div>
                <Card class="roomy"><HowItWorks /></Card>
            </div>
            <div class="guessing">
                <div class="guessing__words">
                    <Heading level={HeadingLevel::H2} class="guessing__title">{ "What if somebody guesses?" }</Heading>
                    <p>{ "If your answer comes from a short list, like wines or football scores, somebody could try them all. Escrow can prevent that by sealing it with a secret number that's too big to guess." }</p>
                </div>
                <Card class="roomy"><Guessing /></Card>
            </div>
        </Page>
    }
}
