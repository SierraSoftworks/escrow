//! What somebody typed or chose, and the proof it makes.

use escrow_api::{NewOriginal, OriginalKind, Problem};
use escrow_proof::{Proof, Prover, Salt, canonical_text, prove};
use js_sys::Uint8Array;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::Blob;
use yew::prelude::*;
use yewi::prelude::*;

use crate::api::problem;
use crate::browser::{blob, describe_size};
use crate::components::{FileButton, field_error};

/// How much of a file to read at once, so that a large one doesn't have to fit in memory.
const CHUNK: f64 = 4.0 * 1024.0 * 1024.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub kind: OriginalKind,
    pub text: AttrValue,
    pub file: Option<SelectedFile>,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            kind: OriginalKind::Text,
            text: AttrValue::default(),
            file: None,
        }
    }
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        match self.kind {
            OriginalKind::Text => self.text.is_empty(),
            OriginalKind::File => self.file.is_none(),
        }
    }

    pub fn size(&self) -> u64 {
        match self.kind {
            OriginalKind::Text => canonical_text(&self.text).len() as u64,
            OriginalKind::File => self.file.as_ref().map_or(0, |file| file.size),
        }
    }

    pub fn typed(&self) -> Option<&str> {
        (self.kind == OriginalKind::Text).then_some(self.text.as_str())
    }

    pub fn name(&self) -> Option<String> {
        let file = self.file.as_ref()?;
        (self.kind == OriginalKind::File).then(|| file.name.to_string())
    }

    pub fn describe(&self) -> NewOriginal {
        NewOriginal {
            kind: self.kind,
            name: self.name(),
        }
    }

    /// The exact bytes to send. They are always the ones that [`Self::prove`] reads.
    pub fn blob(&self) -> Option<Blob> {
        match self.kind {
            OriginalKind::Text => blob(canonical_text(&self.text).as_bytes(), "text/plain"),
            OriginalKind::File => self.file.as_ref().and_then(file_blob),
        }
    }

    pub async fn prove(&self, salt: &Salt) -> Result<Proof, Problem> {
        match self.kind {
            OriginalKind::Text => Ok(prove(salt, canonical_text(&self.text).as_bytes())),
            OriginalKind::File => {
                let file = self.blob().ok_or_else(|| problem("Choose a file first."))?;
                prove_blob(&file, salt).await.ok_or_else(|| {
                    problem("We couldn't read that file. It may have been moved or changed, so choose it again.")
                })
            }
        }
    }
}

async fn prove_blob(file: &Blob, salt: &Salt) -> Option<Proof> {
    let mut prover = Prover::new(salt);
    let mut start = 0.0;
    while start < file.size() {
        let end = (start + CHUNK).min(file.size());
        let chunk = file.slice_with_f64_and_f64(start, end).ok()?;
        let bytes = JsFuture::from(chunk.array_buffer()).await.ok()?;
        prover.update(&Uint8Array::new(&bytes).to_vec());
        start = end;
    }
    Some(prover.finish())
}

#[cfg(target_arch = "wasm32")]
pub fn file_blob(file: &SelectedFile) -> Option<Blob> {
    use wasm_bindgen::JsCast;
    file.js().clone().dyn_into().ok()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn file_blob(_: &SelectedFile) -> Option<Blob> {
    None
}

pub async fn read_text(file: &SelectedFile) -> Option<String> {
    let text = JsFuture::from(file_blob(file)?.text()).await.ok()?;
    text.as_string()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Proving {
    /// There is nothing to prove yet.
    Idle,
    Working,
    Done(Proof),
    Failed(Problem),
}

impl Proving {
    pub fn proof(&self) -> Option<Proof> {
        match self {
            Self::Done(proof) => Some(*proof),
            _ => None,
        }
    }
}

/// Keeps the proof of `draft` up to date as it changes.
#[hook]
pub fn use_proof(draft: &Draft, salt: Option<&Salt>) -> Proving {
    let state = use_state_eq(|| Proving::Idle);
    // Salts don't print or compare themselves, so compare them here.
    let key = salt.map(|salt| *salt.expose());
    {
        let state = state.clone();
        use_effect_with((draft.clone(), key), move |(draft, key)| {
            let current = std::rc::Rc::new(std::cell::Cell::new(true));
            match key {
                Some(key) if !draft.is_empty() => {
                    let (draft, salt) = (draft.clone(), Salt::from_bytes(*key));
                    let current = current.clone();
                    if draft.kind == OriginalKind::File {
                        state.set(Proving::Working);
                    }
                    spawn_local(async move {
                        let proof = draft.prove(&salt).await;
                        if current.get() {
                            state.set(proof.map_or_else(Proving::Failed, Proving::Done));
                        }
                    });
                }
                _ => state.set(Proving::Idle),
            }
            move || current.set(false)
        });
    }
    (*state).clone()
}

#[derive(Properties, PartialEq)]
pub struct OriginalInputProps {
    pub draft: Draft,
    pub on_change: Callback<Draft>,
    pub text_label: AttrValue,
    #[prop_or(AttrValue::Static("Your file"))]
    pub file_label: AttrValue,
    #[prop_or_default]
    pub hint: AttrValue,
    #[prop_or(AttrValue::Static("Photos, documents, anything."))]
    pub file_hint: AttrValue,
    /// What is wrong with it.
    #[prop_or_default]
    pub error: AttrValue,
    /// What the two choices are called.
    #[prop_or(["Text", "File"])]
    pub kinds: [&'static str; 2],
    /// Something to put beside the choice, which then goes below the field.
    #[prop_or_default]
    pub aside: Html,
}

/// Takes an original, as typed text or as a file.
#[component]
pub fn OriginalInput(props: &OriginalInputProps) -> Html {
    let set = |change: fn(&mut Draft, AttrValue)| {
        let (draft, on_change) = (props.draft.clone(), props.on_change.clone());
        move |value: AttrValue| {
            let mut draft = draft.clone();
            change(&mut draft, value);
            on_change.emit(draft);
        }
    };
    let on_kind = Callback::from(set(|draft, kind| {
        draft.kind = if kind == "file" {
            OriginalKind::File
        } else {
            OriginalKind::Text
        };
    }));
    let on_text = {
        let set = set(|draft, text| draft.text = text);
        Callback::from(move |text: String| set(text.into()))
    };
    let on_files = {
        let (draft, on_change) = (props.draft.clone(), props.on_change.clone());
        Callback::from(move |files: Vec<SelectedFile>| {
            let file = files.into_iter().next().or_else(|| draft.file.clone());
            on_change.emit(Draft {
                file,
                ..draft.clone()
            });
        })
    };

    let is_file = props.draft.kind == OriginalKind::File;
    let error = field_error(&props.error);
    let [text, file] = props.kinds;
    let kind = html! {
        <SegmentedControl label="Text or a file" value={if is_file { "file" } else { "text" }} on_change={on_kind}>
            <Segment value="text" icon={icons::TYPE}>{ text }</Segment>
            <Segment value="file" icon={icons::FILE}>{ file }</Segment>
        </SegmentedControl>
    };
    let input = match (&props.draft.file, is_file) {
        (_, false) => html! {
            <Field label={props.text_label.clone()} hint={props.hint.clone()} {error}>
                <TextArea rows={4} value={props.draft.text.clone()} on_input={on_text} />
            </Field>
        },
        (None, true) => html! {
            <Field label={props.file_label.clone()} hint={props.hint.clone()} {error}>
                <FileDrop label="Drop a file here, or choose one" {on_files} hint={props.file_hint.clone()} />
            </Field>
        },
        (Some(file), true) => html! {
            <Field label={props.file_label.clone()} hint={props.hint.clone()} {error} group=true>
                <div class="chosen">
                    <span class="mark"><Icon icon={icons::FILE} /></span>
                    <div class="row__text"><b class="title">{ file.name.clone() }</b><span class="dim">{ describe_size(file.size) }</span></div>
                    <FileButton variant={ButtonVariant::Subtle} {on_files}>{ "Change" }</FileButton>
                </div>
            </Field>
        },
    };
    html! {
        <Stack>
            if props.aside == Html::default() {
                { kind }
                { input }
            } else {
                { input }
                <div class="between">{ kind }{ props.aside.clone() }</div>
            }
        </Stack>
    }
}
