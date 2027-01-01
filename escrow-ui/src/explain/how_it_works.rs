use yew::prelude::*;
use yewi::prelude::*;

use super::{ANSWER, Player, Stage, Who, make, person, picture, plain, slip, words};

/// The answer with its last letter changed.
const CHANGED: (&str, &str) = ("Malbe", "k");

const STAGES: [Stage; 4] = [
    Stage {
        name: "Same",
        title: "The same answer makes the same picture",
        text: "It doesn't matter who does it. Change one letter, and it's a completely different picture.",
        starts: 0.0,
        still: 11.2,
    },
    Stage {
        name: "Share",
        title: "Share the picture, keep the answer",
        text: "Your friend gets the picture and its six words. They don't show what your answer is.",
        starts: 11.6,
        still: 19.2,
    },
    Stage {
        name: "Wait",
        title: "Wait as long as you like",
        text: "You've still got your answer, and your friend's still got the picture.",
        starts: 19.6,
        still: 23.6,
    },
    Stage {
        name: "Check",
        title: "Show your answer, and they can check it",
        text: "Your friend makes the picture again. It matches the one they kept, so you didn't change your answer.",
        starts: 26.0,
        still: 33.8,
    },
];

const LATER: [&str; 4] = [
    "An hour later",
    "A day later",
    "A week later",
    "A month later",
];

/// Shows what a seal is for: a picture that only one answer makes, which can be shared before the
/// answer is.
#[component]
pub fn HowItWorks() -> Html {
    let (proof, other) = (plain(ANSWER), plain(&format!("{}{}", CHANGED.0, CHANGED.1)));
    let changed = || html! { <span class="slip">{ CHANGED.0 }<mark>{ CHANGED.1 }</mark></span> };
    let row = |class: &'static str, who: Who, answer: Html| {
        html! {
            <div class={classes!("row-in", class)}>
                { person(who, false) }
                { answer }
                <Icon icon={icons::ARROW_RIGHT} />
            </div>
        }
    };

    html! {
        <Player id="how" label="How it works" stages={&STAGES[..]}>
            <div>
                { row("how-row-1", Who::You, slip(ANSWER)) }
                { make("make--side how-make-1", slip(ANSWER), proof) }
                { row("how-row-2", Who::Friend, slip(ANSWER)) }
                { make("make--side how-make-2", slip(ANSWER), proof) }
                <span class="badge badge--ok how-equal"><Icon icon={icons::EQUAL} /></span>
                { row("how-row-3", Who::You, changed()) }
                { make("make--side how-make-3", changed(), other) }
                <span class="badge badge--no how-unequal"><Icon icon={icons::EQUAL_NOT} /></span>
            </div>
            <div class="how-duo">
                <div class="left">{ person(Who::You, true) }</div>
                <div class="right">{ person(Who::Friend, true) }</div>
                <div class="how-sent">{ slip(ANSWER) }</div>
                <div class="how-mine">{ slip(ANSWER) }<span class="badge how-lock"><Icon icon={icons::LOCK} /></span></div>
                <div class="kept how-copy">{ picture(proof) }{ words(proof) }</div>
                { make("how-make-4", slip(ANSWER), proof) }
                <div class="how-clock">
                    <svg viewBox="-36 -36 72 72">
                        <circle r="33" />
                        <path d="M0-27v4M27 0h-4M0 27v-4M-27 0h4" />
                        <path class="how-hours" d="M0 0V-13" />
                        <path class="how-minutes" d="M0 0V-20" />
                    </svg>
                </div>
                { for LATER.iter().enumerate().map(|(i, later)| html! { <b class={format!("how-later how-later-{}", i + 1)}>{ *later }</b> }) }
                { make("how-make-5", slip(ANSWER), proof) }
                <span class="badge badge--ok how-match"><Icon icon={icons::CHECK} /></span>
            </div>
        </Player>
    }
}
