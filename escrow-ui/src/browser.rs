//! Small jobs that only the browser can do.

use escrow_proof::{Card, Proof};
use jiff::Timestamp;
use js_sys::{Array, Date, Object, Promise, Reflect, Uint8Array};
use qrcodegen::{QrCode, QrCodeEcc};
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

/// "2026-05-04", in the visitor's time zone, which is how a date field writes it.
pub fn calendar_day(at: Timestamp) -> String {
    let day = Date::new(&JsValue::from_f64(at.as_millisecond() as f64));
    format!(
        "{:04}-{:02}-{:02}",
        day.get_full_year(),
        day.get_month() + 1,
        day.get_date()
    )
}

/// The last moment of a day such as "2026-05-04", in the visitor's time zone.
pub fn end_of_day(day: &str) -> Option<Timestamp> {
    // Without a zone, this is read as local time.
    let end = Date::parse(&format!("{day}T23:59:59"));
    end.is_finite()
        .then(|| Timestamp::from_millisecond(end as i64).ok())
        .flatten()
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

/// Draws a seal, its words and a code to scan for its link as a PNG, to send or print. The words alone
/// aren't enough to check something for certain.
pub async fn picture(proof: Proof, link: &str) -> Option<Blob> {
    let origin = origin();
    let site = origin.split_once("://").map_or("", |(_, site)| site);
    let svg = Card { proof, site }.to_svg();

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
    canvas.set_width(Card::WIDTH);
    canvas.set_height(Card::HEIGHT);
    let context: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    context
        .draw_image_with_html_image_element(&image, 0.0, 0.0)
        .ok()?;
    draw_code(&context, link)?;
    let done = Promise::new(&mut |resolve, _| {
        let _ = canvas.to_blob(&resolve);
    });
    JsFuture::from(done).await.ok()?.dyn_into().ok()
}

/// Draws a code to scan in the bottom right corner, where a card has nothing else.
fn draw_code(context: &CanvasRenderingContext2d, link: &str) -> Option<()> {
    const ROOM: i32 = 200;
    const MARGIN: i32 = 20;
    let code = QrCode::encode_text(link, QrCodeEcc::Low).ok()?;
    // Whole pixels keep it sharp, which is what makes it easy to scan.
    let scale = (ROOM / code.size()).max(1);
    let side = code.size() * scale;
    let (left, top) = (
        Card::WIDTH as i32 - side - MARGIN,
        Card::HEIGHT as i32 - side - MARGIN,
    );
    context.set_fill_style_str("#2a0719");
    for (x, y) in (0..code.size()).flat_map(|y| (0..code.size()).map(move |x| (x, y))) {
        if code.get_module(x, y) {
            let (x, y) = (left + x * scale, top + y * scale);
            context.fill_rect(x.into(), y.into(), scale.into(), scale.into());
        }
    }
    Some(())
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
