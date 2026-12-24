//! The desktop battle: window, session and renderer behind the Tauri commands.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use medieval_controls::{TacticalControlRequest, TacticalControls};
use medieval_core::{
    BattleSide, BattlefieldLocation, TacticalBattle, TacticalBattleResult, TacticalBattleSeed,
    TacticalBattleState,
};
use medieval_renderer::{AudioBudget, BattleAudioFrame};
use serde::Serialize;
use tauri::{Manager, State, WebviewWindow, Window, WindowEvent};

mod input;
mod session;
mod surface;
mod window;

use input::DesktopInputState;
#[cfg(any(target_os = "windows", target_os = "macos"))]
use input::install_browser_input_listener;
use session::{NativeBattleSession, sample_session};
use surface::NativeSurfaceRenderer;
use window::{
    browser_input_enabled, build_battle_window, install_close_handler, sync_browser_input_window,
};

const FRAME_INTERVAL: Duration = Duration::from_millis(16);

type SharedRenderer = Arc<Mutex<Option<NativeSurfaceRenderer>>>;
type SharedSession = Arc<Mutex<NativeBattleSession>>;
type SharedError = Arc<Mutex<Option<String>>>;

pub struct NativeBattleState {
    main_window: WebviewWindow,
    window: Window,
    renderer: SharedRenderer,
    session: SharedSession,
    running: Arc<AtomicBool>,
    initializing: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    last_error: SharedError,
}

impl Drop for NativeBattleState {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
        self.shutdown.store(true, Ordering::Release);
    }
}

#[derive(Copy, Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NativeBattleOpenResult {
    browser_input: bool,
}

pub fn install(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let main_window = app
        .get_webview_window("main")
        .expect("configured Medieval main window must exist during setup");
    let window = build_battle_window(app, &main_window)?;
    let renderer = Arc::new(Mutex::new(None));
    let session = Arc::new(Mutex::new(sample_session(
        BattlefieldLocation::MountainPass,
    )));
    let running = Arc::new(AtomicBool::new(false));
    let initializing = Arc::new(AtomicBool::new(false));
    let shutdown = Arc::new(AtomicBool::new(false));
    let last_error = Arc::new(Mutex::new(None));

    let shutdown_window = window.clone();
    let shutdown_renderer = Arc::clone(&renderer);
    let shutdown_running = Arc::clone(&running);
    let shutdown_flag = Arc::clone(&shutdown);
    let overlay_main = main_window.clone();
    let overlay_window = window.clone();
    main_window.on_window_event(move |event| match event {
        WindowEvent::Destroyed => {
            shutdown_running.store(false, Ordering::Release);
            shutdown_flag.store(true, Ordering::Release);
            if let Ok(mut renderer) = shutdown_renderer.lock() {
                *renderer = None;
            }
            let _ = shutdown_window.destroy();
        }
        WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
            let _ = sync_browser_input_window(&overlay_main, &overlay_window);
        }
        _ => {}
    });

    install_close_handler(&window, Arc::clone(&running));

    #[cfg(target_os = "linux")]
    input::install_linux_input(
        &window,
        Arc::clone(&session),
        Arc::clone(&running),
        Arc::clone(&last_error),
    )
    .map_err(std::io::Error::other)?;

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        window.set_ignore_cursor_events(true)?;
        install_browser_input_listener(
            app,
            window.clone(),
            Arc::clone(&session),
            Arc::clone(&running),
            Arc::clone(&last_error),
        );
        sync_browser_input_window(&main_window, &window).map_err(std::io::Error::other)?;
    }

    spawn_frame_scheduler(
        window.clone(),
        Arc::clone(&renderer),
        Arc::clone(&session),
        Arc::clone(&running),
        Arc::clone(&shutdown),
        Arc::clone(&last_error),
    );

    assert!(app.manage(NativeBattleState {
        main_window,
        window,
        renderer,
        session,
        running,
        initializing,
        shutdown,
        last_error,
    }));
    Ok(())
}

#[tauri::command]
pub async fn open_native_battle_renderer(
    state: State<'_, NativeBattleState>,
    location: BattlefieldLocation,
) -> Result<NativeBattleOpenResult, String> {
    open_session(&state, sample_session(location))
}

#[tauri::command]
pub async fn open_native_campaign_battle(
    state: State<'_, NativeBattleState>,
    seed: TacticalBattleSeed,
) -> Result<NativeBattleOpenResult, String> {
    // The campaign battle opens in deployment; the opponent plans its first
    // orders when the player starts it (Enter in the battle window).
    let battle = TacticalBattle::open_campaign_battle(seed).map_err(|error| error.to_string())?;
    let player_side = BattleSide::Attacker;
    let controls = TacticalControls::new(&battle, player_side);
    open_session(
        &state,
        NativeBattleSession {
            battle,
            controls,
            player_side,
            input: DesktopInputState::default(),
            last_tick_at: None,
            tick_remainder: Duration::ZERO,
        },
    )
}

fn open_session(
    state: &NativeBattleState,
    session: NativeBattleSession,
) -> Result<NativeBattleOpenResult, String> {
    state.running.store(false, Ordering::Release);
    *state
        .session
        .lock()
        .map_err(|_| "native tactical session lock was poisoned".to_owned())? = session;
    {
        let mut renderer = state
            .renderer
            .lock()
            .map_err(|_| "native renderer lock was poisoned".to_owned())?;
        *renderer = None;
    }
    ensure_renderer_initialized(state)?;
    sync_browser_input_window(&state.main_window, &state.window)?;
    state
        .session
        .lock()
        .map_err(|_| "native tactical session lock was poisoned".to_owned())?
        .input
        .reset_browser_sequence();
    state
        .window
        .show()
        .map_err(|error| format!("could not show tactical battle window: {error}"))?;

    #[cfg(target_os = "linux")]
    state
        .window
        .set_focus()
        .map_err(|error| format!("could not focus tactical battle window: {error}"))?;

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    state
        .main_window
        .set_focus()
        .map_err(|error| format!("could not keep the tactical input host focused: {error}"))?;

    state.running.store(true, Ordering::Release);
    Ok(NativeBattleOpenResult {
        browser_input: browser_input_enabled(),
    })
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeCampaignBattleStatus {
    running: bool,
    result: Option<TacticalBattleResult>,
}

#[tauri::command]
pub fn native_campaign_battle_status(
    state: State<'_, NativeBattleState>,
) -> Result<NativeCampaignBattleStatus, String> {
    let session = state
        .session
        .lock()
        .map_err(|_| "native tactical session lock was poisoned".to_owned())?;
    if session.battle.campaign_seed().is_none() {
        return Err("no native campaign battle is active".to_owned());
    }
    let result = if matches!(session.battle.state(), TacticalBattleState::Finished { .. }) {
        Some(
            session
                .battle
                .campaign_result()
                .map_err(|error| error.to_string())?,
        )
    } else {
        None
    };
    Ok(NativeCampaignBattleStatus {
        running: state.running.load(Ordering::Acquire),
        result,
    })
}

/// Presentation-only battlefield audio of the open battle window, played by
/// the main webview; `None` once no battle is running. Reading it never
/// changes the battle.
#[tauri::command]
pub fn native_battle_audio_frame(
    state: State<'_, NativeBattleState>,
) -> Result<Option<BattleAudioFrame>, String> {
    if !state.running.load(Ordering::Acquire) {
        return Ok(None);
    }
    let session = state
        .session
        .lock()
        .map_err(|_| "native tactical session lock was poisoned".to_owned())?;
    Ok(Some(BattleAudioFrame::project(
        &session.snapshot(),
        true,
        AudioBudget::DEFAULT,
    )))
}

#[tauri::command]
pub fn close_native_campaign_battle(state: State<'_, NativeBattleState>) -> Result<(), String> {
    state.running.store(false, Ordering::Release);
    state
        .window
        .hide()
        .map_err(|error| format!("could not hide tactical battle window: {error}"))
}

#[tauri::command]
pub fn control_native_battle(
    state: State<'_, NativeBattleState>,
    request: TacticalControlRequest,
) -> Result<(), String> {
    let mut session = state
        .session
        .lock()
        .map_err(|_| "native tactical session lock was poisoned".to_owned())?;
    let NativeBattleSession {
        battle, controls, ..
    } = &mut *session;
    controls
        .apply_request(battle, request)
        .map_err(|error| error.to_string())
}

fn ensure_renderer_initialized(state: &NativeBattleState) -> Result<(), String> {
    if state
        .renderer
        .lock()
        .map_err(|_| "native renderer lock was poisoned".to_owned())?
        .is_some()
    {
        return Ok(());
    }

    state
        .initializing
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| "native tactical renderer initialization is already in progress".to_owned())?;

    let result = initialize_renderer_on_main_thread(state);
    state.initializing.store(false, Ordering::Release);
    result
}

fn initialize_renderer_on_main_thread(state: &NativeBattleState) -> Result<(), String> {
    let (sender, receiver) = mpsc::sync_channel(1);
    let window = state.window.clone();
    let renderer = Arc::clone(&state.renderer);
    let snapshot = state
        .session
        .lock()
        .map_err(|_| "native tactical session lock was poisoned".to_owned())?
        .snapshot();
    let last_error = Arc::clone(&state.last_error);

    state
        .window
        .run_on_main_thread(move || {
            let result =
                tauri::async_runtime::block_on(NativeSurfaceRenderer::new(window, snapshot));
            match result {
                Ok(surface_renderer) => {
                    if let Ok(mut guard) = renderer.lock() {
                        *guard = Some(surface_renderer);
                    }
                    if let Ok(mut error) = last_error.lock() {
                        *error = None;
                    }
                    let _ = sender.send(Ok(()));
                }
                Err(error) => {
                    if let Ok(mut last_error) = last_error.lock() {
                        *last_error = Some(error.clone());
                    }
                    let _ = sender.send(Err(error));
                }
            }
        })
        .map_err(|error| format!("could not initialize renderer on the main thread: {error}"))?;

    receiver
        .recv()
        .map_err(|_| "native renderer initialization ended without a result".to_owned())?
}

fn spawn_frame_scheduler(
    window: Window,
    renderer: SharedRenderer,
    session: SharedSession,
    running: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    last_error: SharedError,
) {
    let frame_queued = Arc::new(AtomicBool::new(false));
    thread::Builder::new()
        .name("medieval-tactical-frames".to_owned())
        .spawn(move || {
            while !shutdown.load(Ordering::Acquire) {
                if running.load(Ordering::Acquire) && !frame_queued.swap(true, Ordering::AcqRel) {
                    let queued = Arc::clone(&frame_queued);
                    let frame_renderer = Arc::clone(&renderer);
                    let frame_session = Arc::clone(&session);
                    let frame_running = Arc::clone(&running);
                    let frame_last_error = Arc::clone(&last_error);
                    let frame_window = window.clone();
                    let schedule_result = window.run_on_main_thread(move || {
                        let render_result: Result<(), String> = (|| {
                            if !frame_running.load(Ordering::Acquire) {
                                return Ok(());
                            }
                            let snapshot = {
                                let mut session = frame_session.lock().map_err(|_| {
                                    "native tactical session lock was poisoned".to_owned()
                                })?;
                                session.advance_to(Instant::now());
                                session.snapshot()
                            };
                            let mut renderer = frame_renderer
                                .lock()
                                .map_err(|_| "native renderer lock was poisoned".to_owned())?;
                            let renderer = renderer.as_mut().ok_or_else(|| {
                                "native renderer disappeared while frames were active".to_owned()
                            })?;
                            renderer.render_frame(&frame_window, &snapshot)
                        })();

                        if let Err(error) = render_result {
                            frame_running.store(false, Ordering::Release);
                            if let Ok(mut renderer) = frame_renderer.lock() {
                                *renderer = None;
                            }
                            if let Ok(mut last_error) = frame_last_error.lock() {
                                *last_error = Some(error);
                            }
                        }
                        queued.store(false, Ordering::Release);
                    });

                    if let Err(error) = schedule_result {
                        frame_queued.store(false, Ordering::Release);
                        running.store(false, Ordering::Release);
                        if let Ok(mut last_error) = last_error.lock() {
                            *last_error = Some(format!(
                                "could not schedule tactical frame on the main thread: {error}"
                            ));
                        }
                    }
                }
                thread::sleep(FRAME_INTERVAL);
            }
        })
        .expect("failed to start Medieval tactical frame scheduler");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_scheduler_is_bounded_to_about_sixty_hz() {
        assert_eq!(FRAME_INTERVAL, Duration::from_millis(16));
    }
}
