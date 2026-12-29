use crate::preview_stream::{Input, KeyAction, MouseAction, MouseButton, PreviewViewport};
use gpui::{
    Bounds, FocusHandle, Keystroke, Modifiers, MouseButton as GpuiMouseButton, Pixels, Point,
    ScrollDelta,
};
use std::{cell::Cell, rc::Rc};

/// Per-mounted-browser state used to translate native input into the preview protocol.
pub(super) struct State {
    pub(super) focus: FocusHandle,
    pub(super) bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pressed_buttons: (u64, u8),
}

impl State {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            bounds: Rc::new(Cell::new(None)),
            pressed_buttons: (0, 0),
        }
    }

    pub(super) fn buttons(&self, epoch: u64) -> u8 {
        let (press_epoch, buttons) = self.pressed_buttons;
        if epoch == press_epoch { buttons } else { 0 }
    }

    pub(super) fn set_buttons(&mut self, epoch: u64, buttons: u8) {
        self.pressed_buttons = (epoch, buttons);
    }

    pub(super) fn point(
        &self,
        position: Point<Pixels>,
        frame: Option<(u32, u32)>,
        viewport: Option<PreviewViewport>,
        clamp: bool,
    ) -> Option<(f64, f64)> {
        page_point(self.bounds.get()?, frame?, viewport?, position, clamp)
    }
}

/// The web's `previewStreamModifiers`: alt 1, ctrl 2, meta 4, shift 8.
pub(super) fn modifier_bits(modifiers: Modifiers) -> u8 {
    u8::from(modifiers.alt)
        | (u8::from(modifiers.control) << 1)
        | (u8::from(modifiers.platform) << 2)
        | (u8::from(modifiers.shift) << 3)
}

pub(super) fn mouse_button(button: GpuiMouseButton) -> Option<(MouseButton, u8)> {
    match button {
        GpuiMouseButton::Left => Some((MouseButton::Left, 1)),
        GpuiMouseButton::Right => Some((MouseButton::Right, 2)),
        GpuiMouseButton::Middle => Some((MouseButton::Middle, 4)),
        GpuiMouseButton::Navigate(_) => None,
    }
}

pub(super) fn button_for_buttons(buttons: u8) -> MouseButton {
    if buttons & 1 != 0 {
        MouseButton::Left
    } else if buttons & 2 != 0 {
        MouseButton::Right
    } else if buttons & 4 != 0 {
        MouseButton::Middle
    } else {
        MouseButton::None
    }
}

pub(super) fn mouse(
    action: MouseAction,
    (x, y): (f64, f64),
    button: MouseButton,
    buttons: u8,
    click_count: usize,
    modifiers: Modifiers,
) -> Input {
    Input::Mouse {
        action,
        x,
        y,
        button,
        buttons,
        click_count: u32::try_from(click_count).unwrap_or(u32::MAX),
        modifiers: modifier_bits(modifiers),
    }
}

pub(super) fn wheel(
    (x, y): (f64, f64),
    delta: ScrollDelta,
    viewport: PreviewViewport,
    modifiers: Modifiers,
) -> Input {
    // GPUI reports positive deltas for scrolling up/left; the protocol follows DOM wheel
    // deltas, where positive scrolls down/right.
    let viewport = gpui::size(
        gpui::px(viewport.width as f32),
        gpui::px(viewport.height as f32),
    );
    let pixels = delta.pixel_delta(gpui::px(16.), viewport);
    Input::Wheel {
        x,
        y,
        delta_x: -f64::from(pixels.x),
        delta_y: -f64::from(pixels.y),
        modifiers: modifier_bits(modifiers),
    }
}

struct DomKey {
    key: String,
    code: String,
    key_code: u32,
    text: Option<String>,
}

pub(super) fn key_input(action: KeyAction, keystroke: &Keystroke) -> Option<Input> {
    let key = dom_key(keystroke)?;
    let text = match action {
        KeyAction::Down => key.text,
        KeyAction::Up => None,
    };
    Some(Input::Key {
        action,
        key: key.key,
        code: key.code,
        key_code: Some(key.key_code),
        text,
        modifiers: modifier_bits(keystroke.modifiers),
    })
}

fn dom_key(keystroke: &Keystroke) -> Option<DomKey> {
    let named = match keystroke.key.as_str() {
        "enter" => Some(("Enter", "Enter", 13, Some("\r"))),
        "backspace" => Some(("Backspace", "Backspace", 8, None)),
        "tab" => Some(("Tab", "Tab", 9, None)),
        "escape" => Some(("Escape", "Escape", 27, None)),
        "space" => Some((" ", "Space", 32, Some(" "))),
        "up" => Some(("ArrowUp", "ArrowUp", 38, None)),
        "down" => Some(("ArrowDown", "ArrowDown", 40, None)),
        "left" => Some(("ArrowLeft", "ArrowLeft", 37, None)),
        "right" => Some(("ArrowRight", "ArrowRight", 39, None)),
        "pageup" => Some(("PageUp", "PageUp", 33, None)),
        "pagedown" => Some(("PageDown", "PageDown", 34, None)),
        "home" => Some(("Home", "Home", 36, None)),
        "end" => Some(("End", "End", 35, None)),
        "delete" => Some(("Delete", "Delete", 46, None)),
        "insert" => Some(("Insert", "Insert", 45, None)),
        _ => None,
    };
    if let Some((key, code, key_code, text)) = named {
        return Some(DomKey {
            key: key.to_owned(),
            code: code.to_owned(),
            key_code,
            text: text.map(str::to_owned),
        });
    }
    let function = keystroke
        .key
        .strip_prefix('f')
        .and_then(|number| number.parse::<u32>().ok())
        .filter(|number| (1..=12).contains(number));
    if let Some(number) = function {
        return Some(DomKey {
            key: format!("F{number}"),
            code: format!("F{number}"),
            key_code: 111 + number,
            text: None,
        });
    }

    let key_char = keystroke
        .key_char
        .as_deref()
        .filter(|text| text.chars().count() == 1 && !text.chars().next().unwrap().is_control());
    let printable = key_char
        .or_else(|| (keystroke.key.chars().count() == 1).then_some(keystroke.key.as_str()))?;
    let chord = keystroke.modifiers.control || keystroke.modifiers.platform;
    let mut key = if chord {
        keystroke.key.clone()
    } else {
        printable.to_owned()
    };
    if keystroke.modifiers.shift && key.chars().count() == 1 {
        let upper = key.to_uppercase();
        if upper.chars().count() == 1 {
            key = upper;
        }
    }
    let code_key = if key.is_ascii() {
        key.as_str()
    } else {
        keystroke.key.as_str()
    };
    let (code, key_code) = us_code(code_key)?;
    let text = if chord || keystroke.modifiers.function {
        None
    } else {
        Some(key.clone())
    };
    Some(DomKey {
        key,
        code,
        key_code,
        text,
    })
}

fn us_code(key: &str) -> Option<(String, u32)> {
    if key.chars().count() == 1 {
        let character = key.chars().next().unwrap();
        if character.is_ascii_alphabetic() {
            let upper = character.to_ascii_uppercase();
            return Some((format!("Key{upper}"), u32::from(upper as u8)));
        }
        if character.is_ascii_digit() {
            return Some((format!("Digit{character}"), u32::from(character as u8)));
        }
    }
    let (code, key_code) = match key {
        ";" | ":" => ("Semicolon", 186),
        "=" | "+" => ("Equal", 187),
        "," | "<" => ("Comma", 188),
        "-" | "_" => ("Minus", 189),
        "." | ">" => ("Period", 190),
        "/" | "?" => ("Slash", 191),
        "`" | "~" => ("Backquote", 192),
        "[" | "{" => ("BracketLeft", 219),
        "\\" | "|" => ("Backslash", 220),
        "]" | "}" => ("BracketRight", 221),
        "'" | "\"" => ("Quote", 222),
        "!" => ("Digit1", 49),
        "@" => ("Digit2", 50),
        "#" => ("Digit3", 51),
        "$" => ("Digit4", 52),
        "%" => ("Digit5", 53),
        "^" => ("Digit6", 54),
        "&" => ("Digit7", 55),
        "*" => ("Digit8", 56),
        "(" => ("Digit9", 57),
        ")" => ("Digit0", 48),
        _ => return None,
    };
    Some((code.to_owned(), key_code))
}

/// Maps a window point through the frame's `object-fit: contain` rect into page CSS pixels.
fn page_point(
    bounds: Bounds<Pixels>,
    frame: (u32, u32),
    viewport: PreviewViewport,
    position: Point<Pixels>,
    clamp: bool,
) -> Option<(f64, f64)> {
    let frame_width = frame.0 as f32;
    let frame_height = frame.1 as f32;
    let rect_width = f32::from(bounds.size.width);
    let rect_height = f32::from(bounds.size.height);
    if frame_width <= 0. || frame_height <= 0. || rect_width <= 0. || rect_height <= 0. {
        return None;
    }
    let fit = (rect_width / frame_width).min(rect_height / frame_height);
    let width = frame_width * fit;
    let height = frame_height * fit;
    if width <= 0. || height <= 0. || viewport.width == 0 || viewport.height == 0 {
        return None;
    }
    let x = (f32::from(position.x - bounds.origin.x) - (rect_width - width) / 2.)
        * viewport.width as f32
        / width;
    let y = (f32::from(position.y - bounds.origin.y) - (rect_height - height) / 2.)
        * viewport.height as f32
        / height;
    let inside = x >= 0. && y >= 0. && x <= viewport.width as f32 && y <= viewport.height as f32;
    if !inside && !clamp {
        return None;
    }
    Some((
        x.clamp(0., viewport.width as f32) as f64,
        y.clamp(0., viewport.height as f32) as f64,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    fn modifiers_match_the_web_bitfield() {
        assert_eq!(
            modifier_bits(Modifiers {
                alt: true,
                control: true,
                platform: true,
                shift: true,
                function: false,
            }),
            15
        );
    }

    #[test]
    fn page_points_account_for_letterboxing_and_clamp_on_release() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(400.), px(200.)));
        let viewport = PreviewViewport {
            width: 1600,
            height: 900,
        };
        let center = point(px(210.), px(120.));
        let (x, y) = page_point(bounds, (16, 9), viewport, center, false).unwrap();
        assert!((x - 800.).abs() < 0.01);
        assert!((y - 450.).abs() < 0.01);
        assert!(page_point(bounds, (16, 9), viewport, point(px(0.), px(0.)), false).is_none());
        let (x, y) = page_point(bounds, (16, 9), viewport, point(px(0.), px(0.)), true).unwrap();
        assert_eq!((x, y), (0., 0.));
    }

    #[test]
    fn wheel_pages_use_the_browser_viewport_and_dom_direction() {
        let viewport = PreviewViewport {
            width: 1600,
            height: 900,
        };
        assert_eq!(
            wheel(
                (200., 100.),
                ScrollDelta::Pages(point(0.5, -1.)),
                viewport,
                Modifiers::default()
            ),
            Input::Wheel {
                x: 200.,
                y: 100.,
                delta_x: -800.,
                delta_y: 900.,
                modifiers: 0,
            }
        );
    }

    #[test]
    fn keys_map_to_dom_key_code_and_text_like_the_web_client() {
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        let control = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        let plain = key_input(
            KeyAction::Down,
            &Keystroke {
                modifiers: Modifiers::default(),
                key: "a".into(),
                key_char: Some("a".into()),
            },
        )
        .unwrap();
        assert_eq!(
            plain,
            Input::Key {
                action: KeyAction::Down,
                key: "a".into(),
                code: "KeyA".into(),
                key_code: Some(65),
                text: Some("a".into()),
                modifiers: 0,
            }
        );
        let shifted = key_input(
            KeyAction::Down,
            &Keystroke {
                modifiers: shift,
                key: "a".into(),
                key_char: Some("A".into()),
            },
        )
        .unwrap();
        assert_eq!(
            shifted,
            Input::Key {
                action: KeyAction::Down,
                key: "A".into(),
                code: "KeyA".into(),
                key_code: Some(65),
                text: Some("A".into()),
                modifiers: 8,
            }
        );
        let chord = key_input(
            KeyAction::Down,
            &Keystroke {
                modifiers: control,
                key: "a".into(),
                key_char: None,
            },
        )
        .unwrap();
        assert_eq!(
            chord,
            Input::Key {
                action: KeyAction::Down,
                key: "a".into(),
                code: "KeyA".into(),
                key_code: Some(65),
                text: None,
                modifiers: 2,
            }
        );
        let enter = key_input(
            KeyAction::Down,
            &Keystroke {
                modifiers: Modifiers::default(),
                key: "enter".into(),
                key_char: Some("\n".into()),
            },
        )
        .unwrap();
        assert_eq!(
            enter,
            Input::Key {
                action: KeyAction::Down,
                key: "Enter".into(),
                code: "Enter".into(),
                key_code: Some(13),
                text: Some("\r".into()),
                modifiers: 0,
            }
        );
        let up = key_input(
            KeyAction::Up,
            &Keystroke {
                modifiers: Modifiers::default(),
                key: "left".into(),
                key_char: None,
            },
        )
        .unwrap();
        assert_eq!(
            up,
            Input::Key {
                action: KeyAction::Up,
                key: "ArrowLeft".into(),
                code: "ArrowLeft".into(),
                key_code: Some(37),
                text: None,
                modifiers: 0,
            }
        );
    }
}
