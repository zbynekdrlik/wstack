//! What a pointer does, and what comes of it.

/// The `PointerEvent.pointerType` of a browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Mouse,
    Pen,
    Touch,
}

impl Pointer {
    #[must_use]
    pub fn named(kind: &str) -> Option<Self> {
        match kind {
            "mouse" => Some(Self::Mouse),
            "pen" => Some(Self::Pen),
            "touch" => Some(Self::Touch),
            _ => None,
        }
    }
}

/// A pointer goes down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Down {
    pub id: i32,
    pub kind: Option<Pointer>,
    /// The browser's `isPrimary`: no other pointer of its kind is down.
    pub primary: bool,
}

impl Down {
    /// A finger.
    #[must_use]
    pub fn touch(id: i32, primary: bool) -> Self {
        let kind = Some(Pointer::Touch);
        Self { id, kind, primary }
    }

    /// Whether it says that a held pointer of the kind `held` is gone. A mouse says nothing about
    /// a finger.
    #[must_use]
    pub fn ends(self, held: Option<Pointer>) -> bool {
        self.primary && self.kind == held
    }
}

/// A press that a control took.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Taken {
    pub start: Start,
    /// The touch that it ended.
    pub lost: Option<Lost>,
}

/// Where a touch started.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Start {
    /// What the control showed.
    pub shown: f64,
    /// What the server had told.
    pub told: f64,
    /// Whether it showed its own position.
    pub local: bool,
    pub from: f64,
}

/// A touch whose end the browser did not tell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lost {
    pub pointer: i32,
    pub end: End,
}

/// The end of a touch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    /// It was another control's.
    NotMine,
    /// This position is still to be sent.
    Send(f64),
    /// All was sent.
    Released,
}

impl End {
    #[must_use]
    pub fn ends_touch(self) -> bool {
        self != Self::NotMine
    }
}

/// The end of a touch: whether it was this control's (`mine`), and what was left to send.
#[must_use]
pub fn touch_end(mine: bool, last: Option<f64>) -> End {
    match (mine, last) {
        (_, Some(value)) => End::Send(value),
        (true, None) => End::Released,
        (false, None) => End::NotMine,
    }
}

/// One picture of a control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    /// What to show. `None` before the server told anything.
    pub pos: Option<f64>,
    pub send: Option<f64>,
}

impl Motion {
    pub(super) fn shows(pos: f64) -> Self {
        Self {
            pos: Some(pos),
            send: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_touch_ends_with_a_send_a_release_or_nothing() {
        assert_eq!(touch_end(true, Some(0.4)), End::Send(0.4));
        assert_eq!(touch_end(false, Some(-0.5)), End::Send(-0.5));
        assert_eq!(touch_end(true, None), End::Released);
        assert_eq!(touch_end(false, None), End::NotMine);
        assert!(End::Send(0.4).ends_touch() && End::Released.ends_touch());
        assert!(!End::NotMine.ends_touch());
    }

    #[test]
    fn only_a_first_pointer_of_its_kind_ends_a_held_one() {
        let held = Some(Pointer::Touch);
        assert!(Down::touch(2, true).ends(held));
        assert!(!Down::touch(2, false).ends(held), "a second finger");
        let mouse = Down {
            id: 1,
            kind: Pointer::named("mouse"),
            primary: true,
        };
        assert!(!mouse.ends(held) && mouse.ends(Some(Pointer::Mouse)));
    }

    #[test]
    fn a_pointer_is_known_by_its_name() {
        let named = ["mouse", "pen", "touch", ""].map(Pointer::named);
        assert_eq!(
            named,
            [
                Some(Pointer::Mouse),
                Some(Pointer::Pen),
                Some(Pointer::Touch),
                None
            ]
        );
    }
}
