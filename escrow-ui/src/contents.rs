//! Showing what was in a seal, once this device has checked it.

use std::rc::Rc;

use escrow_api::{Opening, Original, OriginalKind};
use escrow_proof::{Proof, Salt, verify};
use yew::prelude::*;
use yewi::prelude::*;

use crate::api::{self, Result};
use crate::browser::{blob, describe_size, save};
use crate::check::picture_type;
use crate::components::{Loader, use_load};

/// More text than this is only offered as a download, because it would make the page slow.
const MAX_SHOWN_TEXT: usize = 256 * 1024;

pub struct Contents {
    pub bytes: Rc<[u8]>,
    /// Whether the bytes and salt make the proof. The server's word isn't taken for it.
    pub genuine: bool,
}

pub async fn fetch(proof: Proof, salt: &Salt) -> Result<Contents> {
    let bytes = api::content(proof).await?;
    Ok(Contents {
        genuine: verify(&proof, salt, &bytes),
        bytes: bytes.into(),
    })
}

/// Fetches and checks the original, if the server has it.
#[hook]
pub fn use_contents(proof: Option<Proof>, opening: Option<&Opening>) -> Loader<Option<Contents>> {
    let key = opening
        .filter(|opening| opening.original.is_some())
        .and_then(|opening| Some((proof?, *opening.salt.expose())));
    use_load(key, |key| async move {
        match key {
            Some((proof, salt)) => fetch(proof, &Salt::from_bytes(salt)).await.map(Some),
            None => Ok(None),
        }
    })
}

pub fn file_name(original: &Original) -> String {
    original
        .name
        .clone()
        .unwrap_or_else(|| "message.txt".into())
}

#[derive(Properties, PartialEq)]
pub struct ContentsProps {
    pub original: Original,
    pub bytes: Rc<[u8]>,
}

#[component]
pub fn ContentsView(props: &ContentsProps) -> Html {
    let text = (props.original.kind == OriginalKind::Text && props.bytes.len() <= MAX_SHOWN_TEXT)
        .then(|| std::str::from_utf8(&props.bytes).ok())
        .flatten();
    let name = file_name(&props.original);
    let download = {
        let (name, bytes) = (name.clone(), props.bytes.clone());
        Callback::from(move |_: MouseEvent| {
            save(&name, &bytes);
        })
    };
    let picture = use_picture(&props.bytes, text.is_none());

    html! {
        <Stack>
            if let Some(text) = text {
                <div class="content">{ text.to_owned() }</div>
                <Cluster><CopyButton variant={ButtonVariant::Default} value={text.to_owned()}>{ "Copy text" }</CopyButton><Button icon={icons::DOWNLOAD} on_click={download}>{ "Save as file" }</Button></Cluster>
            } else {
                if let Some(url) = picture {
                    <img class="preview" src={url} alt="The picture that was sealed" />
                }
                <Cluster justify={Justify::Between}>
                    <Text><b>{ name }</b>{ format!(" ({})", describe_size(props.original.size)) }</Text>
                    <Button icon={icons::DOWNLOAD} on_click={download}>{ "Save file" }</Button>
                </Cluster>
                <Text size={TextSize::Sm} color={TextColor::Muted}>{ "The name was chosen by whoever sealed it, and isn't part of the seal. Only open files from people you trust." }</Text>
            }
        </Stack>
    }
}

/// An address for the picture, which stops working when the page is left.
#[hook]
fn use_picture(bytes: &Rc<[u8]>, wanted: bool) -> Option<AttrValue> {
    let url = use_state(|| None);
    {
        let url = url.clone();
        use_effect_with((bytes.clone(), wanted), move |(bytes, wanted)| {
            let made = picture_type(bytes)
                .filter(|_| *wanted)
                .and_then(|kind| blob(bytes, kind))
                .and_then(|blob| web_sys::Url::create_object_url_with_blob(&blob).ok());
            url.set(made.clone().map(AttrValue::from));
            move || {
                if let Some(made) = made {
                    let _ = web_sys::Url::revoke_object_url(&made);
                }
            }
        });
    }
    (*url).clone()
}
