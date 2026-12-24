use escrow_proof::{Salt, prove};
use jiff::Timestamp;
use yew::prelude::*;
use yewi::prelude::*;

use crate::app::{Route, use_session};
use crate::browser::date;
use crate::components::{Page, Seal, SealSize};

/// What it is all for, for somebody who has just arrived.
#[component]
pub fn Welcome() -> Html {
    let info = use_session().info;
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
                        { line(icons::USER_ROUND_CHECK, if info.anonymous_seals {
                            "You don't need an account to seal or check something."
                        } else {
                            "You don't need an account to check something."
                        }) }
                    </ul>
                </div>
                <Demo />
            </div>
        </Page>
    }
}

const EXAMPLE: &str = "Northfield will win 2-1";

/// One part of the loop. Its times are in seconds, and match the ones in `_welcome.scss`.
#[derive(Clone, Copy, PartialEq)]
struct Stage {
    name: &'static str,
    title: &'static str,
    text: &'static str,
    starts: f32,
    /// When it says the most, for people who don't want things to move.
    still: f32,
}

const STAGES: [Stage; 3] = [
    Stage {
        name: "Seal",
        title: "You seal it",
        text: "Text, a photo or any file. Nobody else can see what it is.",
        starts: 0.0,
        still: 3.2,
    },
    Stage {
        name: "Share",
        title: "You share its picture and words",
        text: "They belong to exactly what you sealed. Change one letter and both change.",
        starts: 3.9,
        still: 6.0,
    },
    Stage {
        name: "Open",
        title: "You open it when you're ready",
        text: "Everyone with your link sees it, and sees that it never changed.",
        starts: 7.5,
        still: 10.0,
    },
];

/// Shows how it works, over and over. The stylesheet moves everything, on one clock, so going to a
/// stage only means drawing it again with the clock set to another time.
#[component]
fn Demo() -> Html {
    let example = use_memo((), |()| {
        prove(&Salt::from_bytes([7; 32]), EXAMPLE.as_bytes())
    });
    let held = use_state(|| false);
    // Where the clock was last set, and how often.
    let clock = use_state(|| (0.0, STAGES[1].still, 0_u32));
    let (from, still, run) = *clock;

    let hold = {
        let held = held.clone();
        Callback::from(move |_: MouseEvent| held.set(!*held))
    };
    let go = |stage: Stage| {
        let (clock, held) = (clock.clone(), *held);
        Callback::from(move |_: MouseEvent| {
            let from = if held { stage.still } else { stage.starts };
            clock.set((from, stage.still, clock.2.wrapping_add(1)));
        })
    };
    let on = |day: &str| day.parse::<Timestamp>().map(date).unwrap_or_default();

    html! {
        <Card class="roomy">
            <section class={classes!("demo", held.then_some("demo--held"))} style={format!("--from:-{from}s;--still:-{still}s")} aria-label="How it works">
                <div key={format!("head-{run}")} class="demo__head" aria-hidden="true">
                    <div>
                        <b>{ "Cup final prediction" }</b>
                        <div class="swap">
                            <span class="during-1">{ "Not sealed yet" }</span>
                            <span class="during-2">{ format!("Sealed on {}", on("2026-06-03T12:00:00Z")) }</span>
                            <span class="during-3">{ format!("Opened on {}", on("2026-06-14T12:00:00Z")) }</span>
                        </div>
                    </div>
                    <div class="swap swap--end">
                        <Pill class="during-1">{ "Only you" }</Pill>
                        <Pill class="during-2" tone={Tone::Info}>{ "Sealed" }</Pill>
                        <Pill class="during-3" tone={Tone::Ok}>{ "Opened" }</Pill>
                    </div>
                </div>
                <div key={format!("scene-{run}")} class="scene" aria-hidden="true"><div class="scene__middle">
                    <div class="typing">
                        <span class="typing__label">{ "Your prediction" }</span>
                        <div class="typing__box">
                            <span class="typing__caret" />
                            { for EXAMPLE.chars().enumerate().map(|(i, letter)| html! { <span class="typing__key" style={format!("--key:{i}")}>{ letter }</span> }) }
                        </div>
                    </div>
                    <div class="result">
                        <div class="result__note">{ EXAMPLE }<span class="result__tick"><Icon icon={icons::CHECK} /></span></div>
                        <div class="result__seal"><Seal proof={*example} size={SealSize::Huge} /></div>
                        <div class="result__words">{ example.words().spaced() }</div>
                    </div>
                </div></div>
                <ol key={format!("says-{run}")} class="demo__says swap">
                    { for STAGES.iter().enumerate().map(|(i, stage)| html! {
                        <li class={format!("during-{}", i + 1)}><b>{ stage.title }</b>{ stage.text }</li>
                    }) }
                </ol>
                <div class="demo__steps">
                    { for STAGES.iter().enumerate().map(|(i, stage)| html! {
                        <button type="button" onclick={go(*stage)}>
                            <span class="demo__track"><span key={run} class={format!("demo__bar demo__bar--{}", i + 1)} /></span>
                            <span key={format!("name-{run}")} class={format!("demo__name--{}", i + 1)}>{ stage.name }</span>
                        </button>
                    }) }
                    <button type="button" class="demo__hold" aria-label={if *held { "Play" } else { "Pause" }} onclick={hold}>
                        <Icon icon={if *held { icons::PLAY } else { icons::PAUSE }} />
                    </button>
                </div>
            </section>
        </Card>
    }
}
