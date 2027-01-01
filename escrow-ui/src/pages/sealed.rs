use escrow_api::{Custody, Escrow};
use escrow_proof::{Proof, Reference, Salt};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::{Redirect, use_navigator, use_route};
use yewi::prelude::*;

use crate::app::{Route, use_session};
use crate::browser::{date, date_time, picture, save_blob, window};
use crate::components::{
    Page, Seal, SealSize, Shared, Technical, link_to, message, save_key_file, small,
    standalone_link_to,
};

/// A seal that was made a moment ago. The salt is here only until the page is closed.
#[derive(Clone)]
pub struct Sealed {
    pub proof: Proof,
    /// Missing once the page has been reloaded, because only the link outlives that.
    pub salt: Option<Salt>,
    /// What the original's file was called.
    pub name: Option<String>,
    /// What the server knows about it, which is nothing if it was made without an account.
    pub record: Option<Escrow>,
    /// This page has the only copy of the salt, and they haven't said that they have it.
    pub at_risk: bool,
}

impl Sealed {
    /// What the page's address says about a seal that nobody else has a record of.
    fn from_address() -> Option<Self> {
        let address = window().location().hash().ok()?;
        let proof = match Reference::parse(address.strip_prefix('#')?) {
            Ok(Reference::Proof(proof)) => proof,
            _ => return None,
        };
        Some(Self {
            proof,
            salt: None,
            name: None,
            record: None,
            at_risk: false,
        })
    }

    /// Puts that in the address, after a `#` so that the browser never sends it to a server.
    /// Otherwise a reload would lose the only copy of the link.
    fn put_in_address(&self) {
        let address = format!("#{}/{}", self.proof.words(), self.proof.to_hex());
        if let Ok(history) = window().history() {
            let state = history.state().unwrap_or_default();
            let _ = history.replace_state_with_url(&state, "", Some(&address));
        }
    }
}

/// What to do with a seal once it is made.
#[component]
pub fn SealedPage() -> Html {
    let session = use_session();
    let navigator = use_navigator().expect("pages are always inside a router");
    let here = use_route::<Route>() == Some(Route::Sealed);
    let no_picture = use_state(|| false);
    // They were at the end of a long form, and what matters most here is at the top.
    use_effect_with((), |()| window().scroll_to_with_x_and_y(0.0, 0.0));
    let addressed = use_memo(here, |here| {
        (here.then(Sealed::from_address).flatten()).map(Shared::new)
    });
    let sealed = match (&session.sealed, &*addressed) {
        // They went back to one that they made before the last.
        (Some(last), Some(addressed)) if !last.at_risk && last.proof != addressed.proof => {
            Some(addressed.clone())
        }
        (Some(last), _) => Some(last.clone()),
        (None, addressed) => addressed.clone(),
    };
    use_effect_with((here, sealed.clone()), |(here, sealed)| {
        if let Some(sealed) = sealed
            .as_ref()
            .filter(|sealed| *here && sealed.record.is_none())
        {
            sealed.put_in_address();
        }
    });
    let Some(sealed) = sealed else {
        // The page was reloaded, and the seal is in their list.
        return html! { <Redirect<Route> to={Route::Home} /> };
    };
    let proof = sealed.proof;
    let words = proof.words();
    let guessable = sealed.salt.as_ref().is_some_and(Salt::is_none);
    let link = match &sealed.record {
        Some(_) => link_to(&proof),
        None => standalone_link_to(&proof),
    };

    let have_key = {
        let (sealed, set_sealed) = (sealed.clone(), session.set_sealed.clone());
        Callback::from(move |_: MouseEvent| {
            set_sealed.emit(Some(Shared::new(Sealed {
                at_risk: false,
                ..(*sealed).clone()
            })));
            // This page was shown in place of another if they went back before saying so.
            if !here {
                navigator.push(&Route::Sealed);
            }
        })
    };
    let save_picture = {
        let (no_picture, link) = (no_picture.clone(), link.clone());
        Callback::from(move |_: MouseEvent| {
            let no_picture = no_picture.clone();
            let link = link.clone();
            spawn_local(async move {
                let saved = picture(proof, &link)
                    .await
                    .is_some_and(|blob| save_blob(&format!("{}.png", proof.words()), &blob));
                no_picture.set(!saved);
            });
        })
    };
    let print = Callback::from(|_: MouseEvent| {
        let _ = window().print();
    });
    let key = |primary: bool| {
        html! { <KeyButtons sealed={sealed.clone()} {primary} /> }
    };

    html! {
        <Page title="It's sealed">
            <PageHeader title="It's sealed" subtitle={match (sealed.at_risk, guessable) {
                (true, _) => "Save your key, and then send the link to someone.",
                (false, true) => "Now send the link to someone. They can see that you sealed something, but not what, unless they guess.",
                (false, false) => "Now send the link to someone. They can see that you sealed something, but not what.",
            }} />
            if let Some(salt) = (sealed.salt.as_ref()).filter(|_| sealed.record.is_none() && !guessable) {
                <Card class={classes!("roomy", "no-print", sealed.at_risk.then_some("tinted"))}><Stack>
                    <div class="stacked">
                        <Heading level={HeadingLevel::H2} size={TextSize::Xl}>{ if sealed.at_risk { "First, save your key" } else { "Your key" } }</Heading>
                        <Text tag={TextTag::P}>{ "It's what stops people guessing. To check the original later, they'll need this key too. Escrow doesn't have a copy, so it can't be replaced." }</Text>
                    </div>
                    <PhraseView phrase={AttrValue::from(salt.expose_phrase().to_string())} />
                    <div class="between">
                        { key(sealed.at_risk) }
                        if sealed.at_risk {
                            <Button icon={icons::CHECK} on_click={have_key}>{ "I've saved it" }</Button>
                        }
                    </div>
                </Stack></Card>
            }
            <div class="pair">
                <Card class="roomy"><div class="centred">
                    <Seal {proof} size={SealSize::Huge} />
                    <div class="words words--large">{ words.spaced() }</div>
                    if let Some(record) = &sealed.record {
                        <div>
                            { small(record.label.clone()) }
                            { small(format!("Sealed on {}", date_time(record.created_at))) }
                        </div>
                    }
                </div></Card>
                <Card title="Send it to someone" level={2} class="roomy"><Stack gap={Space::Lg}>
                    <div class="message">{ message("") }<b>{ link.clone() }</b></div>
                    <Cluster gap={Space::Sm}>
                        <CopyButton size={Size::Large} variant={if sealed.at_risk { ButtonVariant::Default } else { ButtonVariant::Primary }} value={message(&link)}>{ "Copy message" }</CopyButton>
                        <CopyButton size={Size::Large} variant={ButtonVariant::Default} value={link.clone()}>{ "Copy link only" }</CopyButton>
                    </Cluster>
                    <Divider class="no-print">{ "or show it" }</Divider>
                    <div class="qr">
                        <QrCode value={link.clone()} size={132} label="The link, as a code to scan" />
                        <Stack gap={Space::Sm}>
                            { small("Someone beside you can scan this with their phone.") }
                            <Cluster gap={Space::Sm}>
                                <Button icon={icons::IMAGE} on_click={save_picture}>{ "Save as picture" }</Button>
                                <Button icon={icons::PRINTER} on_click={print}>{ "Print" }</Button>
                            </Cluster>
                        </Stack>
                    </div>
                    if *no_picture {
                        <Alert tone={Tone::Danger}>{ "Your browser couldn't make the picture. A screenshot works just as well." }</Alert>
                    }
                </Stack></Card>
            </div>
            if let Some(record) = &sealed.record {
                { looked_after(record, guessable, key(false)) }
            } else {
                <Alert tone={Tone::Info} title="How to show it later">
                    { if sealed.salt.is_none() {
                        "Send people the original, and the key if you saved one. They can check them against your link. Keep the link too, because Escrow can't find it for you."
                    } else if guessable {
                        "Send people the original, and they can check it against your link. Keep an exact copy, because even one changed letter would make it different. Keep the link too, because Escrow can't find it for you."
                    } else {
                        "Send people the original and your key, and they can check them against your link. Keep an exact copy of the original. Keep the link too, because Escrow can't find it for you."
                    } }
                </Alert>
            }
            <Technical {proof} salt={sealed.salt.as_ref().map(|salt| AttrValue::from(salt.expose_hex().to_string()))} link={AttrValue::from(link)} />
        </Page>
    }
}

/// What Escrow keeps, until when, and what the author should keep as well.
fn looked_after(record: &Escrow, guessable: bool, key: Html) -> Html {
    let has = match record.custody {
        Custody::Held if guessable => "the original",
        Custody::Held => "the original and its key",
        Custody::Salt => "the key, but not the original",
        Custody::None => "a record of this seal, but not the original",
    };
    let copy = if record.custody == Custody::Held {
        ""
    } else {
        " Keep an exact copy of the original yourself."
    };
    let until = record.expires_at.map(date);
    html! {
        <Card class="roomy no-print"><Stack>
            <div class="stacked">
                <Heading level={HeadingLevel::H2} size={TextSize::Xl}>{ match &until {
                    Some(until) => format!("Escrow looks after this until {until}"),
                    None => "Escrow looks after this".into(),
                } }</Heading>
                <Text tag={TextTag::P}>{ format!("It has {has}.{copy} You can open the seal, or change how long it's kept, in My seals.") }</Text>
                { small(if guessable {
                    "After that, your link still works for anyone who has the original."
                } else {
                    "After that, your link still works for anyone who has the original and the key. If that matters to you, save a spare key now."
                }) }
            </div>
            if !guessable { { key } }
        </Stack></Card>
    }
}

#[derive(Properties, PartialEq)]
struct PhraseViewProps {
    phrase: AttrValue,
}

/// A key phrase, numbered so that it can be copied onto paper without losing the place.
#[component]
fn PhraseView(props: &PhraseViewProps) -> Html {
    html! {
        <ol class="phrase" aria-label="Your key phrase">{ for props.phrase.split(' ').map(|word| html! { <li>{ word.to_owned() }</li> }) }</ol>
    }
}

#[derive(Properties, PartialEq)]
struct KeyButtonsProps {
    sealed: Shared<Sealed>,
    primary: bool,
}

/// Two ways to keep a key. Either of them is enough.
#[component]
fn KeyButtons(props: &KeyButtonsProps) -> Html {
    let Some(salt) = &props.sealed.salt else {
        return Html::default();
    };
    let save = {
        let (sealed, salt) = (props.sealed.clone(), salt.clone());
        Callback::from(move |_: MouseEvent| {
            save_key_file(sealed.proof, &salt, sealed.name.clone());
        })
    };
    let variant = if props.primary {
        ButtonVariant::Primary
    } else {
        ButtonVariant::Default
    };
    html! {
        <Cluster gap={Space::Sm}>
            <Button {variant} icon={icons::DOWNLOAD} on_click={save}>{ "Save key file" }</Button>
            <CopyButton variant={ButtonVariant::Default} value={salt.expose_phrase().to_string()}>{ "Copy key phrase" }</CopyButton>
        </Cluster>
    }
}
