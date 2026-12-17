//! winit input → gameplay key bitset / UI events (DESIGN §7).

use orr_game_api::*;
use orr_ui::{UiEvent, UiKey, UiMouseButton};
use winit::keyboard::{KeyCode, ModifiersState};

#[derive(Default)]
pub struct InputState {
    /// Gameplay key bitset, keeping held keys across frames.
    pub keys: [u32; 4],
    pub modifiers: ModifiersState,
    /// Cursor position in physical pixels.
    pub cursor: (f32, f32),
    /// Left mouse button captured for camera orbit (not over UI).
    pub left_down: bool,
    pub raw_dx: f64,
    pub raw_dy: f64,
    pub wheel: f32,
    ui_events: Vec<UiEvent>,
}

impl InputState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn release_all(&mut self) {
        self.keys = [0; 4];
        self.left_down = false;
        self.raw_dx = 0.0;
        self.raw_dy = 0.0;
    }

    pub fn modifiers_changed(&mut self, m: ModifiersState) {
        self.modifiers = m;
        self.ui_events.push(UiEvent::Modifiers {
            ctrl: m.control_key(),
            shift: m.shift_key(),
            alt: m.alt_key(),
        });
    }

    pub fn focused(&mut self, focused: bool) {
        if !focused {
            self.release_all();
        }
        self.ui_events.push(UiEvent::Focus(focused));
    }

    pub fn cursor_moved(&mut self, x: f64, y: f64) {
        self.cursor = (x as f32, y as f32);
        self.ui_events.push(UiEvent::PointerMoved {
            x: x as f32,
            y: y as f32,
        });
    }

    /// `allow_drag`: false when the pointer is over UI, so the click belongs to egui.
    pub fn mouse_button(&mut self, left: bool, pressed: bool, allow_drag: bool) {
        let (x, y) = self.cursor;
        if left {
            self.left_down = pressed && allow_drag;
            if !pressed {
                self.raw_dx = 0.0;
                self.raw_dy = 0.0;
            }
        }
        self.ui_events.push(UiEvent::PointerButton {
            x,
            y,
            button: UiMouseButton::Left,
            pressed,
        });
    }

    pub fn wheel(&mut self, lines: f32) {
        self.wheel += lines;
        self.ui_events.push(UiEvent::MouseWheel {
            dx: 0.0,
            dy: lines * 40.0,
        });
    }

    pub fn raw_motion(&mut self, dx: f64, dy: f64) {
        if self.left_down {
            self.raw_dx += dx;
            self.raw_dy += dy;
        }
    }

    pub fn key(&mut self, code: KeyCode, pressed: bool, repeat: bool, text: Option<&str>) {
        if let Some(idx) = efw_key(code) {
            key_set(&mut self.keys, idx, pressed);
        }
        // Typed characters drive egui text fields / slider edits.
        if pressed && !self.modifiers.control_key() && !self.modifiers.alt_key() {
            if let Some(text) = text {
                for c in text.chars() {
                    // Whitespace/control chars arrive through the dedicated key events below.
                    if !c.is_control() && c != ' ' {
                        self.ui_events.push(UiEvent::Key {
                            key: UiKey::Char(c),
                            pressed: true,
                            repeat,
                        });
                    }
                }
            }
        }
        if let Some(k) = ui_key(code) {
            self.ui_events.push(UiEvent::Key {
                key: k,
                pressed,
                repeat,
            });
        }
    }

    pub fn take_ui_events(&mut self) -> Vec<UiEvent> {
        std::mem::take(&mut self.ui_events)
    }

    /// Build this frame's gameplay input, consuming accumulated mouse deltas.
    pub fn build_frame_input(
        &mut self,
        dt: f32,
        time: f64,
        viewport: [u32; 2],
        ui_wants_keyboard: bool,
        ui_wants_pointer: bool,
    ) -> EfwFrameInput {
        let (dx, dy, wheel) = if ui_wants_pointer {
            (0.0, 0.0, 0.0)
        } else {
            (self.raw_dx as f32, self.raw_dy as f32, self.wheel)
        };
        self.raw_dx = 0.0;
        self.raw_dy = 0.0;
        self.wheel = 0.0;
        EfwFrameInput {
            dt,
            time,
            keys: if ui_wants_keyboard { [0; 4] } else { self.keys },
            mouse_dx: dx,
            mouse_dy: dy,
            mouse_wheel: wheel,
            viewport,
            flags: if ui_wants_keyboard || ui_wants_pointer {
                EFW_INPUT_UI_MODE
            } else {
                0
            },
            _pad: [0],
        }
    }
}

fn efw_key(code: KeyCode) -> Option<u32> {
    Some(match code {
        KeyCode::KeyW => EFW_KEY_W,
        KeyCode::KeyA => EFW_KEY_A,
        KeyCode::KeyS => EFW_KEY_S,
        KeyCode::KeyD => EFW_KEY_D,
        KeyCode::Space => EFW_KEY_SPACE,
        KeyCode::ControlLeft | KeyCode::ControlRight => EFW_KEY_CTRL,
        KeyCode::ShiftLeft | KeyCode::ShiftRight => EFW_KEY_SHIFT,
        KeyCode::KeyC => EFW_KEY_C,
        KeyCode::KeyF => EFW_KEY_F,
        KeyCode::KeyM => EFW_KEY_M,
        KeyCode::KeyQ => EFW_KEY_Q,
        KeyCode::KeyE => EFW_KEY_E,
        KeyCode::KeyR => EFW_KEY_R,
        KeyCode::ArrowUp => EFW_KEY_UP,
        KeyCode::ArrowDown => EFW_KEY_DOWN,
        KeyCode::ArrowLeft => EFW_KEY_LEFT,
        KeyCode::ArrowRight => EFW_KEY_RIGHT,
        _ => return None,
    })
}

fn ui_key(code: KeyCode) -> Option<UiKey> {
    Some(match code {
        KeyCode::Enter => UiKey::Enter,
        KeyCode::Escape => UiKey::Escape,
        KeyCode::Tab => UiKey::Tab,
        KeyCode::Backspace => UiKey::Backspace,
        KeyCode::Delete => UiKey::Delete,
        KeyCode::Insert => UiKey::Insert,
        KeyCode::Home => UiKey::Home,
        KeyCode::End => UiKey::End,
        KeyCode::PageUp => UiKey::PageUp,
        KeyCode::PageDown => UiKey::PageDown,
        KeyCode::ArrowLeft => UiKey::ArrowLeft,
        KeyCode::ArrowRight => UiKey::ArrowRight,
        KeyCode::ArrowUp => UiKey::ArrowUp,
        KeyCode::ArrowDown => UiKey::ArrowDown,
        KeyCode::Space => UiKey::Space,
        _ => return None,
    })
}
