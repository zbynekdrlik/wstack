use std::cell::RefCell;

use leptos::prelude::*;
use wasm_bindgen::JsValue;
use web_sys::{CssStyleSheet, Element, FontFace, FontFaceDescriptors};

use crate::PAGE;

#[cfg(feature = "letters")]
const LATIN: &str = "U+0000-00FF, U+2000-206F, U+2212, U+221E";
#[cfg(feature = "letters")]
const LATIN_MORE: &str = "U+0100-02FF, U+1E00-1EFF, U+20A0-20CF";
/// Its files are made by `scripts/inter.sh`, with these letters.
#[cfg(feature = "letters")]
const INTER: &str = "U+0020-00FF, U+0152-0153, U+2000-206F, U+20AC, U+2122, U+2191, U+2193, U+2212";
#[cfg(feature = "letters")]
const INTER_MORE: &str = "U+0100-0151, U+0154-017F, U+0218-021B, U+1E9E";

struct Font {
    family: &'static str,
    weight: &'static str,
    letters: &'static str,
    file: &'static [u8],
}

#[cfg(feature = "letters")]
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
    #[cfg(feature = "letters")]
    font!("JetBrains Mono", "600", LATIN, "jetbrains-mono-latin-600-normal.woff2"),
    #[cfg(feature = "letters")]
    font!("JetBrains Mono", "600", LATIN_MORE, "jetbrains-mono-latin-ext-600-normal.woff2"),
    #[cfg(feature = "letters")]
    font!("Inter", "400 700", INTER, "inter-latin-400-700.woff2"),
    #[cfg(feature = "letters")]
    font!("Inter", "400 700", INTER_MORE, "inter-latin-ext-400-700.woff2"),
];

const CONTROLS: &str = concat!(
    include_str!("../../look.css"),
    include_str!("../../parts.css"),
    include_str!("../../over.css")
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

/// Gives the page our look for good: the colours, letters, sizes and corners as variables
/// (`--accent`, `--display`, `--text-base`, `--round-key`…), and the shapes of the controls. Called again it does nothing.
///
/// Nothing has to be served or copied for it, and it works under a strict content security policy.
/// Only Safari before 16.4 needs `style-src 'unsafe-inline'` there.
///
/// The variables and what the page itself looks like give way to the application's own rules; one
/// that has layers of its own names ours before them: `@layer ws, app;`. The
/// `ws-` classes do not, unless its rule says more, as `.mixer .ws-fader` does.
///
/// The look is turquoise. The attribute `data-ws-theme` of `<html>` chooses another theme, `blue`,
/// also while the page is open. The letters are in the program with the feature `letters`, which is on
/// by default; without it the page has those that the application gives it.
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

    use super::{CONTROLS, PAGE};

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

    const FIRST: &str = r#":root, [data-ws-theme="turquoise"]"#;
    const BLUE: &str = r#"[data-ws-theme="blue"]"#;
    /// These mean something, and that is the same everywhere.
    const SAME: [&str; 11] = [
        "--mute",
        "--on-mute",
        "--cap-mark",
        "--green",
        "--yellow",
        "--red",
        "--live",
        "--warn",
        "--ok",
        "--said-ok",
        "--said-bad",
    ];

    #[test]
    fn a_theme_has_every_tone() {
        let all: BTreeSet<_> = tones(FIRST).into_keys().collect();
        let own: BTreeSet<_> = tones(BLUE).into_keys().chain(SAME).collect();
        assert_eq!(own, all);
    }

    /// The names that begin with this and have a value.
    fn named(with: &str) -> BTreeSet<&'static str> {
        let lines = PAGE.lines().map(str::trim);
        let named = lines.filter_map(|line| line.split_once(": "));
        named
            .filter_map(|(name, _)| name.starts_with(with).then_some(name))
            .collect()
    }

    #[test]
    fn a_text_and_a_corner_take_their_size_by_its_name() {
        let (sizes, corners) = (named("--text-"), named("--round-"));
        assert_eq!((sizes.len(), corners.len()), (6, 4));
        let mut taken = BTreeSet::new();
        let css = [PAGE, CONTROLS].concat();
        for said in css.split(['{', ';', '}']).map(str::trim) {
            let Some((what, value)) = said.split_once(": ") else {
                continue;
            };
            let names = match what {
                "font" | "font-size" => &sizes,
                "border-radius" => &corners,
                _ => continue,
            };
            assert!(!value.contains("px"), "a size of its own: {said}");
            for name in value.split("var(").skip(1) {
                let name = name.split_once(')').expect(said).0;
                if name.starts_with("--text-") || name.starts_with("--round-") {
                    assert!(names.contains(name), "{name} is not known here: {said}");
                    taken.insert(name.to_owned());
                }
            }
        }
        assert_eq!(
            taken.len(),
            10,
            "one of the names is for nothing: {taken:?}"
        );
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
        const PAIRS: [(&str, &[&str]); 10] = [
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
                    "--said-ok",
                    "--said-bad",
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
            ("--red", &["--panel", "--hi"]),
        ];
        let root = tones(FIRST);
        for theme in [FIRST, BLUE] {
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
