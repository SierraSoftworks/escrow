//! Pieces that several pages use.

use std::future::Future;
use std::ops::Deref;
use std::rc::Rc;

use escrow_api::Problem;
use escrow_proof::{Detail, KeyFile, Proof, Reference, ReferenceError, Salt, SealArt, Words};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::use_navigator;
use yewi::prelude::*;

use crate::app::Route;
use crate::browser::{origin, save};
use crate::passkey::DECLINED;

/// Something from the server that pages pass around. Two are the same only if they came from the
/// same answer.
#[derive(Debug)]
pub struct Shared<T>(Rc<T>);

impl<T> Shared<T> {
    pub fn new(value: T) -> Self {
        Self(Rc::new(value))
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> Deref for Shared<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

#[derive(Debug)]
pub enum Load<T> {
    Loading,
    Done(Shared<T>),
    Failed(Problem),
}

// Deriving these would ask the same of `T`, which `Shared` doesn't need.
impl<T> Clone for Load<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Loading => Self::Loading,
            Self::Done(value) => Self::Done(value.clone()),
            Self::Failed(problem) => Self::Failed(problem.clone()),
        }
    }
}

impl<T> PartialEq for Load<T> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Loading, Self::Loading) => true,
            (Self::Done(a), Self::Done(b)) => a == b,
            (Self::Failed(a), Self::Failed(b)) => a == b,
            _ => false,
        }
    }
}

pub struct Loader<T> {
    pub state: Load<T>,
    pub reload: Callback<()>,
}

/// Fetches something when the page opens, and again when `key` changes or on `reload`.
#[hook]
pub fn use_load<K, T, F, R>(key: K, fetch: F) -> Loader<T>
where
    K: Clone + PartialEq + 'static,
    T: 'static,
    F: Fn(K) -> R + 'static,
    R: Future<Output = Result<T, Problem>> + 'static,
{
    let state = use_state(|| Load::Loading);
    let attempt = use_state(|| 0_u32);
    {
        let state = state.clone();
        use_effect_with((key, *attempt), move |(key, _)| {
            let current = Rc::new(std::cell::Cell::new(true));
            state.set(Load::Loading);
            let answer = fetch(key.clone());
            {
                let current = current.clone();
                spawn_local(async move {
                    let answer = answer.await;
                    if current.get() {
                        state.set(match answer {
                            Ok(value) => Load::Done(Shared::new(value)),
                            Err(problem) => Load::Failed(problem),
                        });
                    }
                });
            }
            move || current.set(false)
        });
    }
    Loader {
        state: (*state).clone(),
        reload: Callback::from(move |()| attempt.set(attempt.wrapping_add(1))),
    }
}

/// How big to draw a seal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealSize {
    Small,
    Row,
    Medium,
    Large,
    Huge,
}

impl SealSize {
    fn class(self) -> &'static str {
        match self {
            Self::Small => "seal--small",
            Self::Row => "seal--row",
            Self::Medium => "seal--medium",
            Self::Large => "seal--large",
            Self::Huge => "seal--huge",
        }
    }
}

#[derive(Properties, PartialEq)]
pub struct SealProps {
    pub proof: Option<Proof>,
    pub size: SealSize,
}

/// The coloured picture of a proof, or the place where it will be.
#[component]
pub fn Seal(props: &SealProps) -> Html {
    let class = classes!("seal", props.size.class());
    let Some(proof) = &props.proof else {
        return html! { <span class={classes!(class, "seal--empty")} aria-hidden="true"><Icon icon={icons::STAMP} /></span> };
    };
    let art = SealArt::new(proof);
    let detail = match props.size {
        SealSize::Small | SealSize::Row => Detail::Small,
        _ => Detail::Full,
    };
    // The picture is drawn entirely by us, and has nothing in it that anybody typed.
    let svg = Html::from_html_unchecked(art.to_svg(detail).into());
    html! {
        <span {class} role="img" aria-label={format!("The seal's picture: {}", art.describe())}>{ svg }</span>
    }
}

pub fn six_words(proof: Proof) -> Html {
    html! { <div class="words">{ proof.words().spaced() }</div> }
}

/// Less important text, at the usual size.
pub fn muted(text: impl Into<AttrValue>) -> Html {
    html! { <Text tag={TextTag::P} color={TextColor::Muted}>{ text.into() }</Text> }
}

/// Less important text.
pub fn small(text: impl Into<AttrValue>) -> Html {
    html! { <Text tag={TextTag::P} size={TextSize::Sm} color={TextColor::Muted}>{ text.into() }</Text> }
}

/// The heading of part of a page, where it isn't a card's own title.
pub fn subheading(text: impl Into<AttrValue>) -> Html {
    html! { <Heading level={HeadingLevel::H2} size={TextSize::Xl}>{ text.into() }</Heading> }
}

/// The link to a seal that Escrow keeps a record of. It carries the whole proof, so that it goes on
/// working when the record has gone.
pub fn link_to(proof: &Proof) -> String {
    format!("{}/p/{}/{}", origin(), proof.words(), proof.to_hex())
}

/// The link to a seal that has no record. Nobody looks for one, because it would be about somebody
/// else who sealed the same thing. That leaves nothing for the words to do, so it is short.
pub fn standalone_link_to(proof: &Proof) -> String {
    format!("{}/s/{}", origin(), proof.to_base64url())
}

/// Where to compare something with the seal that `link` is about.
pub fn check_page(link: String) -> NavTarget {
    NavTarget::route(Route::Check).query([("seal", link)])
}

pub fn message(link: &str) -> String {
    format!(
        "I've sealed something and will show you later. This link proves I haven't changed it: {link}"
    )
}

pub fn save_key_file(proof: Proof, salt: &Salt, name: Option<String>) -> bool {
    let key = KeyFile {
        proof,
        salt: salt.clone(),
        name,
    };
    let file = format!("{}.escrow-key.json", proof.words());
    save(&file, key.to_json().as_bytes())
}

#[derive(Properties, PartialEq)]
pub struct TechnicalProps {
    #[prop_or_default]
    pub children: Html,
    pub proof: Option<Proof>,
    /// The salt in hex, for whoever may see it.
    #[prop_or_default]
    pub salt: Option<AttrValue>,
    #[prop_or_default]
    pub link: Option<AttrValue>,
    /// The file to use in a command that checks the seal without this site.
    #[prop_or_default]
    pub command_for: Option<AttrValue>,
}

/// For people who want to know how it works or to check it in another way.
#[component]
pub fn Technical(props: &TechnicalProps) -> Html {
    let copy = |value: String| {
        html! { <span class="hex"><Copyable mono=true {value} /></span> }
    };
    let no_salt = |salt: &AttrValue| salt.as_str() == *Salt::NONE.expose_hex();
    let command = props.salt.as_ref().zip(props.command_for.as_ref());
    html! {
        <Panel title="Technical details" collapsible=true collapsed=true fill={PanelFill::Plain} class="no-print">
            <Stack>
                <DescriptionList>
                    if let Some(proof) = &props.proof {
                        <DescriptionItem term="Proof" wide=true>{ copy(proof.to_string()) }</DescriptionItem>
                        if let Some(link) = &props.link {
                            <DescriptionItem term="Link" wide=true>{ copy(link.to_string()) }</DescriptionItem>
                        }
                    }
                    if let Some(salt) = &props.salt {
                        <DescriptionItem term="Salt" wide=true>
                            if no_salt(salt) { { "None, because guessing isn't prevented" } } else { { copy(salt.to_string()) } }
                        </DescriptionItem>
                    }
                    { props.children.clone() }
                </DescriptionList>
                if let Some((salt, file)) = command {
                    <Field label="Check it without this site" hint={format!("Save the original as {file} first. The result should be the same as the proof, without the “v1-”.")}>
                        <Copyable variant={CopyableVariant::Field} mono=true
                            value={format!("openssl dgst -sha256 -mac HMAC -macopt hexkey:{salt} {file}")} />
                    </Field>
                }
            </Stack>
        </Panel>
    }
}

#[derive(Properties, PartialEq)]
pub struct ProblemProps {
    pub problem: Option<Problem>,
}

#[component]
pub fn ProblemAlert(props: &ProblemProps) -> Html {
    match &props.problem {
        None => Html::default(),
        // They closed it themselves, so nothing went wrong.
        Some(problem) if problem.message == DECLINED => html! {
            <Alert tone={Tone::Info}>{ problem.message.clone() }</Alert>
        },
        Some(problem) => html! {
            <Alert tone={Tone::Danger} title="That didn't work">{ problem.message.clone() }</Alert>
        },
    }
}

/// How wide a page is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Width {
    #[default]
    Wide,
    Middle,
    /// For something to read or fill in from top to bottom.
    Form,
}

#[derive(Properties, PartialEq)]
pub struct PageProps {
    #[prop_or_default]
    pub children: Html,
    /// For the browser's tab.
    pub title: AttrValue,
    #[prop_or_default]
    pub width: Width,
}

#[component]
pub fn Page(props: &PageProps) -> Html {
    use_effect_with(props.title.clone(), |title| {
        crate::browser::set_title(title)
    });
    let width = match props.width {
        Width::Wide => None,
        Width::Middle => Some("page--mid"),
        Width::Form => Some("page--form"),
    };
    html! {
        <div class={classes!("page", width)}>
            <Stack gap={Space::Xl}>{ props.children.clone() }</Stack>
        </div>
    }
}

#[derive(Properties, PartialEq)]
pub struct FileButtonProps {
    pub on_files: Callback<Vec<SelectedFile>>,
    pub children: Html,
    #[prop_or_default]
    pub variant: ButtonVariant,
    #[prop_or_default]
    pub icon: Option<IconData>,
}

/// Chooses a file without taking up the room of a [`FileDrop`].
#[component]
pub fn FileButton(props: &FileButtonProps) -> Html {
    let input = use_node_ref();
    let choose = {
        let input = input.clone();
        Callback::from(move |_: MouseEvent| {
            if let Some(input) = input.cast::<web_sys::HtmlElement>() {
                input.click();
            }
        })
    };
    html! {
        <>
            <Button variant={props.variant} icon={props.icon} on_click={choose}>{ props.children.clone() }</Button>
            <div hidden=true><FileDrop on_files={props.on_files.clone()} input_ref={input} /></div>
        </>
    }
}

#[derive(Properties, PartialEq)]
pub struct NoticeProps {
    pub title: AttrValue,
    pub icon: IconData,
    #[prop_or_default]
    pub tone: Tone,
    /// Tells people who can't see the page about it at once.
    #[prop_or_default]
    pub alert: bool,
    /// What it means.
    #[prop_or_default]
    pub text: Html,
    #[prop_or_default]
    pub actions: Html,
    /// Somewhere to put it right, below the rest.
    #[prop_or_default]
    pub children: Html,
}

/// A page that says one thing, usually that something is wrong.
#[component]
pub fn Notice(props: &NoticeProps) -> Html {
    let mark = match props.tone {
        Tone::Warn => Some("is-warn"),
        Tone::Danger => Some("is-danger"),
        _ => None,
    };
    html! {
        <Page title={props.title.clone()} width={Width::Form}>
            <Card class="roomy notice">
                <div class="centred" role={props.alert.then_some("alert")}>
                    <span class={classes!("mark", "mark--large", mark)}><Icon icon={props.icon} /></span>
                    <Heading level={HeadingLevel::H1} size={TextSize::Xxl}>{ props.title.clone() }</Heading>
                    if props.text != Html::default() { <div class="notice__text">{ props.text.clone() }</div> }
                    if props.actions != Html::default() { <Cluster justify={Justify::Center} gap={Space::Sm}>{ props.actions.clone() }</Cluster> }
                </div>
                { props.children.clone() }
            </Card>
        </Page>
    }
}

#[derive(Properties, PartialEq)]
pub struct LostProps {
    pub title: AttrValue,
    pub icon: IconData,
    #[prop_or_default]
    pub tone: Tone,
    pub text: Html,
    /// The words that led nowhere, so that a mistake in them can be put right.
    #[prop_or_default]
    pub tried: Option<Words>,
}

/// A link that leads nowhere, with somewhere to type its six words instead.
#[component]
pub fn Lost(props: &LostProps) -> Html {
    let navigator = use_navigator().expect("pages are always inside a router");
    let tried = props.tried;
    let typed =
        use_state(|| AttrValue::from(tried.map_or_else(String::new, |tried| tried.spaced())));
    let problem = use_state(String::new);
    let find = {
        let (typed, problem) = (typed.clone(), problem.clone());
        Callback::from(move |event: SubmitEvent| {
            event.prevent_default();
            match Reference::parse(&typed) {
                Ok(reference) if tried == Some(reference.words()) => {
                    problem.set("There's no seal with these words. Check each one.".into());
                }
                // Looking for a record of this one could find somebody else's seal.
                Ok(Reference::Proof(proof)) if Reference::is_standalone(&typed) => {
                    navigator.push(&Route::Standalone {
                        proof: proof.to_base64url(),
                    });
                }
                Ok(Reference::Proof(proof)) => navigator.push(&Route::FullPermalink {
                    words: proof.words().to_string(),
                    proof: proof.to_hex().to_string(),
                }),
                Ok(reference) => navigator.push(&Route::Permalink {
                    words: reference.words().to_string(),
                }),
                Err(ReferenceError::Empty) => problem.set("Type the six words.".into()),
                Err(err) => problem.set(err.to_string()),
            }
        })
    };
    html! {
        <Notice title={props.title.clone()} icon={props.icon} tone={props.tone} text={props.text.clone()}>
            <form class="lost" onsubmit={find}>
                <Field label="Six words" hint="Small spelling mistakes are fine." error={field_error(&problem)}>
                    <div class="ask">
                        <TextInput size={Size::Large} autocomplete="off" value={(*typed).clone()} on_input={let typed = typed.clone(); move |text: String| typed.set(text.into())} />
                        <Button size={Size::Large} kind={ButtonKind::Submit} variant={ButtonVariant::Primary}>{ "Find it" }</Button>
                    </div>
                </Field>
            </form>
        </Notice>
    }
}

/// What a field shows for a mistake, which is nothing if there isn't one.
pub fn field_error(text: &str) -> Html {
    if text.is_empty() {
        Html::default()
    } else {
        html! { { text.to_owned() } }
    }
}

#[component]
pub fn NotFound() -> Html {
    html! {
        <Lost title="There's nothing here" icon={icons::SEARCH_X}
            text={html! { { "Check that you copied the whole link, or type the six words. If it was one of your seals, its time may have run out." } }} />
    }
}
