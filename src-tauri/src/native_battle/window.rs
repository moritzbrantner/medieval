//! The battle window: a window of its own on Linux, an overlay on the main
//! window on Windows and macOS.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use tauri::{WebviewWindow, Window, WindowEvent};

const BATTLE_WINDOW_LABEL: &str = "tactical-battle";

#[cfg(target_os = "windows")]
pub(super) fn build_battle_window(
    app: &tauri::App,
    main_window: &WebviewWindow,
) -> tauri::Result<Window> {
    let parent = main_window.hwnd()?;
    tauri::window::WindowBuilder::new(app, BATTLE_WINDOW_LABEL)
        .parent_raw(parent)
        .title("Medieval — Tactical Battle")
        .decorations(false)
        .resizable(false)
        .focusable(false)
        .focused(false)
        .visible(false)
        .build()
}

#[cfg(target_os = "macos")]
pub(super) fn build_battle_window(
    app: &tauri::App,
    main_window: &WebviewWindow,
) -> tauri::Result<Window> {
    let parent = main_window.ns_window()?;
    tauri::window::WindowBuilder::new(app, BATTLE_WINDOW_LABEL)
        .parent_raw(parent)
        .title("Medieval — Tactical Battle")
        .decorations(false)
        .resizable(false)
        .focusable(false)
        .focused(false)
        .visible(false)
        .build()
}

#[cfg(target_os = "linux")]
pub(super) fn build_battle_window(
    app: &tauri::App,
    _main_window: &WebviewWindow,
) -> tauri::Result<Window> {
    tauri::window::WindowBuilder::new(app, BATTLE_WINDOW_LABEL)
        .title("Medieval — Tactical Battle")
        .inner_size(1024.0, 720.0)
        .min_inner_size(640.0, 480.0)
        .visible(false)
        .build()
}

#[cfg(target_os = "windows")]
pub(super) fn sync_browser_input_window(
    main_window: &WebviewWindow,
    window: &Window,
) -> Result<(), String> {
    let size = main_window.inner_size().map_err(|error| {
        format!("could not read main window size for tactical overlay: {error}")
    })?;
    window
        .set_position(tauri::PhysicalPosition::new(0, 0))
        .map_err(|error| format!("could not position tactical child window: {error}"))?;
    window
        .set_size(size)
        .map_err(|error| format!("could not size tactical child window: {error}"))
}

#[cfg(target_os = "macos")]
pub(super) fn sync_browser_input_window(
    main_window: &WebviewWindow,
    window: &Window,
) -> Result<(), String> {
    let position = main_window.inner_position().map_err(|error| {
        format!("could not read main window position for tactical overlay: {error}")
    })?;
    let size = main_window.inner_size().map_err(|error| {
        format!("could not read main window size for tactical overlay: {error}")
    })?;
    window
        .set_position(position)
        .map_err(|error| format!("could not position tactical child window: {error}"))?;
    window
        .set_size(size)
        .map_err(|error| format!("could not size tactical child window: {error}"))
}

#[cfg(target_os = "linux")]
pub(super) fn sync_browser_input_window(
    _main_window: &WebviewWindow,
    _window: &Window,
) -> Result<(), String> {
    Ok(())
}

pub(super) const fn browser_input_enabled() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

pub(super) fn install_close_handler(window: &Window, running: Arc<AtomicBool>) {
    let window_to_hide = window.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            running.store(false, Ordering::Release);
            let _ = window_to_hide.hide();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_input_is_used_only_for_overlay_platforms() {
        assert_eq!(
            browser_input_enabled(),
            cfg!(any(target_os = "windows", target_os = "macos"))
        );
    }
}
