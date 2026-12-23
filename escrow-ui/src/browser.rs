//! Small jobs that only the browser can do.

use escrow_proof::{Detail, Proof, SealArt};
use jiff::Timestamp;
use js_sys::{Array, Date, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Blob, BlobPropertyBag, CanvasRenderingContext2d, HtmlAnchorElement, HtmlCanvasElement,
    HtmlImageElement, Url, Window,
};

pub fn window() -> Window {
    web_sys::window().expect("this only runs in a browser")
}

/// The address of the site, such as `https://escrow.example.com`.
pub fn origin() -> String {
    window().location().origin().unwrap_or_default()
}

pub fn set_title(title: &str) {
    if let Some(document) = window().document() {
        document.set_title(&format!("{title} · Escrow"));
    }
}

/// "4 May 2026", as the visitor's language writes it.
pub fn date(at: Timestamp) -> String {
    format(
        at,
        &[("day", "numeric"), ("month", "long"), ("year", "numeric")],
    )
}

/// "4 May 2026 at 10:12", in the visitor's time zone.
pub fn date_time(at: Timestamp) -> String {
    format(at, &[("dateStyle", "long"), ("timeStyle", "short")])
}

/// "2026-05-04 09:12:41 UTC", for keeping as evidence.
pub fn exact_time(at: Timestamp) -> String {
    let text = format!("{at:.0}");
    text.replace('T', " ").replace('Z', " UTC")
}

fn format(at: Timestamp, options: &[(&str, &str)]) -> String {
    let settings = Object::new();
    for (key, value) in options {
        let _ = Reflect::set(&settings, &(*key).into(), &(*value).into());
    }
    let language = window().navigator().language();
    let date = Date::new(&JsValue::from_f64(at.as_millisecond() as f64));
    date.to_locale_string(language.as_deref().unwrap_or("en"), &settings)
        .into()
}

pub fn describe_size(bytes: u64) -> String {
    const UNITS: [&str; 3] = ["KB", "MB", "GB"];
    if bytes < 1024 {
        return match bytes {
            1 => "1 byte".into(),
            _ => format!("{bytes} bytes"),
        };
    }
    let mut size = bytes as f64 / 1024.0;
    let mut unit = 0;
    while size >= 1023.95 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    let size = format!("{size:.1}");
    format!("{} {}", size.trim_end_matches(".0"), UNITS[unit])
}

pub fn blob(bytes: &[u8], kind: &str) -> Option<Blob> {
    let options = BlobPropertyBag::new();
    options.set_type(kind);
    let parts = Array::of1(&Uint8Array::from(bytes));
    Blob::new_with_u8_array_sequence_and_options(&parts, &options).ok()
}

/// Offers something to be saved. It never opens in the page, whatever is in it.
pub fn save(name: &str, bytes: &[u8]) -> bool {
    blob(bytes, "application/octet-stream").is_some_and(|blob| save_blob(name, &blob))
}

pub fn save_blob(name: &str, blob: &Blob) -> bool {
    let save = || {
        let url = Url::create_object_url_with_blob(blob).ok()?;
        let document = window().document()?;
        let link: HtmlAnchorElement = document.create_element("a").ok()?.dyn_into().ok()?;
        link.set_href(&url);
        link.set_download(name);
        link.click();
        // Some browsers start reading only later, so don't take it away at once.
        gloo_timers::callback::Timeout::new(60_000, move || {
            let _ = Url::revoke_object_url(&url);
        })
        .forget();
        Some(())
    };
    save().is_some()
}

/// Draws a seal and its words as a PNG, to send or print.
pub async fn picture(proof: Proof) -> Option<Blob> {
    const WIDTH: u32 = 1200;
    const HEIGHT: u32 = 630;
    let words = proof.words().as_words();
    let art = SealArt::new(&proof).to_svg(Detail::Full).replacen(
        "<svg ",
        r#"<svg x="80" y="115" width="400" height="400" "#,
        1,
    );
    let line = |y: u32, words: &[&str]| {
        format!(
            r##"<text x="550" y="{y}" font-size="62" fill="#2a0719">{}</text>"##,
            words.join(" ")
        )
    };
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{HEIGHT}"><rect width="{WIDTH}" height="{HEIGHT}" fill="#fff"/>{art}<g font-family="Montserrat, Helvetica, Arial, sans-serif" font-weight="500">{}{}{}<text x="550" y="500" font-size="28" fill="#74204b">{}</text></g></svg>"##,
        line(210, &words[..2]),
        line(300, &words[2..4]),
        line(390, &words[4..]),
        escape(&origin().replace("https://", "").replace("http://", "")),
    );

    let url = Url::create_object_url_with_blob(&blob(svg.as_bytes(), "image/svg+xml")?).ok()?;
    let image = HtmlImageElement::new().ok()?;
    image.set_src(&url);
    let decoded = JsFuture::from(image.decode()).await;
    let _ = Url::revoke_object_url(&url);
    decoded.ok()?;

    let canvas: HtmlCanvasElement = window()
        .document()?
        .create_element("canvas")
        .ok()?
        .dyn_into()
        .ok()?;
    canvas.set_width(WIDTH);
    canvas.set_height(HEIGHT);
    let context: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    context
        .draw_image_with_html_image_element(&image, 0.0, 0.0)
        .ok()?;
    let done = Promise::new(&mut |resolve, _| {
        let _ = canvas.to_blob(&resolve);
    });
    JsFuture::from(done).await.ok()?.dyn_into().ok()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(0, "0 bytes")]
    #[case(1, "1 byte")]
    #[case(1023, "1023 bytes")]
    #[case(1024, "1 KB")]
    #[case(1536, "1.5 KB")]
    #[case(1024 * 1024 - 1, "1 MB")]
    #[case(32 * 1024 * 1024, "32 MB")]
    fn sizes(#[case] bytes: u64, #[case] expected: &str) {
        assert_eq!(describe_size(bytes), expected);
    }

    #[test]
    fn exact_times_say_which_zone_they_are_in() {
        let at: Timestamp = "2026-05-04T09:12:41.123Z".parse().unwrap();
        assert_eq!(exact_time(at), "2026-05-04 09:12:41 UTC");
    }
}
