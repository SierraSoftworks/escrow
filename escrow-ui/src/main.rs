//! Escrow's web pages.
//!
//! Seals are made and checked here, on the visitor's own device. The server is told only what the
//! author chose to leave with it, and is never asked whether something matches.

mod api;
mod app;
mod browser;
mod check;
mod components;
mod contents;
mod explain;
mod keep;
mod original;
mod pages;
mod passkey;
mod sso;

fn main() {
    console_error_panic_hook::set_once();
    yewi::install_styles();
    yew::Renderer::<app::App>::new().render();
}
