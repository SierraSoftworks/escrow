use escrow_api::{Custody, Escrow, OriginalKind, Problem, ProblemCode, State};
use escrow_proof::Reference;
use yew::prelude::*;
use yewi::prelude::*;

use crate::api::{self, problem};
use crate::app::Route;
use crate::browser::{date, exact_time};
use crate::components::{Load, NotFound, Page, SealName, Technical, use_load};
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
    let escrow = match &found.state {
        Load::Done(escrow) => Some(escrow.clone()),
        _ => None,
    };
    let opening = escrow.as_ref().and_then(|escrow| escrow.opening.as_ref());
    let contents = use_contents(escrow.as_ref().map(|escrow| escrow.proof), opening);

    let Some(escrow) = &escrow else {
        return match &found.state {
            Load::Failed(problem) if problem.code == ProblemCode::NotFound => html! {
                <Page title="Not found" narrow=true>
                    <EmptyState title="We can't find that seal" icon={icons::SEARCH} actions={html! {
                        <Button href={NavTarget::route(Route::Check)}>{ "Type the six words" }</Button>
                    }}>{ "Check that you copied the whole link." }</EmptyState>
                </Page>
            },
            Load::Failed(problem) if problem.code == ProblemCode::BadRequest => html! {
                <Page title="Damaged link" narrow=true>
                    <Alert tone={Tone::Danger} title="This link is damaged">{ problem.message.clone() }</Alert>
                    <NotFound />
                </Page>
            },
            Load::Failed(problem) => html! {
                <Page title="Problem" narrow=true>
                    <ErrorState title="We can't show this seal" on_retry={found.reload.clone()}>{ problem.message.clone() }</ErrorState>
                </Page>
            },
            _ => html! { <Loading label="Finding the seal" layout={LoadingLayout::Block} /> },
        };
    };

    let proof = escrow.proof;
    let sealed_on = date(escrow.created_at);
    let ended_on = escrow.ended_at.map(date).unwrap_or_default();
    let check = |label: &'static str| {
        let target = NavTarget::route(Route::Check).query([("seal", proof.words().to_string())]);
        html! { <Cluster><Button icon={icons::SEARCH_CHECK} href={target}>{ label }</Button></Cluster> }
    };
    let seal = |hint: &'static str| {
        html! { <Card title="The seal" level={2} subtitle={hint}><SealName {proof} /></Card> }
    };
    let compare = "Were you given six words or a picture before? They should be the same as these.";

    let body = match escrow.state {
        State::Sealed => html! {
            <>
                <Banner tone={Tone::Info} size={Size::Large} icon={icons::LOCK}>{ format!("Sealed on {sealed_on}. It hasn't been opened yet.") }</Banner>
                { seal("Keep these words or a photo of the picture. If they're the same when the seal is opened, it's the same seal.") }
                <Card title="What this tells you" level={2}><Stack gap={Space::Sm}>
                    <span>{ "What's inside can't be changed without the seal changing too." }</span>
                    if escrow.custody == Custody::Held {
                        <span>{ "Escrow has the original and has checked that it matches." }</span>
                    } else {
                        <span>{ "Escrow doesn't have the original. Whoever sealed it is keeping it." }</span>
                    }
                    if escrow.guessable {
                        <span>{ "Anyone who has the original, or guesses it, can already check it." }</span>
                    }
                    <span>{ "Anyone can seal more than one answer and show you only the right one. Ask if there are others." }</span>
                </Stack></Card>
                { check("I've been sent the original") }
            </>
        },
        State::Released => html! {
            <>
                { opened(&contents.state, escrow, &sealed_on, contents.reload.clone()) }
                { seal(compare) }
                if opening.is_some_and(|opening| opening.original.is_none()) {
                    { check("Check what you were given") }
                }
            </>
        },
        State::Withdrawn => html! {
            <>
                <Banner tone={Tone::Warn} size={Size::Large} icon={icons::CIRCLE_X}>{ format!("Withdrawn on {ended_on}. It was never opened.") }</Banner>
                <Card>{ format!("It was sealed on {sealed_on}. Whoever sealed it decided not to show it, and Escrow deleted what it had.") }</Card>
                { seal(compare) }
            </>
        },
        State::Erased => html! {
            <>
                <Banner tone={Tone::Neutral} size={Size::Large} icon={icons::LOCK_OPEN}>{ format!("Opened, and then deleted on {ended_on}.") }</Banner>
                <Card>{ format!("It was sealed on {sealed_on}. {}", if escrow.guessable { "If you saved the original, you can still check it." } else { "If you saved the original and the key file, you can still check them." }) }</Card>
                { seal(compare) }
                { check("Check what you saved") }
            </>
        },
    };
    let command_for = opening.map(|opening| match &opening.original {
        Some(original) if original.kind == OriginalKind::Text => "message.txt",
        _ => "original",
    });

    html! {
        <Page title={escrow.label.clone()} narrow=true>
            <PageHeader title={escrow.label.clone()} subtitle="Escrow doesn't show who sealed this. Go by whoever sent you the link." />
            { body }
            <Technical {proof} link=true salt={opening.map(|opening| AttrValue::from(opening.salt.expose_hex().to_string()))} command_for={command_for.map(AttrValue::from)}>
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

fn opened(
    contents: &Load<Option<Contents>>,
    escrow: &Escrow,
    sealed_on: &str,
    retry: Callback<()>,
) -> Html {
    let original = escrow
        .opening
        .as_ref()
        .and_then(|opening| opening.original.as_ref());
    let Some(original) = original else {
        return html! {
            <>
                <Banner tone={Tone::Info} size={Size::Large} icon={icons::LOCK_OPEN}>{ format!("Sealed on {sealed_on}, and now open.") }</Banner>
                <Card>{ "Escrow never had the original, so ask whoever sealed it to send it to you. Then you can check it here." }</Card>
            </>
        };
    };
    match contents {
        Load::Failed(problem) => html! {
            <ErrorState title="We couldn't get the original" on_retry={retry}>{ problem.message.clone() }</ErrorState>
        },
        Load::Done(contents) => match &**contents {
            Some(contents) if contents.genuine => html! {
                <>
                    <Banner tone={Tone::Ok} bold=true size={Size::Large} icon={icons::BADGE_CHECK}>{ format!("This is exactly what was sealed on {sealed_on}.") }</Banner>
                    <Card><ContentsView original={original.clone()} bytes={contents.bytes.clone()} /></Card>
                </>
            },
            Some(_) => html! {
                <Alert tone={Tone::Danger} title="This isn't what was sealed">
                    { "What this site sent doesn't match the seal, so we haven't shown it. Don't trust it, and ask whoever sealed it for the original." }
                </Alert>
            },
            None => {
                html! { <Loading label="Getting the original" layout={LoadingLayout::Block} /> }
            }
        },
        Load::Loading => {
            html! { <Loading label="Checking it on your device" layout={LoadingLayout::Block} /> }
        }
    }
}
