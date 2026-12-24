//! Where desktop input arrives: GTK events of the battle window on Linux,
//! events of the main webview on Windows and macOS.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[cfg(any(target_os = "windows", target_os = "macos"))]
use tauri::Listener;
use tauri::Window;

#[cfg(any(target_os = "windows", target_os = "macos"))]
use super::BrowserInputEnvelope;
use super::{
    super::{SharedError, SharedSession, session::NativeBattleSession},
    InputOutcome,
};
#[cfg(target_os = "linux")]
use super::{DesktopInput, InputModifiers, PointerButton};

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub const BROWSER_INPUT_EVENT: &str = "medieval:tactical-input";

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub fn install_browser_input_listener(
    app: &tauri::App,
    window: Window,
    session: SharedSession,
    running: Arc<AtomicBool>,
    last_error: SharedError,
) {
    app.listen(BROWSER_INPUT_EVENT, move |event| {
        if !running.load(Ordering::Acquire) {
            return;
        }
        let result = (|| -> Result<InputOutcome, String> {
            let envelope = serde_json::from_str::<BrowserInputEnvelope>(event.payload())
                .map_err(|error| format!("invalid desktop tactical input payload: {error}"))?;
            let mut session = session
                .lock()
                .map_err(|_| "native tactical session lock was poisoned".to_owned())?;
            let NativeBattleSession {
                battle,
                controls,
                player_side,
                input,
                ..
            } = &mut *session;
            input.apply_browser(battle, controls, *player_side, envelope)
        })();
        match result {
            Ok(InputOutcome {
                close_requested: true,
            }) => {
                running.store(false, Ordering::Release);
                let _ = window.hide();
            }
            Ok(InputOutcome {
                close_requested: false,
            }) => {}
            Err(error) => {
                if let Ok(mut last_error) = last_error.lock() {
                    *last_error = Some(error);
                }
            }
        }
    });
}

#[cfg(target_os = "linux")]
pub fn install_linux_input(
    window: &Window,
    session: SharedSession,
    running: Arc<AtomicBool>,
    last_error: SharedError,
) -> Result<(), String> {
    use gdk::{EventMask, ModifierType, ScrollDirection, keys::constants};
    use gtk::{glib::Propagation, prelude::*};

    let gtk_window = window
        .gtk_window()
        .map_err(|error| format!("could not access tactical GTK window for input: {error}"))?;
    gtk_window.add_events(
        EventMask::KEY_PRESS_MASK
            | EventMask::BUTTON_PRESS_MASK
            | EventMask::BUTTON_RELEASE_MASK
            | EventMask::SCROLL_MASK,
    );

    let key_session = Arc::clone(&session);
    let key_window = window.clone();
    let key_running = Arc::clone(&running);
    let key_error = Arc::clone(&last_error);
    gtk_window.connect_key_press_event(move |_, event| {
        let key = event.keyval();
        let code = if key == constants::Left {
            Some("ArrowLeft")
        } else if key == constants::Right {
            Some("ArrowRight")
        } else if key == constants::Up {
            Some("ArrowUp")
        } else if key == constants::Down {
            Some("ArrowDown")
        } else if key == constants::space {
            Some("Space")
        } else if key == constants::r || key == constants::R {
            Some("KeyR")
        } else if key == constants::Escape {
            Some("Escape")
        } else if key == constants::Return || key == constants::KP_Enter {
            Some("Enter")
        } else if key == constants::f || key == constants::F {
            Some("KeyF")
        } else if key == constants::q || key == constants::Q {
            Some("KeyQ")
        } else if key == constants::e || key == constants::E {
            Some("KeyE")
        } else if key == constants::s || key == constants::S {
            Some("KeyS")
        } else if key == constants::plus || key == constants::equal || key == constants::KP_Add {
            Some("Equal")
        } else if key == constants::minus || key == constants::KP_Subtract {
            Some("Minus")
        } else if key == constants::_0 || key == constants::KP_0 {
            Some("Digit0")
        } else if key == constants::_1 || key == constants::KP_1 {
            Some("Digit1")
        } else if key == constants::_2 || key == constants::KP_2 {
            Some("Digit2")
        } else if key == constants::_3 || key == constants::KP_3 {
            Some("Digit3")
        } else if key == constants::_4 || key == constants::KP_4 {
            Some("Digit4")
        } else if key == constants::_5 || key == constants::KP_5 {
            Some("Digit5")
        } else if key == constants::_6 || key == constants::KP_6 {
            Some("Digit6")
        } else if key == constants::_7 || key == constants::KP_7 {
            Some("Digit7")
        } else if key == constants::_8 || key == constants::KP_8 {
            Some("Digit8")
        } else if key == constants::_9 || key == constants::KP_9 {
            Some("Digit9")
        } else {
            None
        };
        if let Some(code) = code {
            let outcome = apply_shared_input(
                &key_session,
                DesktopInput::KeyDown {
                    code: code.to_owned(),
                    modifiers: modifiers_from_gdk(event.state()),
                },
            );
            finish_native_input(outcome, &key_window, &key_running, &key_error);
            return Propagation::Stop;
        }
        Propagation::Proceed
    });

    let press_session = Arc::clone(&session);
    let press_window = window.clone();
    let press_running = Arc::clone(&running);
    let press_error = Arc::clone(&last_error);
    gtk_window.connect_button_press_event(move |widget, event| {
        let button = match event.button() {
            gdk::BUTTON_PRIMARY => Some(PointerButton::Primary),
            gdk::BUTTON_SECONDARY => Some(PointerButton::Secondary),
            _ => None,
        };
        let Some(button) = button else {
            return Propagation::Proceed;
        };
        let (x, y) = event.position();
        let outcome = apply_shared_input(
            &press_session,
            DesktopInput::PointerDown {
                button,
                x,
                y,
                width: f64::from(widget.allocated_width().max(1)),
                height: f64::from(widget.allocated_height().max(1)),
                modifiers: modifiers_from_gdk(event.state()),
            },
        );
        finish_native_input(outcome, &press_window, &press_running, &press_error);
        Propagation::Stop
    });

    let release_session = Arc::clone(&session);
    let release_window = window.clone();
    let release_running = Arc::clone(&running);
    let release_error = Arc::clone(&last_error);
    gtk_window.connect_button_release_event(move |widget, event| {
        let button = match event.button() {
            gdk::BUTTON_PRIMARY => Some(PointerButton::Primary),
            gdk::BUTTON_SECONDARY => Some(PointerButton::Secondary),
            _ => None,
        };
        let Some(button) = button else {
            return Propagation::Proceed;
        };
        let (x, y) = event.position();
        let outcome = apply_shared_input(
            &release_session,
            DesktopInput::PointerUp {
                button,
                x,
                y,
                width: f64::from(widget.allocated_width().max(1)),
                height: f64::from(widget.allocated_height().max(1)),
                modifiers: modifiers_from_gdk(event.state()),
            },
        );
        finish_native_input(outcome, &release_window, &release_running, &release_error);
        Propagation::Stop
    });

    let scroll_session = session;
    let scroll_window = window.clone();
    let scroll_running = running;
    let scroll_error = last_error;
    gtk_window.connect_scroll_event(move |_, event| {
        let delta_y = event
            .scroll_deltas()
            .map(|(_, delta_y)| delta_y)
            .or_else(|| {
                event.scroll_direction().map(|direction| match direction {
                    ScrollDirection::Up => -1.0,
                    ScrollDirection::Down => 1.0,
                    _ => 0.0,
                })
            })
            .unwrap_or(0.0);
        let outcome = apply_shared_input(&scroll_session, DesktopInput::Wheel { delta_y });
        finish_native_input(outcome, &scroll_window, &scroll_running, &scroll_error);
        Propagation::Stop
    });

    fn modifiers_from_gdk(state: ModifierType) -> InputModifiers {
        InputModifiers {
            shift: state.contains(ModifierType::SHIFT_MASK),
            control: state.contains(ModifierType::CONTROL_MASK),
        }
    }

    Ok(())
}

#[cfg(target_os = "linux")]
fn apply_shared_input(
    session: &SharedSession,
    input: DesktopInput,
) -> Result<InputOutcome, String> {
    let mut session = session
        .lock()
        .map_err(|_| "native tactical session lock was poisoned".to_owned())?;
    let NativeBattleSession {
        battle,
        controls,
        player_side,
        input: state,
        ..
    } = &mut *session;
    state.apply(battle, controls, *player_side, input)
}

#[cfg(target_os = "linux")]
fn finish_native_input(
    result: Result<InputOutcome, String>,
    window: &Window,
    running: &AtomicBool,
    last_error: &SharedError,
) {
    match result {
        Ok(InputOutcome {
            close_requested: true,
        }) => {
            running.store(false, Ordering::Release);
            let _ = window.hide();
        }
        Ok(InputOutcome {
            close_requested: false,
        }) => {}
        Err(error) => {
            if let Ok(mut last_error) = last_error.lock() {
                *last_error = Some(error);
            }
        }
    }
}
