use core::f64::consts::TAU;
use core::fmt::Write;

use escrow_proof::{Proof, Salt, prove};
use yew::prelude::*;
use yewi::prelude::*;

use super::{ANSWER, Player, Stage, Who, make, person, picture, plain, words};
use crate::components::{Seal, SealSize};

const STAGES: [Stage; 4] = [
    Stage {
        name: "Guess",
        title: "Somebody could guess your answer",
        text: "There are only so many wines. They can try each one until it makes the same picture as yours.",
        starts: 0.0,
        still: 10.4,
    },
    Stage {
        name: "Roll",
        title: "So roll a dice first, and seal that too",
        text: "Now they have to try every wine with every number. That's 20 times as many.",
        starts: 11.0,
        still: 18.4,
    },
    Stage {
        name: "Grow",
        title: "Escrow rolls a far bigger number for you",
        text: "There are more numbers it could be than there are atoms in the Milky Way. Nobody can try them all.",
        starts: 26.0,
        still: 37.0,
    },
    Stage {
        name: "Check",
        title: "Your friend can still check it",
        text: "The number is kept with your answer. Show them both later, and they make the same picture.",
        starts: 37.5,
        still: 45.5,
    },
];

/// Wines that somebody might try, in the order that they try them. The stylesheet has a time for
/// each one up to the answer.
const WINES: [&str; 12] = [
    "Merlot",
    "Shiraz",
    "Rioja",
    "Chianti",
    "Cabernet",
    "Barolo",
    "Pinot noir",
    ANSWER,
    "Riesling",
    "Grenache",
    "Zinfandel",
    "Port",
];

const ROLLED: u8 = 14;

/// What the dice shows before it stops.
const TUMBLES: [u8; 6] = [7, 19, 3, 12, 20, 5];

/// A number as big as the ones Escrow picks, which starts with what the dice shows.
const ENORMOUS: [u8; Salt::LEN] = [
    31, 93, 37, 247, 136, 15, 130, 244, 138, 233, 140, 170, 158, 28, 68, 135, 167, 176, 93, 61,
    118, 121, 114, 168, 112, 157, 82, 157, 225, 120, 161, 221,
];

/// The same number, over three lines.
const DIGITS: [&str; 3] = [
    "14186277121156158565270888",
    "76896773656180912114719204",
    "8561022730279163549753821",
];

/// What sealing an answer with a small number gives.
fn rolled(answer: &str, number: u8) -> Proof {
    let mut salt = [0; Salt::LEN];
    salt[Salt::LEN - 1] = number;
    prove(&Salt::from_bytes(salt), answer.as_bytes())
}

/// The answer and the number that it is sealed with, on one piece of paper.
fn pair(number: impl Into<AttrValue>) -> Html {
    html! { <span class="slip slip--pair">{ ANSWER }<i>{ number.into() }</i></span> }
}

/// Something somebody tries: its picture, and what made it.
fn guess(proof: Proof, name: &str, number: Option<u8>) -> Html {
    html! {
        <li>
            <Seal {proof} size={SealSize::Small} />
            <span>{ name.to_owned() }</span>
            if let Some(number) = number {
                <i>{ number }</i>
            }
            <Icon icon={if number.is_none() && name == ANSWER { icons::CHECK } else { icons::X }} />
        </li>
    }
}

/// Shows how somebody could guess what was sealed, and why they can't when Escrow prevents it.
#[component]
pub fn Guessing() -> Html {
    let (easy, harder) = (plain(ANSWER), rolled(ANSWER, ROLLED));
    let hopeless = prove(&Salt::from_bytes(ENORMOUS), ANSWER.as_bytes());
    let shortened = format!("{}…", &DIGITS[0][..6]);
    html! {
        <Player id="guess" label="Why guessing matters" stages={&STAGES[..]}>
            <div class="guess-night">{ zoom() }{ galaxy() }</div>
            <div class="guess-try">
                <div class="guess-target guess-target--1">{ picture(easy) }</div>
                <div class="guess-target guess-target--2">{ picture(harder) }</div>
                <b class="guess-label">{ "Your picture" }</b>
                <div class="guess-list">
                    <div class="guess-count">
                        <b class="guess-few">{ format!("{} to try", WINES.len()) }</b>
                        <b class="guess-many">{ format!("{} × 20 = {} to try", WINES.len(), WINES.len() * 20) }</b>
                    </div>
                    <div class="guess-window">
                        <ul class="guess-wines">{ for WINES.iter().map(|wine| guess(plain(wine), wine, None)) }</ul>
                        <span class="guess-aim" />
                        { sheet() }
                    </div>
                </div>
            </div>
            <div class="guess-nosy left">
                { person(Who::Nosy, true) }
                <b class="guess-found">{ "Found it!" }</b>
            </div>
            <div class="guess-roll">
                <div class="left">{ person(Who::You, true) }</div>
                <div class="guess-pair">{ pair(ROLLED.to_string()) }</div>
                <Icon icon={icons::ARROW_RIGHT} class="guess-arrow" />
                { dice() }
                <b class="guess-number">{ ROLLED }</b>
                { make("guess-make-1", pair(ROLLED.to_string()), harder) }
            </div>
            <div class="guess-digits">
                { for DIGITS.iter().enumerate().map(|(i, line)| {
                    let (start, rest) = line.split_at(if i == 0 { 2 } else { 0 });
                    html! { <span class={format!("guess-digits-{}", i + 1)}><em>{ start }</em>{ rest }</span> }
                }) }
            </div>
            <div class="guess-check">
                <div class="left">{ person(Who::You, true) }</div>
                <div class="right">{ person(Who::Friend, true) }</div>
                <div class="guess-sent">{ pair(shortened.clone()) }</div>
                <div class="guess-mine">{ pair(shortened.clone()) }</div>
                <div class="kept guess-kept">{ picture(hopeless) }{ words(hopeless) }</div>
                { make("guess-make-2", pair(shortened), hopeless) }
                <span class="badge badge--ok guess-match"><Icon icon={icons::CHECK} /></span>
            </div>
        </Player>
    }
}

/// A dice with 20 sides, lying on one of them.
fn dice() -> Html {
    html! {
        <div class="guess-dice"><div>
            <svg viewBox="-50 -50 100 100">
                <path class="dice__edge" d="M0-46L40-23V23L0 46-40 23V-23Z" />
                <path class="dice__side" d="M0-46L40-23 26 15ZM40 23L0 46 26 15ZM-40 23L-26 15 0 46ZM-40-23L0-46-26 15Z" />
                <path class="dice__top" d="M0-30L26 15H-26Z" />
                <path class="dice__lines" d="M0-46V-30M40-23L0-30-40-23M40-23L26 15 40 23M-40-23L-26 15-40 23M26 15L0 46-26 15" />
            </svg>
            { for TUMBLES.iter().enumerate().map(|(i, number)| html! { <b class={format!("dice__{}", i + 1)}>{ *number }</b> }) }
            <b class="dice__last">{ ROLLED }</b>
        </div></div>
    }
}

/// How many columns the long list is in, and how many rows are in each.
const COLUMNS: usize = 6;
const ROWS: usize = WINES.len() * 20 / COLUMNS;

/// Every wine with every number. Only the first few are big enough to read, and the rest are drawn
/// with a pattern.
fn sheet() -> Html {
    let near = (1..=8).map(|number| guess(rolled(WINES[0], number), WINES[0], Some(number)));
    let row = |i: usize, colour: &'static str, length: u32| {
        html! {
            <>
                <rect x="10" y={(i * 36 + 6).to_string()} width="24" height="24" rx="4" fill={colour} />
                <rect class="sheet__bar" x="44" y={(i * 36 + 12).to_string()} width={length.to_string()} height="12" rx="6" />
            </>
        }
    };
    html! {
        <div class="guess-sheet">
            <svg viewBox={format!("0 0 {} {}", COLUMNS * 212, ROWS * 36)}>
                <pattern id="explain-rows" width="212" height="180" patternUnits="userSpaceOnUse">
                    { row(0, "#7455b0", 96) }
                    { row(1, "#3f75b5", 112) }
                    { row(2, "#2f868c", 84) }
                    { row(3, "#b5603a", 104) }
                    { row(4, "#3f8259", 90) }
                </pattern>
                <rect width="100%" height="100%" fill="url(#explain-rows)" />
            </svg>
            <ul>{ for near }</ul>
        </div>
    }
}

/// That list again, seen from further and further away, among more and more others like it.
fn zoom() -> Html {
    let colours = [
        "#b9a2ff", "#8fc1ff", "#7fd6d2", "#ffb08a", "#93d9a8", "#ffb3cf",
    ];
    let block: Html = colours.iter().enumerate().map(|(i, colour)| {
        let x = (i * 212) as f64 / COLUMNS as f64;
        html! {
            <>
                <path d={format!("M{:.1} 1V240", x + 3.7)} stroke={*colour} stroke-width="4" stroke-dasharray="4 2" />
                <path d={format!("M{:.1} 2V240", x + 15.5)} stroke="#aab4d6" stroke-width="16" stroke-dasharray="2 4" />
            </>
        }
    }).collect();
    html! {
        <>
            <div class="guess-zoom">
                <svg viewBox="0 0 212 240">{ block.clone() }</svg>
                <svg class="guess-others" viewBox="-1120 -1260 2464 2772">
                    <pattern id="explain-lists" width="224" height="252" patternUnits="userSpaceOnUse">{ block }</pattern>
                    <rect x="-1120" y="-1260" width="2464" height="2772" fill="url(#explain-lists)" />
                </svg>
            </div>
            <div class="guess-specks">
                <svg viewBox="0 0 59 51" preserveAspectRatio="none">
                    <pattern id="explain-specks" width="1" height="1" patternUnits="userSpaceOnUse">
                        <rect x="0.15" y="0.16" width="0.7" height="0.68" rx="0.2" />
                    </pattern>
                    <rect width="59" height="51" fill="url(#explain-specks)" />
                </svg>
            </div>
        </>
    }
}

/// The Milky Way. Each arm is a few dotted lines, so that it looks like a great many specks without
/// being that many things to draw.
fn galaxy() -> Html {
    let specks = (0..28).map(|i| {
        let arm = f64::from(i % 4);
        let layer = f64::from(i / 4);
        // The middle of each arm is the brightest, and the specks are further apart at its edges.
        let (offset, width, gap, opacity) = [
            (0.0, 3.4, 5.3, 1.0),
            (0.15, 2.6, 5.9, 0.95),
            (-0.14, 2.6, 6.7, 0.95),
            (0.32, 2.1, 7.9, 0.85),
            (-0.3, 2.1, 8.9, 0.85),
            (0.56, 1.7, 12.3, 0.7),
            (-0.6, 1.7, 14.9, 0.7),
        ][i as usize / 4];
        let colour =
            ["#fff4d6", "#cfe0ff", "#ffd9e8", "#bfd4ff"][(i as usize + i as usize / 4) % 4];
        html! {
            <path
                d={arm_path(arm * TAU / 4.0 + offset, if i % 2 == 0 { 1.0 } else { 0.86 })}
                stroke={colour}
                stroke-width={width.to_string()}
                stroke-dasharray={format!("0 {gap}")}
                stroke-dashoffset={(layer * 1.7).to_string()}
                opacity={opacity.to_string()}
            />
        }
    });
    html! {
        <div class="guess-galaxy">
            <svg viewBox="-150 -150 300 300">
                <radialGradient id="explain-glow">
                    <stop offset="0" stop-color="#9db4ff" stop-opacity="0.42" />
                    <stop offset="0.55" stop-color="#7c6be0" stop-opacity="0.2" />
                    <stop offset="1" stop-color="#7c6be0" stop-opacity="0" />
                </radialGradient>
                <radialGradient id="explain-core">
                    <stop offset="0" stop-color="#fffdf5" />
                    <stop offset="0.3" stop-color="#ffe9b8" stop-opacity="0.9" />
                    <stop offset="1" stop-color="#ffcf8a" stop-opacity="0" />
                </radialGradient>
                <circle r="148" fill="url(#explain-glow)" />
                <g class="guess-turning">
                    { for specks }
                    <ellipse rx="52" ry="30" fill="url(#explain-core)" />
                </g>
                <circle r="26" fill="url(#explain-core)" />
            </svg>
        </div>
    }
}

/// A spiral from near the middle to the edge, as a path.
fn arm_path(turned: f64, length: f64) -> String {
    (0..=36).fold(String::new(), |mut path, step| {
        let along = f64::from(step) / 36.0 * length;
        let (distance, angle) = (20.0 * (along * 1.95).exp(), turned + along * 4.4);
        let command = if step == 0 { 'M' } else { 'L' };
        let _ = write!(
            path,
            "{command}{:.1} {:.1}",
            distance * angle.cos(),
            distance * angle.sin()
        );
        path
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_enormous_number_is_the_one_it_is_sealed_with() {
        // Multiply by ten and add, for each digit, in base 256.
        let mut bytes = [0_u8; Salt::LEN];
        for digit in DIGITS.concat().bytes() {
            let mut carry = u32::from(digit - b'0');
            for byte in bytes.iter_mut().rev() {
                carry += u32::from(*byte) * 10;
                *byte = carry as u8;
                carry >>= 8;
            }
            assert_eq!(carry, 0, "it is too big");
        }
        assert_eq!(bytes, ENORMOUS);
        assert!(DIGITS[0].starts_with(&ROLLED.to_string()));
    }

    #[test]
    fn the_long_list_has_every_wine_with_every_number() {
        assert_eq!(ROWS * COLUMNS, WINES.len() * 20);
    }
}
