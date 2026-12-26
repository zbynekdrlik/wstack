use std::cell::RefCell;

use leptos::prelude::*;
use wasm_bindgen::JsValue;
use web_sys::{CssStyleSheet, Element, FontFace, FontFaceDescriptors};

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

const PAGE: &str = include_str!("../../page.css");
const CONTROLS: &str = include_str!("../../look.css");

fn in_layer() -> String {
    format!("@layer ws {{{PAGE}}}")
}

/// Our look, as it is on the page.
#[derive(Default)]
struct Look {
    sheet: Option<CssStyleSheet>,
    /// In a browser that makes no sheets.
    styles: Vec<Element>,
    fonts: Vec<FontFace>,
}

thread_local! {
    /// How many wear it, and what was put on.
    static WORN: RefCell<(usize, Look)> = RefCell::default();
}

/// Gives the page our look for good: the colours and letters as variables (`--accent`,
/// `--display`…), and the shapes of the controls. Called again it does nothing.
///
/// Nothing has to be served or copied for it, and it works under a strict content security policy.
/// Only Safari before 16.4 needs `style-src 'unsafe-inline'` there.
///
/// The variables and what the page itself looks like give way to the application's own rules; one
/// that has layers of its own names ours before them: `@layer ws, app;`. The
/// `ws-` classes do not, unless its rule says more, as `.mixer .ws-fader` does.
///
/// An application with a look of its own that takes only [`PinPage`](super::PinPage) does not call
/// this.
pub fn look() {
    std::mem::forget(Worn::new());
}

/// The page has our look for as long as one of these is there.
pub(super) struct Worn(());

impl Worn {
    pub fn new() -> Self {
        WORN.with_borrow_mut(|(count, look)| {
            *count += 1;
            if *count == 1
                && let Err(error) = look.put_on()
            {
                leptos::logging::warn!("the look is not complete: {error:?}");
            }
        });
        Self(())
    }
}

impl Drop for Worn {
    fn drop(&mut self) {
        let look = WORN.with_borrow_mut(|(count, look)| {
            *count -= 1;
            (*count == 0).then(|| std::mem::take(look))
        });
        if let Some(look) = look {
            look.take_off();
        }
    }
}

impl Look {
    fn put_on(&mut self) -> Result<(), JsValue> {
        // Safari has had both since 16.4.
        match CssStyleSheet::new() {
            Ok(sheet) => {
                sheet.replace_sync(&format!("{}\n{CONTROLS}", in_layer()))?;
                // A new list: some browsers do not let the old one be changed.
                let sheets = document().adopted_style_sheets().slice(0, u32::MAX);
                sheets.push(&sheet);
                document().set_adopted_style_sheets(&sheets);
                self.sheet = Some(sheet);
            }
            Err(_) => self.styles()?,
        }
        for font in FONTS {
            let more = FontFaceDescriptors::new();
            more.set_weight(font.weight);
            more.set_unicode_range(font.letters);
            // The browser gets a copy: the program's memory may move while it reads.
            let file = js_sys::Uint8Array::from(font.file);
            let font = FontFace::new_with_js_u8_array_and_descriptors(font.family, &file, &more)?;
            document().fonts().add(&font)?;
            self.fonts.push(font);
        }
        Ok(())
    }

    /// Safari has layers only since 15.4. Before that the page's own look can only be in front of the
    /// application's rules, and gives way to those that say as much as ours.
    fn styles(&mut self) -> Result<(), JsValue> {
        let head = document().head().ok_or("the page has no head")?;
        let has_layers = js_sys::Reflect::has(&window(), &"CSSLayerBlockRule".into())?;
        let page = if has_layers { in_layer() } else { PAGE.into() };
        for (css, before) in [(&*page, head.first_child()), (CONTROLS, None)] {
            let style = document().create_element("style")?;
            style.set_text_content(Some(css));
            head.insert_before(&style, before.as_ref())?;
            self.styles.push(style);
        }
        Ok(())
    }

    fn take_off(self) {
        if let Some(ours) = &self.sheet {
            let sheets = document().adopted_style_sheets();
            let ours: &JsValue = ours;
            let others = sheets.filter(&mut |sheet, _, _| sheet != *ours);
            document().set_adopted_style_sheets(&others);
        }
        for style in &self.styles {
            style.remove();
        }
        for font in &self.fonts {
            document().fonts().delete(font);
        }
    }
}
