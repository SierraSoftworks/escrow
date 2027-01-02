use escrow_api::{Custody, Escrow, OriginalKind, Problem, ProblemCode, State};
use escrow_proof::{Proof, Reference, Words};
use jiff::Timestamp;
use yew::prelude::*;
use yewi::prelude::*;

use crate::api::{self, problem};
use crate::browser::{date, date_time, exact_time};
use crate::components::{
    Load, Lost, Page, Seal, SealSize, Technical, Width, check_page, link_to, save_key_file,
    six_words, small, standalone_link_to, use_load,
};
use crate::contents::{Contents, ContentsView, use_contents};

#[derive(Properties, PartialEq)]
pub struct PermalinkProps {
    pub words: String,
    #[prop_or_default]
    pub proof: Option<String>,
}

/// Finds the seal a link is about, and makes sure it is that one.
async fn find(link: String) -> Result<Escrow, Problem> {
    let damaged = |err| Problem {
        code: ProblemCode::BadRequest,
        message: format!("{err}"),
    };
    let reference = Reference::parse(&link).map_err(damaged)?;
    let escrow = api::escrow_by_words(reference.words()).await?;
    match reference {
        Reference::Proof(proof) if proof != escrow.proof => Err(problem(
            "The seal with these six words isn't the one this link was made for. Don't trust it, and tell whoever sent you the link.",
        )),
        _ => Ok(escrow),
    }
}

/// The public page of a seal, which is what people are sent.
#[component]
pub fn Permalink(props: &PermalinkProps) -> Html {
    let link = match &props.proof {
        Some(proof) => format!("{}/{proof}", props.words),
        None => props.words.clone(),
    };
    let found = use_load(link, find);
    let tried = props.words.parse::<Words>().ok();
    let escrow = match &found.state {
        Load::Done(escrow) => Some(escrow.clone()),
        _ => None,
    };
    let opening = escrow.as_ref().and_then(|escrow| escrow.opening.as_ref());
    let contents = use_contents(escrow.as_ref().map(|escrow| escrow.proof), opening);

    let Some(escrow) = &escrow else {
        let whole = props
            .proof
            .as_ref()
            .and_then(|proof| proof.parse::<Proof>().ok());
        return match &found.state {
            // The link says everything that matters, and only what Escrow kept has gone.
            Load::Failed(problem)
                if problem.code == ProblemCode::NotFound
                    && let Some(proof) = whole =>
            {
                html! { <Unrecorded {proof} forgotten=true /> }
            }
            Load::Failed(problem) if problem.code == ProblemCode::NotFound => html! {
                <Lost {tried} title="We can't find that seal" icon={icons::SEARCH_X}
                    text={html! { { "Check the six words. Escrow doesn't have a record of every seal, and deletes old ones, but the whole link always works. Ask for that if you can." } }} />
            },
            Load::Failed(problem) if problem.code == ProblemCode::BadRequest => damaged(
                "Part of it has been changed or cut off. Ask for it again, or type the six words.",
            ),
            Load::Failed(problem) => html! {
                <Page title="Problem">
                    <ErrorState title="We can't show this seal" on_retry={found.reload.clone()}>{ problem.message.clone() }</ErrorState>
                </Page>
            },
            _ => html! { <Loading label="Finding the seal" layout={LoadingLayout::Block} /> },
        };
    };

    let proof = escrow.proof;
    let held = escrow.custody == Custody::Held;
    let check = |label: &'static str| {
        html! { <Cluster><Button icon={icons::SEARCH_CHECK} href={check_page(link_to(&proof))}>{ label }</Button></Cluster> }
    };
    let at = |at: Option<Timestamp>| at.map(date_time).unwrap_or_default();

    let ending = match escrow.state {
        // Nobody has an account that could open it.
        State::Sealed if escrow.anonymous => html! {
            <TimelineItem title="Not shown yet" marker={TimelineMarker::Ring} meta="Whoever sealed it will send you the original.">
                <div class="story">
                    { small(if escrow.guessable {
                        "It won't appear on this page. You can check it here when you have it. Anyone who guesses it can already check their guess."
                    } else {
                        "It won't appear on this page. You can check it here when you have it and the key file that goes with it."
                    }) }
                    { check("I've been sent the original") }
                </div>
            </TimelineItem>
        },
        State::Sealed => html! {
            <TimelineItem title="Not opened yet" marker={TimelineMarker::Ring} meta={if held { "Come back to this link to see it." } else { "Come back to this link to find out when it is." }}>
                <div class="story">
                    if escrow.guessable {
                        { small("Anyone who has the original, or guesses it, can already check it.") }
                    }
                    { check("I've been sent the original") }
                </div>
            </TimelineItem>
        },
        State::Released => opened(
            &contents.state,
            escrow,
            contents.reload.clone(),
            check("Check what you were given"),
        ),
        State::Withdrawn => html! {
            <TimelineItem title="Withdrawn, and never opened" tone={Tone::Warn} icon={icons::CIRCLE_X} meta={at(escrow.ended_at)}>
                <div class="story">{ small("Whoever sealed it decided not to show it, and Escrow deleted what it had.") }</div>
            </TimelineItem>
        },
        State::Erased => html! {
            <>
                <TimelineItem title="Opened" tone={Tone::Ok} icon={icons::LOCK_OPEN} meta={at(escrow.released_at)}><div class="story"></div></TimelineItem>
                <TimelineItem title="Deleted" tone={Tone::Neutral} icon={icons::TRASH_2} meta={at(escrow.ended_at)}>
                    <div class="story">
                        { small(if escrow.guessable { "If you saved the original, you can still check it." } else { "If you saved the original and the key file, you can still check them." }) }
                        { check("Check what you saved") }
                    </div>
                </TimelineItem>
            </>
        },
    };
    let command_for = opening.map(|opening| match &opening.original {
        Some(original) if original.kind == OriginalKind::Text => "message.txt",
        _ => "original",
    });

    // Once Escrow has forgotten it, this is the only way to check it.
    let save_key = match opening {
        Some(opening) if !escrow.guessable && escrow.expires_at.is_some() => {
            let salt = opening.salt.clone();
            let name = opening
                .original
                .as_ref()
                .and_then(|original| original.name.clone());
            let save = move |_: MouseEvent| {
                save_key_file(proof, &salt, name.clone());
            };
            html! { <Button size={Size::Small} icon={icons::DOWNLOAD} on_click={save}>{ "Save key file" }</Button> }
        }
        _ => Html::default(),
    };

    html! {
        <Page title={escrow.label.clone()} width={Width::Form}>
            <PageHeader title={escrow.label.clone()} />
            <Card class="roomy"><Timeline label="The story of this seal" run_off={TimelineRunOff::None}>
                <TimelineItem title="Sealed" tone={Tone::Info} icon={icons::STAMP} meta={at(Some(escrow.created_at))}>
                    <div class="story">
                        <div class="named"><Seal {proof} size={SealSize::Large} />{ six_words(proof) }</div>
                        { small("What's inside can't be changed without this picture and these words changing too.") }
                        { small(if escrow.state == State::Sealed {
                            "Keep them, or a photo of them. They'll be the same when you see what was sealed."
                        } else {
                            "Were you given them before? They should be the same."
                        }) }
                    </div>
                </TimelineItem>
                if held {
                    <TimelineItem title="Checked by Escrow" tone={Tone::Info} icon={icons::SHIELD_CHECK} meta="It was given the original, and it matches."><div class="story"></div></TimelineItem>
                } else if opening.is_none_or(|opening| opening.original.is_none()) {
                    <TimelineItem title="Kept by whoever sealed it" tone={Tone::Neutral} icon={icons::USER_ROUND} meta="Escrow wasn't given the original."><div class="story"></div></TimelineItem>
                }
                { ending }
            </Timeline></Card>
            if let Some(at) = escrow.expires_at {
                <Alert tone={Tone::Neutral} icon={icons::HOURGLASS} actions={save_key}>
                    { format!("Escrow keeps this until {}. {}", date(at), afterwards(escrow)) }
                </Alert>
            }
            { small(OTHERS) }
            <Technical {proof} link={AttrValue::from(link_to(&proof))} salt={opening.map(|opening| AttrValue::from(opening.salt.expose_hex().to_string()))} command_for={command_for.map(AttrValue::from)}>
                <DescriptionItem term="Sealed at">{ exact_time(escrow.created_at) }</DescriptionItem>
                if let Some(at) = escrow.released_at {
                    <DescriptionItem term="Opened at">{ exact_time(at) }</DescriptionItem>
                }
                if let Some(at) = escrow.ended_at {
                    <DescriptionItem term={if escrow.state == State::Withdrawn { "Withdrawn at" } else { "Deleted at" }}>{ exact_time(at) }</DescriptionItem>
                }
            </Technical>
        </Page>
    }
}

/// What is left of a seal once Escrow has forgotten it.
fn afterwards(escrow: &Escrow) -> &'static str {
    match escrow.state {
        State::Withdrawn => "Then it forgets that it was here.",
        State::Sealed if escrow.guessable => {
            "Keep the whole link, because you can still check the original against it after that."
        }
        State::Sealed => {
            "Keep the whole link. You can still check the original against it after that, but only with a key from whoever sealed it."
        }
        State::Released if escrow.guessable => {
            "The link goes on working, so save the original if you might want to check it again."
        }
        State::Released => {
            "The link goes on working, so save the original and its key file if you might want to check them again."
        }
        State::Erased if escrow.guessable => {
            "The link goes on working for anyone who saved the original."
        }
        State::Erased => {
            "The link goes on working for anyone who saved the original and its key file."
        }
    }
}

const OTHERS: &str =
    "Someone can seal several answers and show you only the right one. Ask if there are others.";

fn damaged(text: &'static str) -> Html {
    html! {
        <Lost title="This link is damaged" icon={icons::UNLINK} tone={Tone::Warn} text={html! { { text } }} />
    }
}

#[derive(Properties, PartialEq)]
pub struct StandaloneProps {
    pub link: String,
}

/// The page of a seal that was made without an account. It doesn't look for a record: if there is one,
/// it belongs to somebody else who sealed the same thing.
#[component]
pub fn Standalone(props: &StandaloneProps) -> Html {
    match Reference::parse(&props.link) {
        Ok(Reference::Proof(proof)) => html! { <Unrecorded {proof} /> },
        // There is no record to find by its words.
        _ => damaged("Part of it has been changed or cut off. Ask for it again."),
    }
}

#[derive(Properties, PartialEq)]
struct UnrecordedProps {
    proof: Proof,
    /// Escrow was told about it once, as far as the link says.
    #[prop_or_default]
    forgotten: bool,
}

/// Everything there is to say about a seal from its link alone.
#[component]
fn Unrecorded(props: &UnrecordedProps) -> Html {
    let proof = props.proof;
    let link = if props.forgotten {
        link_to(&proof)
    } else {
        standalone_link_to(&proof)
    };
    let title = "Something was sealed";
    html! {
        <Page {title} width={Width::Form}>
            <PageHeader {title} subtitle="This link fixes what it is. If it's changed, even by one letter, you'll be able to tell." />
            <Card class="roomy"><Timeline label="The story of this seal" run_off={TimelineRunOff::None}>
                <TimelineItem title="Sealed" tone={Tone::Info} icon={icons::STAMP} meta={if props.forgotten {
                    "Escrow has no record of it. If it had one, its time ran out and it was deleted."
                } else {
                    "Whoever sealed it looks after it themselves. Escrow has no record of it."
                }}>
                    <div class="story">
                        <div class="named"><Seal {proof} size={SealSize::Large} />{ six_words(proof) }</div>
                        { small("It was sealed before you got this link, so keep the message it came in. Escrow can't tell you when.") }
                    </div>
                </TimelineItem>
                <TimelineItem title="Waiting for the original" marker={TimelineMarker::Ring} meta="Whoever sealed it has to send it to you. It won't appear on this page.">
                    <div class="story">
                        { small(if props.forgotten {
                            "When you have it, check it here. Ask if there's a key as well, because Escrow doesn't have that any more."
                        } else {
                            "When you have it, check it here. If they also give you a key, you'll need that too."
                        }) }
                        <Cluster><Button icon={icons::SEARCH_CHECK} href={check_page(link.clone())}>{ "I've been sent the original" }</Button></Cluster>
                    </div>
                </TimelineItem>
            </Timeline></Card>
            { small(OTHERS) }
            <Technical {proof} link={AttrValue::from(link)} />
        </Page>
    }
}

/// How the story ends for a seal that is open.
fn opened(
    contents: &Load<Option<Contents>>,
    escrow: &Escrow,
    retry: Callback<()>,
    check: Html,
) -> Html {
    let original = escrow
        .opening
        .as_ref()
        .and_then(|opening| opening.original.as_ref());
    let (title, tone, icon, story) = match (original, contents) {
        (None, _) => (
            "Opened",
            Tone::Ok,
            icons::LOCK_OPEN,
            html! {
                <>
                    { small("Escrow never had the original, so ask whoever sealed it to send it to you. Then you can check it here.") }
                    { check }
                </>
            },
        ),
        (_, Load::Failed(problem)) => (
            "Opened",
            Tone::Neutral,
            icons::LOCK_OPEN,
            html! { <ErrorState title="We couldn't get the original" size={Size::Small} on_retry={retry}>{ problem.message.clone() }</ErrorState> },
        ),
        (Some(original), Load::Done(contents)) => match &**contents {
            Some(contents) if contents.genuine => (
                "Opened, and exactly what was sealed",
                Tone::Ok,
                icons::BADGE_CHECK,
                html! { <ContentsView original={original.clone()} bytes={contents.bytes.clone()} /> },
            ),
            Some(_) => (
                "Opened, but this isn't what was sealed",
                Tone::Danger,
                icons::CIRCLE_X,
                html! {
                    <Alert tone={Tone::Danger}>
                        { "What this site sent doesn't match the seal, so we haven't shown it. Don't trust it, and ask whoever sealed it for the original." }
                    </Alert>
                },
            ),
            None => (
                "Opened",
                Tone::Neutral,
                icons::LOCK_OPEN,
                html! { <Loading label="Getting the original" /> },
            ),
        },
        (_, Load::Loading) => (
            "Opened",
            Tone::Neutral,
            icons::LOCK_OPEN,
            html! { <Loading label="Checking it on your device" /> },
        ),
    };
    // The answer comes after the page does, so it is said aloud when it is there.
    let ready = matches!(contents, Load::Done(contents) if contents.is_some());
    html! {
        <TimelineItem {title} {tone} {icon} meta={escrow.released_at.map(date_time).unwrap_or_default()}>
            <VisuallyHidden attrs={attrs! { "role" => "status" }}>{ if ready { title } else { "" } }</VisuallyHidden>
            <div class="story">{ story }</div>
        </TimelineItem>
    }
}
