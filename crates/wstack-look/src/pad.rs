/// The most that is typed: no PIN of ours is longer.
const MOST: usize = 12;

/// A key of a [`Pad`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Digit(char),
    /// Takes everything away.
    Clear,
    /// Takes the last digit away.
    Back,
    Enter,
}

impl Key {
    /// The key of a keyboard, by the name that the browser gives it.
    #[must_use]
    pub fn of(name: &str) -> Option<Self> {
        let mut letters = name.chars();
        match (name, letters.next(), letters.next()) {
            ("Backspace", ..) => Some(Self::Back),
            ("Escape" | "Delete", ..) => Some(Self::Clear),
            ("Enter", ..) => Some(Self::Enter),
            (_, Some(digit), None) if digit.is_ascii_digit() => Some(Self::Digit(digit)),
            _ => None,
        }
    }
}

/// What is typed on a keypad for a PIN.
#[derive(Clone, Debug, Default)]
pub struct Pad {
    digits: Option<usize>,
    pin: String,
}

impl Pad {
    /// With `digits` a PIN is complete with so many; without, when somebody presses ENTER.
    #[must_use]
    pub fn new(digits: Option<usize>) -> Self {
        Self {
            digits,
            pin: String::new(),
        }
    }

    /// Presses `key`: the PIN, when it is complete with it.
    pub fn press(&mut self, key: Key) -> Option<String> {
        match key {
            Key::Clear => self.pin.clear(),
            Key::Back => {
                self.pin.pop();
            }
            Key::Digit(digit) if self.pin.len() < self.digits.unwrap_or(MOST) => {
                self.pin.push(digit);
                if self.digits == Some(self.pin.len()) {
                    return Some(self.pin.clone());
                }
            }
            Key::Enter if self.digits.is_none() && !self.pin.is_empty() => {
                return Some(self.pin.clone());
            }
            Key::Digit(_) | Key::Enter => {}
        }
        None
    }

    /// How many digits are typed.
    #[must_use]
    pub fn typed(&self) -> usize {
        self.pin.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(pad: &mut Pad, digits: &str) -> Option<String> {
        let mut last = None;
        for digit in digits.chars() {
            last = pad.press(Key::Digit(digit));
        }
        last
    }

    #[test]
    fn a_pin_is_complete_with_its_last_digit() {
        let mut pad = Pad::new(Some(4));
        assert_eq!(typed(&mut pad, "123"), None);
        assert_eq!(pad.press(Key::Enter), None, "it is too short");
        assert_eq!(typed(&mut pad, "4").as_deref(), Some("1234"));
        assert_eq!(typed(&mut pad, "5"), None, "once is enough");
        assert_eq!(pad.typed(), 4);
        assert_eq!(pad.press(Key::Enter), None);
    }

    #[test]
    fn a_pin_of_any_length_waits_for_enter() {
        let mut pad = Pad::new(None);
        assert_eq!(pad.press(Key::Enter), None, "nothing is typed");
        assert_eq!(typed(&mut pad, "123456"), None);
        assert_eq!(pad.press(Key::Enter).as_deref(), Some("123456"));
        typed(&mut pad, "7890123");
        assert_eq!(pad.press(Key::Enter).as_deref(), Some("123456789012"));
    }

    #[test]
    fn digits_are_taken_away() {
        let mut pad = Pad::new(Some(4));
        typed(&mut pad, "123");
        assert_eq!(pad.press(Key::Back), None);
        assert_eq!(pad.typed(), 2);
        assert_eq!(typed(&mut pad, "98").as_deref(), Some("1298"));
        assert_eq!(pad.press(Key::Clear), None);
        assert_eq!(pad.typed(), 0);
        assert_eq!(pad.press(Key::Back), None);
    }

    #[test]
    fn a_keyboard_has_the_same_keys() {
        assert_eq!(Key::of("7"), Some(Key::Digit('7')));
        assert_eq!(Key::of("Backspace"), Some(Key::Back));
        assert_eq!(Key::of("Escape"), Some(Key::Clear));
        assert_eq!(Key::of("Delete"), Some(Key::Clear));
        assert_eq!(Key::of("Enter"), Some(Key::Enter));
        for other in ["a", "F1", "12", "", "٣", "Tab"] {
            assert_eq!(Key::of(other), None, "{other}");
        }
    }
}
