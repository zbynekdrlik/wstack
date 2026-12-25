use std::cell::Cell;

use leptos::prelude::*;
use wasm_bindgen::JsValue;
use web_sys::{CssStyleSheet, FontFace, FontFaceDescriptors};

const LATIN: &str = "U+0000-00FF, U+2000-206F, U+2212, U+221E";
const LATIN_MORE: &str = "U+0100-02FF, U+1E00-1EFF, U+20A0-20CF";

struct Font {
    family: &'static str,
    weight: &'static str,
    letters: &'static str,
    file: &'static [u8],
}

macro_rules! font {
    ($family:literal, $weight:literal, $letters:ident, $file:literal) => {
        Font {
            family: $family,
            weight: $weight,
            letters: $letters,
            file: include_bytes!(concat!("../../fonts/", $file)),
        }
    };
}

#[rustfmt::skip]
const FONTS: [Font; 6] = [
    font!("Barlow", "600", LATIN, "barlow-latin-600-normal.woff2"),
    font!("Barlow", "600", LATIN_MORE, "barlow-latin-ext-600-normal.woff2"),
    font!("Barlow Condensed", "700", LATIN, "barlow-condensed-latin-700-normal.woff2"),
    font!("Barlow Condensed", "700", LATIN_MORE, "barlow-condensed-latin-ext-700-normal.woff2"),
    font!("JetBrains Mono", "600", LATIN, "jetbrains-mono-latin-600-normal.woff2"),
    font!("JetBrains Mono", "600", LATIN_MORE, "jetbrains-mono-latin-ext-600-normal.woff2"),
];

thread_local! {
    static IS_THERE: Cell<bool> = const { Cell::new(false) };
}

/// Gives the page our look: the colours and letters as variables (`--accent`, `--display`…), and
/// the shapes of the controls. Called again it does nothing.
///
/// Nothing has to be served or copied for it, and it works under a strict content security policy.
/// The variables and what the page itself looks like give way to the application's own rules; one
/// that has layers of its own names ours before them: `@layer ws, app;`. The
/// `ws-` classes do not, unless its rule says more, as `.mixer .ws-fader` does.
pub fn look() {
    if IS_THERE.replace(true) {
        return;
    }
    if let Err(error) = sheet().and_then(|()| fonts()) {
        leptos::logging::warn!("the look is not complete: {error:?}");
    }
}

fn sheet() -> Result<(), JsValue> {
    let sheet = CssStyleSheet::new()?;
    sheet.replace_sync(include_str!("../../look.css"))?;
    // A new list: some browsers do not let the old one be changed.
    let sheets = document().adopted_style_sheets().slice(0, u32::MAX);
    sheets.push(&sheet);
    document().set_adopted_style_sheets(&sheets);
    Ok(())
}

fn fonts() -> Result<(), JsValue> {
    for font in FONTS {
        let more = FontFaceDescriptors::new();
        more.set_weight(font.weight);
        more.set_unicode_range(font.letters);
        // The browser gets a copy: the program's memory may move while it reads.
        let file = js_sys::Uint8Array::from(font.file);
        let font = FontFace::new_with_js_u8_array_and_descriptors(font.family, &file, &more)?;
        document().fonts().add(&font)?;
    }
    Ok(())
}
