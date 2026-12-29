//! WebGPU battle adapter: the functions the battle page calls.

use std::cell::RefCell;

use medieval_controls::{
    PointerModifiers, PointerPosition, TacticalControlRequest, project_to_viewport,
};
use medieval_core::{BattlePoint, BattlefieldLocation};
use medieval_renderer::{AtmospherePackage, AudioBudget, BattleAudioFrame};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::HtmlCanvasElement;

mod muster;
mod sandbox;
mod speed;
mod status;
mod surface;

use muster::{SandboxArmySelection, army_setup_quote};
use sandbox::BrowserSandbox;
use speed::SimulationSpeed;
use status::ViewportPoint;

const CAMERA_PAN_MM: f32 = 5_000.0;

thread_local! {
    static SANDBOX: RefCell<Option<BrowserSandbox>> = const { RefCell::new(None) };
}

fn status_result(sandbox: &BrowserSandbox) -> Result<String, JsValue> {
    sandbox.status_json().map_err(js_error)
}

fn with_sandbox<T>(
    operation: impl FnOnce(&mut BrowserSandbox) -> Result<T, String>,
) -> Result<T, JsValue> {
    SANDBOX.with(|slot| {
        let mut slot = slot.borrow_mut();
        let sandbox = slot
            .as_mut()
            .ok_or_else(|| js_error("battle sandbox has not been initialized"))?;
        operation(sandbox).map_err(js_error)
    })
}

fn js_error(error: impl ToString) -> JsValue {
    JsValue::from_str(&error.to_string())
}

fn parse_army_selection(selection_json: &str) -> Result<SandboxArmySelection, JsValue> {
    serde_json::from_str(selection_json)
        .map_err(|error| js_error(format!("invalid army selection: {error}")))
}

fn parse_location(value: &str) -> Result<BattlefieldLocation, JsValue> {
    BattlefieldLocation::from_id(value)
        .ok_or_else(|| js_error(format!("unknown battlefield location {value}")))
}

#[wasm_bindgen]
pub fn battle_sandbox_quote_army(selection_json: &str) -> Result<String, JsValue> {
    let selection = parse_army_selection(selection_json)?;
    serde_json::to_string(&army_setup_quote(selection)).map_err(js_error)
}

async fn start_sandbox(
    canvas_id: String,
    selection_json: String,
    location: BattlefieldLocation,
    campaign_seed: Option<medieval_core::TacticalBattleSeed>,
) -> Result<String, JsValue> {
    let window = web_sys::window().ok_or_else(|| js_error("browser window is unavailable"))?;
    let document = window
        .document()
        .ok_or_else(|| js_error("browser document is unavailable"))?;
    let canvas = document
        .get_element_by_id(&canvas_id)
        .ok_or_else(|| js_error(format!("battle canvas #{canvas_id} does not exist")))?
        .dyn_into::<HtmlCanvasElement>()
        .map_err(|_| js_error(format!("element #{canvas_id} is not a canvas")))?;
    let selection = parse_army_selection(&selection_json)?;
    let sandbox = BrowserSandbox::new(canvas, selection, location, campaign_seed)
        .await
        .map_err(js_error)?;
    let status = sandbox.status_json().map_err(js_error)?;
    SANDBOX.with(|slot| *slot.borrow_mut() = Some(sandbox));
    Ok(status)
}

#[wasm_bindgen]
pub async fn battle_sandbox_start(
    canvas_id: String,
    selection_json: String,
) -> Result<String, JsValue> {
    start_sandbox(
        canvas_id,
        selection_json,
        BattlefieldLocation::MountainPass,
        None,
    )
    .await
}

#[wasm_bindgen]
pub async fn battle_sandbox_start_at_location(
    canvas_id: String,
    selection_json: String,
    location: String,
) -> Result<String, JsValue> {
    start_sandbox(canvas_id, selection_json, parse_location(&location)?, None).await
}

#[wasm_bindgen]
pub async fn battle_sandbox_start_campaign(
    canvas_id: String,
    seed_json: String,
) -> Result<String, JsValue> {
    let seed: medieval_core::TacticalBattleSeed =
        serde_json::from_str(&seed_json).map_err(js_error)?;
    // The sandbox muster is bypassed: campaign composition and profile come
    // exclusively from the retained seed and the core deployment constructor.
    start_sandbox(
        canvas_id,
        serde_json::to_string(&SandboxArmySelection {
            levy: 0,
            spearmen: 0,
            archers: 0,
            knights: 0,
        })
        .map_err(js_error)?,
        BattlefieldLocation::MountainPass,
        Some(seed),
    )
    .await
}

#[wasm_bindgen]
pub fn battle_sandbox_campaign_result() -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        sandbox
            .battle
            .campaign_result()
            .map_err(|error| error.to_string())?
            .to_json()
            .map_err(|error| error.to_string())
    })
}

/// The paths of the art packs the battle needs and has not been given, as a JSON array.
#[wasm_bindgen]
pub fn battle_sandbox_missing_art() -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        serde_json::to_string(&sandbox.missing_art()).map_err(|error| error.to_string())
    })
}

/// Hands over the art pack fetched from `path`.
#[wasm_bindgen]
pub fn battle_sandbox_load_art(path: &str, bytes: &[u8]) -> Result<(), JsValue> {
    with_sandbox(|sandbox| sandbox.load_art(path, bytes))
}

#[wasm_bindgen]
pub fn battle_sandbox_frame(timestamp_ms: f64) -> Result<(), JsValue> {
    with_sandbox(|sandbox| sandbox.frame(timestamp_ms))
}

#[wasm_bindgen]
pub fn battle_sandbox_pointer(
    button: u16,
    x_px: f64,
    y_px: f64,
    width_px: f64,
    height_px: f64,
    shift: bool,
    control: bool,
) -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        sandbox.pointer(
            button,
            PointerPosition::new(x_px, y_px, width_px, height_px)?,
            PointerModifiers { shift, control },
        )?;
        sandbox.status_json()
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_unit_viewport(
    unit_id: &str,
    width_px: f64,
    height_px: f64,
) -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        PointerPosition::new(0.0, 0.0, width_px, height_px)?;
        let snapshot = sandbox.snapshot();
        let unit = snapshot
            .units
            .iter()
            .find(|unit| unit.unit_id == unit_id)
            .ok_or_else(|| format!("unit {unit_id} is not visible"))?;
        let [x_px, y_px] =
            project_to_viewport(&snapshot, unit.interaction_anchor_mm(), width_px, height_px)
                .ok_or_else(|| format!("unit {unit_id} does not project into the viewport"))?;
        serde_json::to_string(&ViewportPoint { x_px, y_px }).map_err(|error| error.to_string())
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_ground_viewport(
    x_mm: u32,
    y_mm: u32,
    width_px: f64,
    height_px: f64,
) -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        PointerPosition::new(0.0, 0.0, width_px, height_px)?;
        let snapshot = sandbox.snapshot();
        if x_mm > snapshot.battlefield.width_mm || y_mm > snapshot.battlefield.depth_mm {
            return Err("projected ground point must be inside the battlefield".to_owned());
        }
        let [x_px, y_px] = snapshot
            .camera
            .project_ground_point_on_terrain(
                snapshot.battlefield,
                snapshot.terrain,
                BattlePoint::new(x_mm, y_mm),
                width_px as f32,
                height_px as f32,
            )
            .ok_or_else(|| "ground point does not project into the viewport".to_owned())?;
        serde_json::to_string(&ViewportPoint {
            x_px: f64::from(x_px),
            y_px: f64::from(y_px),
        })
        .map_err(|error| error.to_string())
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_control(request_json: &str) -> Result<String, JsValue> {
    let request: TacticalControlRequest = serde_json::from_str(request_json)
        .map_err(|error| js_error(format!("invalid tactical control request: {error}")))?;
    with_sandbox(|sandbox| {
        sandbox.apply_control(request)?;
        sandbox.status_json()
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_set_formation(kind: &str) -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        sandbox.set_selected_formation(kind)?;
        sandbox.status_json()
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_status() -> Result<String, JsValue> {
    SANDBOX.with(|slot| {
        let slot = slot.borrow();
        let sandbox = slot
            .as_ref()
            .ok_or_else(|| js_error("battle sandbox has not been initialized"))?;
        status_result(sandbox)
    })
}

/// The presentation-only battlefield audio voices of the current frame.
/// Pause plays ambience only. Reading it never changes the battle.
#[wasm_bindgen]
pub fn battle_sandbox_audio_frame() -> Result<String, JsValue> {
    SANDBOX.with(|slot| {
        let slot = slot.borrow();
        let sandbox = slot
            .as_ref()
            .ok_or_else(|| js_error("battle sandbox has not been initialized"))?;
        let frame =
            BattleAudioFrame::project(&sandbox.snapshot(), !sandbox.paused, AudioBudget::DEFAULT);
        serde_json::to_string(&frame).map_err(js_error)
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_reset() -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        sandbox.reset()?;
        sandbox.status_json()
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_set_location(location: &str) -> Result<String, JsValue> {
    let location = parse_location(location)?;
    with_sandbox(|sandbox| {
        sandbox.reset_at_location(location)?;
        sandbox.status_json()
    })
}

/// Selects a packaged atmosphere profile for the current scenario, or the
/// battlefield location's default for `"auto"`. Presentation only: the battle
/// is neither reset nor changed.
#[wasm_bindgen]
pub fn battle_sandbox_set_atmosphere(profile_id: &str) -> Result<String, JsValue> {
    let profile = match profile_id {
        "auto" => None,
        id => Some(
            AtmospherePackage::packaged()
                .profile(id)
                .ok_or_else(|| js_error(format!("unknown atmosphere profile {id}")))?,
        ),
    };
    with_sandbox(|sandbox| {
        sandbox.atmosphere_override = profile;
        sandbox.render()?;
        sandbox.status_json()
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_set_paused(paused: bool) -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        sandbox.set_paused(paused);
        sandbox.status_json()
    })
}

/// Selects a documented simulation speed (0.5, 1, 2 or 4). Speed only changes
/// tick scheduling in [`BrowserSandbox::frame`].
#[wasm_bindgen]
pub fn battle_sandbox_set_speed(multiplier: f64) -> Result<String, JsValue> {
    let speed = SimulationSpeed::from_multiplier(multiplier).map_err(js_error)?;
    with_sandbox(|sandbox| {
        sandbox.set_speed(speed);
        sandbox.status_json()
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_pan(direction: &str) -> Result<String, JsValue> {
    let (delta_x_mm, delta_y_mm) = match direction {
        "left" => (-CAMERA_PAN_MM, 0.0),
        "right" => (CAMERA_PAN_MM, 0.0),
        "up" => (0.0, -CAMERA_PAN_MM),
        "down" => (0.0, CAMERA_PAN_MM),
        _ => return Err(js_error(format!("unknown camera direction {direction}"))),
    };
    battle_sandbox_control(
        &serde_json::json!({
            "kind": "panCamera",
            "deltaXMm": delta_x_mm,
            "deltaYMm": delta_y_mm,
        })
        .to_string(),
    )
}
