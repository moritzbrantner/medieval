//! Presentation-only battlefield audio: ambience, formation movement, melee,
//! cavalry, ranged fire and routing.
//!
//! [`BattleAudioFrame::project`] is a pure function of one
//! [`BattleRenderSnapshot`] and an [`AudioBudget`]. It only reads state the
//! core already reported (movement destinations, engagement targets, routing,
//! cavalry charge state, the latest pulse's [`RangedShot`]s and the
//! atmosphere profile) and never feeds anything back into `medieval-core`.
//! Platform adapters play the frame; a missing or failing audio device only
//! means silence.
//!
//! Sound is aggregated rather than voiced per soldier: looping beds of one
//! sound are merged per battlefield cluster, weighted by the soldiers they
//! carry, and every frame is capped by the budget, so a battle of any size
//! plays a bounded number of voices.

use std::collections::BTreeMap;

use medieval_core::{
    BattlePoint, CavalryChargeState, RangedShot, RangedShotKind, TACTICAL_TICKS_PER_SECOND,
    TacticalBattleState, UnitKind,
};
use serde::Serialize;

use crate::{
    BattleMusic, BattleRenderSnapshot, PrecipitationKind, RenderUnitInstance,
    terrain::terrain_height_mm,
    vfx::{is_moving, melee_partner},
};

/// Beds of one sound within one cluster cell are merged into one voice.
const CLUSTER_CELL_MM: u32 = 40_000;
/// Soldiers that make a bed play at full intensity.
const FULL_INTENSITY_SOLDIERS: f32 = 160.0;
/// Distance from the listener at which distance attenuation starts.
const REFERENCE_DISTANCE_MM: f32 = 60_000.0;
const ROLLOFF_EXPONENT: f32 = 0.9;
/// Voices quieter than this are not worth a voice slot.
const MIN_GAIN: f32 = 0.02;
/// At most this many beds of one sound, so one busy kind cannot take every slot.
const MAX_LOOPS_PER_SOUND: usize = 2;
/// Volleys and stones announce their release within this many ticks of the
/// pulse that resolved them.
const RELEASE_WINDOW_TICKS: u64 = 6;
/// Arrows land after this many ticks; matches the VFX arrow flight.
const ARROW_FLIGHT_TICKS: u64 = 12;
/// Stones land after this many ticks; matches the VFX stone flight.
const STONE_FLIGHT_TICKS: u64 = 14;
const PULSE_TICKS: u64 = TACTICAL_TICKS_PER_SECOND as u64;
const WIND_GAIN: f32 = 0.45;
const RAIN_GAIN: f32 = 0.6;
/// JSON numbers are exact in JavaScript up to 2^53.
const ID_MASK: u64 = (1 << 53) - 1;

/// Volume categories a player can set independently, beneath the master
/// volume. The battlefield layer plays `Ambience` and `Effects`, the music
/// player follows [`BattleAudioFrame::music`] on `Music`, and `Interface` is
/// reserved for UI sounds.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AudioCategory {
    Ambience,
    Effects,
    Music,
    Interface,
}

impl AudioCategory {
    pub const ALL: [Self; 4] = [Self::Ambience, Self::Effects, Self::Music, Self::Interface];
}

/// One battlefield sound the adapters know how to play.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BattleSound {
    /// Battlefield wind bed.
    Wind,
    /// Rain bed of a precipitation atmosphere profile.
    Rain,
    /// Infantry formations on the move.
    March,
    /// Cavalry on the move.
    Gallop,
    /// Engaged formations in melee contact.
    Melee,
    /// Routed formations fleeing.
    Rout,
    /// A volley leaving the bows (field archers or a tower).
    Volley,
    /// A volley landing.
    ArrowImpact,
    /// A catapult arm releasing.
    CatapultLaunch,
    /// A catapult stone landing on the field or the gate.
    StoneImpact,
    /// Charging cavalry striking home.
    ChargeImpact,
}

impl BattleSound {
    #[must_use]
    pub const fn category(self) -> AudioCategory {
        match self {
            Self::Wind | Self::Rain => AudioCategory::Ambience,
            _ => AudioCategory::Effects,
        }
    }

    /// Looping beds keep playing while their voice is present; every other
    /// sound is a one-shot.
    #[must_use]
    pub const fn looping(self) -> bool {
        matches!(
            self,
            Self::Wind | Self::Rain | Self::March | Self::Gallop | Self::Melee | Self::Rout
        )
    }
}

/// Upper bound on voices per audio frame. Beds and one-shots past it are
/// dropped quietest first.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct AudioBudget {
    pub max_loops: u16,
    pub max_one_shots: u16,
}

impl AudioBudget {
    pub const DEFAULT: Self = Self {
        max_loops: 8,
        max_one_shots: 6,
    };
}

impl Default for AudioBudget {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// One voice the adapter should be playing.
///
/// A looping voice keeps its `id` while it lasts: adapters update its gain and
/// pan and stop it once its `id` leaves the frame. A one-shot plays once when
/// its `id` first appears; later frames that still carry it do not replay it.
#[derive(Copy, Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioVoice {
    pub id: u64,
    pub sound: BattleSound,
    pub category: AudioCategory,
    pub looping: bool,
    /// Linear gain in `0..=1`: intensity times distance attenuation.
    pub gain: f32,
    /// Stereo position in `-1..=1` (left to right) from the camera.
    pub pan: f32,
}

/// Every voice of one presented battle frame.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BattleAudioFrame {
    pub tick: u64,
    pub voices: Vec<AudioVoice>,
    /// Voices the budget left out.
    pub dropped_voices: u32,
    /// Music intensity the battle state implies; the player decides when and
    /// how to follow it.
    pub music: BattleMusic,
}

struct Listener {
    eye: [f32; 3],
    right: [f32; 3],
}

impl Listener {
    fn place(&self, position: [f32; 3]) -> (f32, f32) {
        let offset = [0, 1, 2].map(|axis| position[axis] - self.eye[axis]);
        let distance = (offset[0].powi(2) + offset[1].powi(2) + offset[2].powi(2)).sqrt();
        let attenuation =
            (REFERENCE_DISTANCE_MM / distance.max(REFERENCE_DISTANCE_MM)).powf(ROLLOFF_EXPONENT);
        let pan = if distance > 0.0 {
            (offset[0] * self.right[0] + offset[1] * self.right[1] + offset[2] * self.right[2])
                / distance
        } else {
            0.0
        };
        (attenuation, pan.clamp(-1.0, 1.0))
    }
}

#[derive(Default)]
struct Bed {
    soldiers: f32,
    weighted: [f32; 3],
}

impl BattleAudioFrame {
    /// The voices `snapshot` implies. `active` is false while the adapter
    /// holds the simulation (pause): only ambience plays then. Deployment and
    /// finished battles are ambience only as well.
    #[must_use]
    pub fn project(snapshot: &BattleRenderSnapshot, active: bool, budget: AudioBudget) -> Self {
        let projection = snapshot
            .camera
            .projection_on_terrain(snapshot.battlefield, snapshot.terrain);
        let listener = Listener {
            eye: projection.eye_mm,
            right: projection.right,
        };
        let mut loops = vec![ambient(BattleSound::Wind, WIND_GAIN)];
        if snapshot
            .atmosphere
            .precipitation
            .as_ref()
            .is_some_and(|rain| rain.kind == PrecipitationKind::Rain)
        {
            loops.push(ambient(BattleSound::Rain, RAIN_GAIN));
        }
        let mut one_shots = Vec::new();
        if active && snapshot.battle_state == TacticalBattleState::Running {
            loops.extend(battle_beds(snapshot, &listener));
            one_shots.extend(shot_cues(snapshot, &listener));
            one_shots.extend(charge_cues(snapshot, &listener));
        }

        let before = loops.len() + one_shots.len();
        loops.retain(|voice| voice.gain >= MIN_GAIN);
        one_shots.retain(|voice| voice.gain >= MIN_GAIN);
        let quiet = before - loops.len() - one_shots.len();
        let mut voices = Vec::new();
        let kept_loops = admit(loops, usize::from(budget.max_loops), &mut voices);
        let kept_shots = admit(one_shots, usize::from(budget.max_one_shots), &mut voices);
        Self {
            tick: snapshot.tick,
            dropped_voices: (before - quiet - kept_loops - kept_shots) as u32,
            voices,
            music: BattleMusic::derive(snapshot),
        }
    }
}

/// Keeps the loudest `limit` voices (ties by id) and returns how many.
fn admit(mut candidates: Vec<AudioVoice>, limit: usize, out: &mut Vec<AudioVoice>) -> usize {
    candidates.sort_by(|left, right| {
        right
            .gain
            .partial_cmp(&left.gain)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(left.id.cmp(&right.id))
    });
    candidates.truncate(limit);
    let kept = candidates.len();
    out.extend(candidates);
    kept
}

fn ambient(sound: BattleSound, gain: f32) -> AudioVoice {
    AudioVoice {
        id: voice_id(sound, &[]),
        sound,
        category: sound.category(),
        looping: true,
        gain,
        pan: 0.0,
    }
}

/// Movement, melee and rout beds merged per sound and cluster cell.
fn battle_beds(snapshot: &BattleRenderSnapshot, listener: &Listener) -> Vec<AudioVoice> {
    let mut beds: BTreeMap<(BattleSound, u32, u32), Bed> = BTreeMap::new();
    let mut add = |sound: BattleSound, point: BattlePoint, height: f32, soldiers: u16| {
        let bed = beds
            .entry((
                sound,
                point.x_mm / CLUSTER_CELL_MM,
                point.y_mm / CLUSTER_CELL_MM,
            ))
            .or_default();
        let soldiers = f32::from(soldiers);
        bed.soldiers += soldiers;
        bed.weighted[0] += point.x_mm as f32 * soldiers;
        bed.weighted[1] += height * soldiers;
        bed.weighted[2] += point.y_mm as f32 * soldiers;
    };
    for unit in &snapshot.units {
        if unit.soldiers == 0 {
            continue;
        }
        if unit.routed {
            add(
                BattleSound::Rout,
                unit.position,
                unit.terrain_elevation_mm,
                unit.soldiers,
            );
        } else if let Some(target) = melee_partner(snapshot, unit) {
            let point = BattlePoint::new(
                unit.position.x_mm / 2 + target.position.x_mm / 2,
                unit.position.y_mm / 2 + target.position.y_mm / 2,
            );
            let height = terrain_height_mm(snapshot.terrain, snapshot.battlefield, point) as f32;
            add(BattleSound::Melee, point, height, unit.soldiers);
        } else if is_moving(unit) {
            add(
                movement_sound(unit),
                unit.position,
                unit.terrain_elevation_mm,
                unit.soldiers,
            );
        }
    }

    let mut voices: Vec<AudioVoice> = beds
        .into_iter()
        .map(|((sound, cell_x, cell_z), bed)| {
            let center = bed.weighted.map(|sum| sum / bed.soldiers);
            let intensity = (bed.soldiers / FULL_INTENSITY_SOLDIERS).sqrt().min(1.0);
            let (attenuation, pan) = listener.place(center);
            AudioVoice {
                id: voice_id(sound, &[u64::from(cell_x), u64::from(cell_z)]),
                sound,
                category: sound.category(),
                looping: true,
                gain: intensity * attenuation,
                pan,
            }
        })
        .collect();
    // Only the loudest few beds of each sound compete for the budget.
    voices.sort_by(|left, right| {
        left.sound
            .cmp(&right.sound)
            .then(
                right
                    .gain
                    .partial_cmp(&left.gain)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then(left.id.cmp(&right.id))
    });
    let mut kept = Vec::with_capacity(voices.len());
    let mut current = None;
    let mut count = 0;
    for voice in voices {
        if current != Some(voice.sound) {
            current = Some(voice.sound);
            count = 0;
        }
        if count < MAX_LOOPS_PER_SOUND {
            kept.push(voice);
            count += 1;
        }
    }
    kept
}

fn movement_sound(unit: &RenderUnitInstance) -> BattleSound {
    if unit.unit_kind == Some(UnitKind::Knights) || unit.charge_state.is_some() {
        BattleSound::Gallop
    } else {
        BattleSound::March
    }
}

/// Release and landing cues of the latest pulse's shots.
fn shot_cues(snapshot: &BattleRenderSnapshot, listener: &Listener) -> Vec<AudioVoice> {
    let mut cues = Vec::new();
    for (index, shot) in snapshot.ranged_shots.iter().enumerate() {
        let age = snapshot.tick.saturating_sub(shot.tick);
        if age >= PULSE_TICKS {
            continue;
        }
        let (release, impact, flight) = match shot.kind {
            RangedShotKind::Volley | RangedShotKind::TowerVolley => (
                BattleSound::Volley,
                BattleSound::ArrowImpact,
                ARROW_FLIGHT_TICKS,
            ),
            RangedShotKind::CatapultStone => (
                BattleSound::CatapultLaunch,
                BattleSound::StoneImpact,
                STONE_FLIGHT_TICKS,
            ),
        };
        let (sound, point) = if age < RELEASE_WINDOW_TICKS {
            (release, shot.from)
        } else if age >= flight {
            (impact, shot.to)
        } else {
            continue;
        };
        cues.push(cue(snapshot, listener, sound, point, shot_key(shot, index)));
    }
    cues
}

/// One cue per cavalry unit while its charge is in contact.
fn charge_cues(snapshot: &BattleRenderSnapshot, listener: &Listener) -> Vec<AudioVoice> {
    snapshot
        .units
        .iter()
        .filter(|unit| matches!(unit.charge_state, Some(CavalryChargeState::Contact { .. })))
        .map(|unit| {
            cue(
                snapshot,
                listener,
                BattleSound::ChargeImpact,
                unit.position,
                fnv(unit.unit_id.as_bytes()),
            )
        })
        .collect()
}

fn cue(
    snapshot: &BattleRenderSnapshot,
    listener: &Listener,
    sound: BattleSound,
    point: BattlePoint,
    key: u64,
) -> AudioVoice {
    let height = terrain_height_mm(snapshot.terrain, snapshot.battlefield, point) as f32;
    let (attenuation, pan) =
        listener.place([point.x_mm as f32, height + 1_000.0, point.y_mm as f32]);
    AudioVoice {
        id: voice_id(sound, &[key]),
        sound,
        category: sound.category(),
        looping: false,
        gain: attenuation,
        pan,
    }
}

fn shot_key(shot: &RangedShot, index: usize) -> u64 {
    let mut bytes = Vec::with_capacity(40);
    for value in [
        shot.tick,
        u64::from(shot.from.x_mm),
        u64::from(shot.from.y_mm),
        u64::from(shot.to.x_mm),
        u64::from(shot.to.y_mm),
        index as u64,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    fnv(&bytes)
}

fn voice_id(sound: BattleSound, parts: &[u64]) -> u64 {
    let mut bytes = vec![sound as u8];
    for part in parts {
        bytes.extend_from_slice(&part.to_le_bytes());
    }
    fnv(&bytes) & ID_MASK
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AtmospherePackage, RenderViewState};
    use medieval_core::{
        BattleSide, BattlefieldLocation, FlatBattlefield, Formation, MovementOrder, TacticalBattle,
        TacticalUnit,
    };

    /// Open ground without impassable cliffs.
    const LOCATION: BattlefieldLocation = BattlefieldLocation::ForestClearing;

    fn field() -> FlatBattlefield {
        FlatBattlefield::new(120_000, 80_000)
    }

    fn unit(id: &str, side: BattleSide, x: u32, y: u32) -> TacticalUnit {
        TacticalUnit::new(
            id,
            side,
            40,
            BattlePoint::new(x, y),
            Formation::Line { files: 10 },
            1_200,
        )
    }

    fn snapshot(battle: &TacticalBattle) -> BattleRenderSnapshot {
        BattleRenderSnapshot::capture(battle, &RenderViewState::fit(battle.battlefield()))
    }

    fn sounds(frame: &BattleAudioFrame) -> Vec<BattleSound> {
        frame.voices.iter().map(|voice| voice.sound).collect()
    }

    fn skirmish() -> TacticalBattle {
        let mut battle = TacticalBattle::new_at_location(
            field(),
            vec![
                unit("marcher", BattleSide::Attacker, 10_000, 10_000),
                unit("knights", BattleSide::Attacker, 10_000, 60_000)
                    .with_unit_kind(UnitKind::Knights),
                unit("left", BattleSide::Attacker, 60_000, 40_000),
                unit("right", BattleSide::Defender, 61_000, 40_000),
                unit("archers", BattleSide::Defender, 100_000, 40_000).with_attack_range_mm(50_000),
            ],
            LOCATION,
        )
        .unwrap();
        for (unit_id, y) in [("marcher", 10_000), ("knights", 60_000)] {
            battle
                .issue_move_order(MovementOrder {
                    unit_id: unit_id.into(),
                    destination: BattlePoint::new(50_000, y),
                })
                .unwrap();
        }
        battle.issue_engagement_order("left", "right").unwrap();
        battle.issue_engagement_order("right", "left").unwrap();
        battle.issue_engagement_order("archers", "left").unwrap();
        battle
    }

    #[test]
    fn deployment_and_pause_play_ambience_only() {
        let mut deploying = snapshot(&skirmish());
        deploying.battle_state = TacticalBattleState::Deployment;
        let frame = BattleAudioFrame::project(&deploying, true, AudioBudget::DEFAULT);
        assert_eq!(sounds(&frame), vec![BattleSound::Wind]);

        let mut running = skirmish();
        running.advance_ticks(TACTICAL_TICKS_PER_SECOND);
        let paused = BattleAudioFrame::project(&snapshot(&running), false, AudioBudget::DEFAULT);
        assert!(
            paused
                .voices
                .iter()
                .all(|voice| voice.category == AudioCategory::Ambience)
        );
    }

    #[test]
    fn rain_profiles_add_a_rain_bed() {
        let battle = skirmish();
        let mut snapshot = snapshot(&battle);
        snapshot.atmosphere = AtmospherePackage::packaged()
            .profile("rain")
            .expect("packaged rain profile");
        let frame = BattleAudioFrame::project(&snapshot, false, AudioBudget::DEFAULT);
        let mut heard = sounds(&frame);
        heard.sort();
        assert_eq!(heard, vec![BattleSound::Wind, BattleSound::Rain]);
    }

    #[test]
    fn movement_melee_and_volleys_follow_core_state() {
        let mut battle = skirmish();
        battle.advance_ticks(TACTICAL_TICKS_PER_SECOND);
        let release = snapshot(&battle);
        assert!(
            !release.ranged_shots.is_empty(),
            "the archers loosed on the pulse"
        );
        let frame = BattleAudioFrame::project(&release, true, AudioBudget::DEFAULT);
        let heard = sounds(&frame);
        for sound in [
            BattleSound::March,
            BattleSound::Gallop,
            BattleSound::Melee,
            BattleSound::Volley,
        ] {
            assert!(heard.contains(&sound), "{sound:?} missing from {heard:?}");
        }
        assert!(!heard.contains(&BattleSound::ArrowImpact));
        for voice in &frame.voices {
            assert!((0.0..=1.0).contains(&voice.gain));
            assert!((-1.0..=1.0).contains(&voice.pan));
            assert_eq!(voice.looping, voice.sound.looping());
            assert!(voice.id <= ID_MASK);
        }

        battle.advance_ticks(ARROW_FLIGHT_TICKS as u32);
        let landing = BattleAudioFrame::project(&snapshot(&battle), true, AudioBudget::DEFAULT);
        assert!(sounds(&landing).contains(&BattleSound::ArrowImpact));
        assert!(!sounds(&landing).contains(&BattleSound::Volley));
    }

    #[test]
    fn beds_keep_their_id_while_the_formation_stays_in_its_cluster() {
        let mut battle = skirmish();
        battle.advance_ticks(2);
        let first = BattleAudioFrame::project(&snapshot(&battle), true, AudioBudget::DEFAULT);
        battle.advance_ticks(1);
        let second = BattleAudioFrame::project(&snapshot(&battle), true, AudioBudget::DEFAULT);
        let melee = |frame: &BattleAudioFrame| {
            frame
                .voices
                .iter()
                .find(|voice| voice.sound == BattleSound::Melee)
                .map(|voice| voice.id)
        };
        assert!(melee(&first).is_some());
        assert_eq!(melee(&first), melee(&second));
    }

    #[test]
    fn mass_battles_stay_within_the_voice_budget() {
        let mut units = Vec::new();
        for index in 0..60_u32 {
            let x = 2_000 + (index % 12) * 9_500;
            let y = 5_000 + (index / 12) * 15_000;
            units.push(unit(&format!("a{index}"), BattleSide::Attacker, x, y));
        }
        let mut battle = TacticalBattle::new_at_location(field(), units, LOCATION).unwrap();
        for index in 0..60_u32 {
            battle
                .issue_move_order(MovementOrder {
                    unit_id: format!("a{index}"),
                    destination: BattlePoint::new(60_000, 40_000),
                })
                .unwrap();
        }
        battle.advance_ticks(1);
        let mut crowded = snapshot(&battle);
        let shot = RangedShot {
            tick: crowded.tick,
            kind: RangedShotKind::Volley,
            side: BattleSide::Attacker,
            from: BattlePoint::new(20_000, 20_000),
            to: BattlePoint::new(40_000, 20_000),
            at_gate: false,
        };
        crowded.ranged_shots = vec![shot; 200];

        let frame = BattleAudioFrame::project(&crowded, true, AudioBudget::DEFAULT);
        let loops = frame.voices.iter().filter(|voice| voice.looping).count();
        let one_shots = frame.voices.len() - loops;
        assert!(loops <= usize::from(AudioBudget::DEFAULT.max_loops));
        assert_eq!(one_shots, usize::from(AudioBudget::DEFAULT.max_one_shots));
        assert!(frame.dropped_voices > 0);
        let marches = frame
            .voices
            .iter()
            .filter(|voice| voice.sound == BattleSound::March)
            .count();
        assert!((1..=MAX_LOOPS_PER_SOUND).contains(&marches));
    }

    #[test]
    fn projection_is_deterministic() {
        let mut battle = skirmish();
        battle.advance_ticks(TACTICAL_TICKS_PER_SECOND);
        let snapshot = snapshot(&battle);
        assert_eq!(
            BattleAudioFrame::project(&snapshot, true, AudioBudget::DEFAULT),
            BattleAudioFrame::project(&snapshot, true, AudioBudget::DEFAULT),
        );
    }
}
