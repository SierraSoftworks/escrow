//! Two short loops that show how Escrow works, for people who have never met anything like it.
//!
//! The stylesheet moves everything, on one clock for each loop. Going to a stage only means drawing
//! it again with the clock set to another time.

use escrow_proof::{Proof, Salt, prove};
use yew::prelude::*;
use yewi::prelude::*;

use crate::components::{Seal, SealSize};

mod guessing;
mod how_it_works;

pub use guessing::Guessing;
pub use how_it_works::HowItWorks;

/// What gets sealed in both loops. It is on everyone's list of wines, so it can be guessed.
const ANSWER: &str = "Malbec";

/// One part of a loop. Its times are in seconds, and match the ones in `_explain.scss`.
#[derive(Debug, PartialEq)]
struct Stage {
    name: &'static str,
    title: &'static str,
    text: &'static str,
    starts: f32,
    /// When it says the most, for people who don't want things to move.
    still: f32,
}

#[derive(Properties, PartialEq)]
struct PlayerProps {
    /// The loop's name in the stylesheet.
    id: &'static str,
    label: &'static str,
    stages: &'static [Stage],
    /// What moves. It is a picture of what the stages say, so screen readers leave it out.
    children: Html,
}

/// Plays a loop, with a button for each stage and one that stops it.
#[component]
fn Player(props: &PlayerProps) -> Html {
    let PlayerProps {
        id, label, stages, ..
    } = *props;
    let held = use_state(|| false);
    // Where the clock was last set, and how often.
    let clock = use_state(|| (stages[0].starts, stages[0].still, 0_u32));
    let (from, still, run) = *clock;

    let hold = {
        let held = held.clone();
        Callback::from(move |_: MouseEvent| held.set(!*held))
    };
    let go = |stage: &'static Stage| {
        let (clock, held) = (clock.clone(), *held);
        Callback::from(move |_: MouseEvent| {
            let from = if held { stage.still } else { stage.starts };
            clock.set((from, stage.still, clock.2.wrapping_add(1)));
        })
    };

    html! {
        <section
            class={classes!("explain", held.then_some("explain--held"))}
            style={format!("--from:-{from}s;--still:-{still}s")}
            aria-label={label}
        >
            <div key={format!("scene-{run}")} class="scene" aria-hidden="true">
                <div class="board">{ props.children.clone() }</div>
            </div>
            <ol key={format!("says-{run}")} class="explain__says">
                { for stages.iter().enumerate().map(|(i, stage)| html! {
                    <li class={format!("{id}-says-{}", i + 1)}><b>{ stage.title }</b>{ stage.text }</li>
                }) }
            </ol>
            <div class="explain__steps">
                { for stages.iter().enumerate().map(|(i, stage)| html! {
                    <button type="button" onclick={go(stage)}>
                        <span class="explain__track"><span key={run} class={format!("{id}-bar-{}", i + 1)} /></span>
                        <span key={format!("name-{run}")} class={format!("{id}-name-{}", i + 1)}>{ stage.name }</span>
                    </button>
                }) }
                <button type="button" class="explain__hold" aria-label={if *held { "Play" } else { "Pause" }} onclick={hold}>
                    <Icon icon={if *held { icons::PLAY } else { icons::PAUSE }} />
                </button>
            </div>
        </section>
    }
}

// ---- Things that are in both --------------------------------------------------------------------

/// What somebody seals when they don't mind people guessing, which is the same for everyone.
fn plain(answer: &str) -> Proof {
    prove(&Salt::NONE, answer.as_bytes())
}

/// The picture of a proof, filling whatever it is in.
fn picture(proof: Proof) -> Html {
    html! { <Seal {proof} size={SealSize::Medium} /> }
}

/// The six words, two to a line, so that they always take up the same room.
fn words(proof: Proof) -> Html {
    let words = proof.words();
    html! {
        <span class="six">
            { for words.as_words().chunks(2).map(|pair| html! { <span>{ pair.join(" ") }</span> }) }
        </span>
    }
}

/// A picture being made: a copy of what goes in slides under the stamp, which leaves the picture and
/// its words behind.
fn make(name: &'static str, from: Html, proof: Proof) -> Html {
    html! {
        <div class={classes!("make", name)}>
            <span class="make__ghost">{ from }</span>
            <span class="make__art">{ picture(proof) }</span>
            <span class="make__words">{ words(proof) }</span>
            <span class="make__stamp"><Icon icon={icons::STAMP} /></span>
        </div>
    }
}

/// A piece of paper with an answer on it.
fn slip(text: impl Into<AttrValue>) -> Html {
    html! { <span class="slip">{ text.into() }</span> }
}

#[derive(Clone, Copy, PartialEq)]
enum Who {
    You,
    Friend,
    Nosy,
}

/// The outline of somebody, from the shoulders up. Their name is on their chest, if there is room for
/// it. The one who guesses wears a hat, so that the colour isn't all there is to tell them apart.
fn person(who: Who, named: bool) -> Html {
    let (class, name) = match who {
        Who::You => ("person person--you", "You"),
        Who::Friend => ("person person--friend", "A friend"),
        Who::Nosy => ("person person--nosy", "Nosy"),
    };
    html! {
        <span {class}>
            <svg viewBox="0 0 100 92">
                <path class="person__body" d="M4 92C4 68 24 58 50 58S96 68 96 92Z" />
                <circle class="person__head" cx="50" cy="31" r="21" />
                if who == Who::Nosy {
                    <path class="person__hat" d="M18 24h64M34 21q0-14 16-14t16 14z" />
                    <path class="person__band" d="M31 18.5h38" />
                }
            </svg>
            if named {
                <b>{ name }</b>
            }
        </span>
    }
}
