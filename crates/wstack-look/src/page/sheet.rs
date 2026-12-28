use std::cell::RefCell;

use leptos::prelude::*;
use wasm_bindgen::JsValue;
use web_sys::{CssStyleSheet, Element, FontFace, FontFaceDescriptors};

#[cfg(feature = "barlow")]
const LATIN: &str = "U+0000-00FF, U+2000-206F, U+2212, U+221E";
#[cfg(feature = "barlow")]
const LATIN_MORE: &str = "U+0100-02FF, U+1E00-1EFF, U+20A0-20CF";
/// Its files are made by `scripts/inter.sh`, with these letters.
#[cfg(feature = "inter")]
const INTER: &str = "U+0020-00FF, U+0152-0153, U+2000-206F, U+20AC, U+2122, U+2191, U+2193, U+2212";
#[cfg(feature = "inter")]
const INTER_MORE: &str = "U+0100-0151, U+0154-017F, U+0218-021B, U+1E9E";

struct Font {
    family: &'static str,
    weight: &'static str,
    letters: &'static str,
    file: &'static [u8],
}

#[cfg(any(feature = "barlow", feature = "inter"))]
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
const FONTS: &[Font] = &[
    #[cfg(feature = "barlow")]
    font!("Barlow", "600", LATIN, "barlow-latin-600-normal.woff2"),
    #[cfg(feature = "barlow")]
    font!("Barlow", "600", LATIN_MORE, "barlow-latin-ext-600-normal.woff2"),
    #[cfg(feature = "barlow")]
    font!("Barlow Condensed", "700", LATIN, "barlow-condensed-latin-700-normal.woff2"),
    #[cfg(feature = "barlow")]
    font!("Barlow Condensed", "700", LATIN_MORE, "barlow-condensed-latin-ext-700-normal.woff2"),
    #[cfg(feature = "barlow")]
    font!("JetBrains Mono", "600", LATIN, "jetbrains-mono-latin-600-normal.woff2"),
    #[cfg(feature = "barlow")]
    font!("JetBrains Mono", "600", LATIN_MORE, "jetbrains-mono-latin-ext-600-normal.woff2"),
    #[cfg(feature = "inter")]
    font!("Inter", "400 700", INTER, "inter-latin-400-700.woff2"),
    #[cfg(feature = "inter")]
    font!("Inter", "400 700", INTER_MORE, "inter-latin-ext-400-700.woff2"),
];

const PAGE: &str = include_str!("../../page.css");
const CONTROLS: &str = concat!(
    include_str!("../../look.css"),
    include_str!("../../parts.css")
);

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
/// A theme is chosen by the attribute `data-ws-theme` of `<html>`, `turquoise` or `blue`, also while
/// the page is open. Without it the page has the look that was there before the themes. The letters
/// of the themes come with the feature `inter`, those of the look without a theme with `barlow`, which
/// is on by default. Without either the page has the letters that the application gives it.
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

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::PAGE;

    type Tones = BTreeMap<&'static str, &'static str>;

    /// What the rules that begin with exactly this say of colours, by its name.
    fn tones(of: &str) -> Tones {
        let rule = PAGE.split_once(&format!("\n{of} {{")).expect(of).1;
        let rule = rule.split_once('}').expect("an end").0;
        let named = rule.split([';', '\n', '/']).filter_map(|one| {
            let (name, value) = one.trim().split_once(": ")?;
            (name.starts_with("--") && value.starts_with('#')).then_some((name, value))
        });
        named.collect()
    }

    const THEMES: [&str; 2] = [
        r#"[data-ws-theme="turquoise"]"#,
        r#"[data-ws-theme="blue"]"#,
    ];
    /// These mean something, and that is the same everywhere.
    const SAME: [&str; 9] = [
        "--mute",
        "--on-mute",
        "--cap-mark",
        "--green",
        "--yellow",
        "--red",
        "--live",
        "--warn",
        "--ok",
    ];

    #[test]
    fn a_theme_has_every_tone() {
        let all: BTreeSet<_> = tones(":root").into_keys().collect();
        for theme in THEMES {
            let own: BTreeSet<_> = tones(theme).into_keys().chain(SAME).collect();
            assert_eq!(own, all, "{theme}");
        }
    }

    /// How bright it is to an eye, by WCAG 2.
    fn light(of: &str) -> f64 {
        let digits = &of[1..];
        let part = |n: usize| {
            let two = match digits.len() {
                3 => digits[n..=n].repeat(2),
                _ => digits[2 * n..2 * n + 2].to_owned(),
            };
            let part = f64::from(u8::from_str_radix(&two, 16).expect(of)) / 255.0;
            if part <= 0.04045 {
                part / 12.92
            } else {
                ((part + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(0) + 0.7152 * part(1) + 0.0722 * part(2)
    }

    #[test]
    fn every_text_can_be_read_where_it_stands() {
        const PAIRS: [(&str, &[&str]); 9] = [
            (
                "--text",
                &[
                    "--bg",
                    "--page",
                    "--bar",
                    "--section",
                    "--panel",
                    "--hi",
                    "--chosen",
                    "--field",
                ],
            ),
            (
                "--soft",
                &["--bg", "--bar", "--panel", "--hi", "--line", "--chosen"],
            ),
            (
                "--muted",
                &["--bg", "--page", "--bar", "--section", "--panel", "--hi"],
            ),
            ("--faint", &["--bg", "--page", "--bar"]),
            ("--link", &["--bg", "--bar", "--panel", "--hi", "--chosen"]),
            ("--on-accent", &["--accent"]),
            ("--accent", &["--bg", "--bar", "--panel"]),
            ("--warn", &["--bg", "--bar", "--panel"]),
            ("--ok", &["--bg", "--bar", "--panel"]),
        ];
        let root = tones(":root");
        for theme in [":root", THEMES[0], THEMES[1]] {
            let mut own = root.clone();
            own.extend(tones(theme));
            for (text, grounds) in PAIRS {
                for ground in grounds {
                    let (a, b) = (light(own[text]), light(own[ground]));
                    let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                    assert!(
                        contrast >= 4.5,
                        "{theme}: {text} on {ground} has {contrast:.2}"
                    );
                }
            }
        }
    }
}
