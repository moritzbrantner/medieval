use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use medieval_core::{
    BuildingId, CampaignSave, CampaignState, EconomyOverview, ProvinceConstruction,
    RecruitmentOption, SettlementUpgradeOption, TacticalBattleResult, TacticalBattleSeed, UnitKind,
    new_campaign as fresh_campaign,
};
use medieval_core::{ProvinceTaxation, TaxPolicy};
use tauri::{AppHandle, Manager, State};

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod native_battle;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use native_battle::{
    close_native_campaign_battle, control_native_battle, native_battle_audio_frame,
    native_campaign_battle_status, open_native_battle_renderer, open_native_campaign_battle,
};

const SAVE_FILE_NAME: &str = "campaign-save.json";

#[derive(Clone, Debug, PartialEq, Eq)]
struct GameSession {
    campaign: CampaignState,
    player_faction: String,
}

impl Default for GameSession {
    fn default() -> Self {
        Self {
            campaign: fresh_campaign(),
            player_faction: "england".to_owned(),
        }
    }
}

struct GameState(Mutex<GameSession>);

impl Default for GameState {
    fn default() -> Self {
        Self(Mutex::new(GameSession::default()))
    }
}

fn lock_session<'a>(
    state: &'a State<'_, GameState>,
) -> Result<MutexGuard<'a, GameSession>, String> {
    state
        .0
        .lock()
        .map_err(|_| "campaign state lock was poisoned".to_owned())
}

fn ensure_campaign_running(session: &GameSession) -> Result<(), String> {
    session
        .campaign
        .ensure_undecided()
        .map_err(|error| error.to_string())
}

fn campaign_save_path(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|directory| directory.join(SAVE_FILE_NAME))
        .map_err(|error| format!("could not resolve the Medieval save directory: {error}"))
}

fn save_session_to_path(session: &GameSession, path: &Path) -> Result<(), String> {
    let document =
        CampaignSave::from_campaign(session.campaign.clone(), session.player_faction.clone())
            .map_err(|error| error.to_string())?
            .to_json()
            .map_err(|error| error.to_string())?;
    write_save_document(path, &document)
}

fn decode_session_document(document: &str) -> Result<GameSession, String> {
    let save = CampaignSave::from_json(document).map_err(|error| error.to_string())?;
    Ok(GameSession {
        campaign: save.campaign,
        player_faction: save.player_faction,
    })
}

/// Puts a backup that decoded back in the place of the save it stands in for.
fn restore_backup(backup: &Path, path: &Path) -> Result<(), String> {
    fs::rename(backup, path).map_err(|error| {
        format!(
            "validated campaign save backup {} but could not recover it to {}: {error}",
            backup.display(),
            path.display()
        )
    })
}

fn load_session_from_path(path: &Path) -> Result<GameSession, String> {
    let backup = path.with_extension("json.bak");
    let save_error = match fs::read_to_string(path) {
        Ok(document) => match decode_session_document(&document) {
            Ok(loaded) => return Ok(loaded),
            Err(error) => error,
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let backup_document = fs::read_to_string(&backup).map_err(|backup_error| {
                if backup_error.kind() == std::io::ErrorKind::NotFound {
                    format!("could not read campaign save {}: {error}", path.display())
                } else {
                    format!(
                        "could not read staged campaign save backup {}: {backup_error}",
                        backup.display()
                    )
                }
            })?;

            let loaded = decode_session_document(&backup_document)?;
            restore_backup(&backup, path)?;
            return Ok(loaded);
        }
        Err(error) => format!("could not read campaign save {}: {error}", path.display()),
    };

    // The save is there but unusable, as after a power loss that kept its name and lost its
    // data. The previous save is still good if it survived as the backup.
    let Some(loaded) = fs::read_to_string(&backup)
        .ok()
        .and_then(|document| decode_session_document(&document).ok())
    else {
        return Err(save_error);
    };
    restore_backup(&backup, path)?;
    Ok(loaded)
}

fn load_into_session(session: &mut GameSession, path: &Path) -> Result<(), String> {
    let loaded = load_session_from_path(path)?;
    *session = loaded;
    Ok(())
}

/// Writes a file and returns only once its data is on the disk.
fn write_file_durably(path: &Path, contents: &str) -> std::io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()
}

/// Makes the renames and removals inside a directory survive a power loss.
#[cfg(unix)]
fn sync_directory(directory: &Path) -> std::io::Result<()> {
    fs::File::open(directory)?.sync_all()
}

/// Windows cannot flush a directory; NTFS journals the renames itself.
#[cfg(not(unix))]
fn sync_directory(_directory: &Path) -> std::io::Result<()> {
    Ok(())
}

fn write_save_document(path: &Path, document: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "campaign save path has no parent directory".to_owned())?;
    fs::create_dir_all(parent).map_err(|error| {
        format!(
            "could not create campaign save directory {}: {error}",
            parent.display()
        )
    })?;

    // The new save must be on the disk before anything is renamed: a rename can outlive a power
    // loss that the data of the renamed file does not.
    let temporary = path.with_extension("json.tmp");
    let backup = path.with_extension("json.bak");
    if let Err(error) = write_file_durably(&temporary, document) {
        let _ = fs::remove_file(&temporary);
        return Err(format!(
            "could not write temporary campaign save {}: {error}",
            temporary.display()
        ));
    }

    let had_existing = path.exists();
    if had_existing {
        if backup.exists() {
            fs::remove_file(&backup).map_err(|error| {
                format!(
                    "could not clear previous campaign save backup {}: {error}",
                    backup.display()
                )
            })?;
        }
        fs::rename(path, &backup).map_err(|error| {
            format!(
                "could not stage previous campaign save {}: {error}",
                path.display()
            )
        })?;
    }

    if let Err(error) = fs::rename(&temporary, path) {
        if had_existing {
            let _ = fs::rename(&backup, path);
        }
        let _ = fs::remove_file(&temporary);
        return Err(format!(
            "could not install campaign save {}: {error}",
            path.display()
        ));
    }

    // The save is installed, so a directory that cannot be flushed does not fail it. The backup
    // goes only once the renames are on the disk; left behind, the next save clears it.
    if sync_directory(parent).is_ok() {
        let _ = fs::remove_file(&backup);
    }
    Ok(())
}

#[tauri::command]
fn campaign_state(state: State<'_, GameState>) -> Result<CampaignState, String> {
    Ok(lock_session(&state)?.campaign.clone())
}

#[tauri::command]
fn campaign_player_faction(state: State<'_, GameState>) -> Result<String, String> {
    Ok(lock_session(&state)?.player_faction.clone())
}

#[tauri::command]
fn campaign_winner(state: State<'_, GameState>) -> Result<Option<String>, String> {
    Ok(lock_session(&state)?.campaign.winner())
}

#[tauri::command]
fn economy_overview(state: State<'_, GameState>) -> Result<EconomyOverview, String> {
    let session = lock_session(&state)?;
    session
        .campaign
        .economy_overview(&session.player_faction)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn start_new_campaign(
    state: State<'_, GameState>,
    player_faction: String,
) -> Result<CampaignState, String> {
    let mut session = lock_session(&state)?;
    let mut campaign = fresh_campaign();
    campaign
        .select_player_faction(&player_faction)
        .map_err(|error| error.to_string())?;
    session.campaign = campaign;
    session.player_faction = player_faction;
    Ok(session.campaign.clone())
}

#[tauri::command]
fn save_campaign(app: AppHandle, state: State<'_, GameState>) -> Result<(), String> {
    let path = campaign_save_path(&app)?;
    let session = lock_session(&state)?;
    save_session_to_path(&session, &path)
}

#[tauri::command]
fn load_campaign(app: AppHandle, state: State<'_, GameState>) -> Result<CampaignState, String> {
    let path = campaign_save_path(&app)?;
    let mut session = lock_session(&state)?;
    load_into_session(&mut session, &path)?;
    Ok(session.campaign.clone())
}

#[tauri::command]
fn legal_army_destinations(
    state: State<'_, GameState>,
    army_id: String,
) -> Result<Vec<String>, String> {
    let session = lock_session(&state)?;
    ensure_campaign_running(&session)?;
    session
        .campaign
        .legal_destinations(&army_id)
        .map_err(|error| error.to_string())
}

fn move_session_army(
    session: &mut GameSession,
    path: &Path,
    army_id: &str,
    destination: &str,
) -> Result<CampaignState, String> {
    ensure_campaign_running(session)?;
    let mut next = session.clone();
    next.campaign
        .move_army(army_id, destination)
        .map_err(|error| error.to_string())?;
    if next.campaign.pending_battle.is_some() {
        save_session_to_path(&next, path)?;
    }
    *session = next;
    Ok(session.campaign.clone())
}

#[tauri::command]
fn move_army(
    app: AppHandle,
    state: State<'_, GameState>,
    army_id: String,
    destination: String,
) -> Result<CampaignState, String> {
    let path = campaign_save_path(&app)?;
    let mut session = lock_session(&state)?;
    move_session_army(&mut session, &path, &army_id, &destination)
}

#[tauri::command]
fn recruitment_options(
    state: State<'_, GameState>,
    province_id: String,
) -> Result<Vec<RecruitmentOption>, String> {
    let session = lock_session(&state)?;
    ensure_campaign_running(&session)?;
    session
        .campaign
        .recruitment_options(&province_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn queue_recruitment(
    state: State<'_, GameState>,
    province_id: String,
    unit: UnitKind,
) -> Result<CampaignState, String> {
    let mut session = lock_session(&state)?;
    ensure_campaign_running(&session)?;
    session
        .campaign
        .queue_recruitment(&province_id, unit)
        .map_err(|error| error.to_string())?;
    Ok(session.campaign.clone())
}

#[tauri::command]
fn settlement_upgrade_option(
    state: State<'_, GameState>,
    province_id: String,
) -> Result<SettlementUpgradeOption, String> {
    let session = lock_session(&state)?;
    ensure_campaign_running(&session)?;
    session
        .campaign
        .settlement_upgrade_option(&province_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn queue_settlement_upgrade(
    state: State<'_, GameState>,
    province_id: String,
) -> Result<CampaignState, String> {
    let mut session = lock_session(&state)?;
    ensure_campaign_running(&session)?;
    session
        .campaign
        .queue_settlement_upgrade(&province_id)
        .map_err(|error| error.to_string())?;
    Ok(session.campaign.clone())
}

#[tauri::command]
fn province_taxation(
    state: State<'_, GameState>,
    province_id: String,
) -> Result<ProvinceTaxation, String> {
    let session = lock_session(&state)?;
    ensure_campaign_running(&session)?;
    session
        .campaign
        .province_taxation(&province_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn set_tax_policy(
    state: State<'_, GameState>,
    province_id: String,
    policy: TaxPolicy,
) -> Result<CampaignState, String> {
    let mut session = lock_session(&state)?;
    ensure_campaign_running(&session)?;
    session
        .campaign
        .set_tax_policy(&province_id, policy)
        .map_err(|error| error.to_string())?;
    Ok(session.campaign.clone())
}

/// Diplomacy as the player faction may see it: public relations plus only
/// its own proposals.
#[tauri::command]
fn faction_diplomacy(
    state: State<'_, GameState>,
) -> Result<medieval_core::FactionDiplomacy, String> {
    let session = lock_session(&state)?;
    session
        .campaign
        .faction_diplomacy(&session.player_faction)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn diplomatic_command(
    state: State<'_, GameState>,
    command: medieval_core::DiplomaticCommand,
) -> Result<CampaignState, String> {
    let mut session = lock_session(&state)?;
    ensure_campaign_running(&session)?;
    session
        .campaign
        .apply_diplomatic_command(command)
        .map_err(|error| error.to_string())?;
    Ok(session.campaign.clone())
}

#[tauri::command]
fn province_commanders(
    state: State<'_, GameState>,
    province_id: String,
) -> Result<Vec<medieval_core::CommanderProfile>, String> {
    let session = lock_session(&state)?;
    session
        .campaign
        .province_commanders(&province_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn faction_court(
    state: State<'_, GameState>,
    faction_id: String,
) -> Result<medieval_core::CourtProfile, String> {
    let session = lock_session(&state)?;
    session
        .campaign
        .faction_court(&faction_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn resolve_succession_crisis(
    state: State<'_, GameState>,
    claimant_id: String,
) -> Result<CampaignState, String> {
    let mut session = lock_session(&state)?;
    ensure_campaign_running(&session)?;
    session
        .campaign
        .resolve_succession_crisis(&claimant_id)
        .map_err(|error| error.to_string())?;
    Ok(session.campaign.clone())
}

#[tauri::command]
fn designate_heir(
    state: State<'_, GameState>,
    character_id: String,
) -> Result<CampaignState, String> {
    let mut session = lock_session(&state)?;
    ensure_campaign_running(&session)?;
    session
        .campaign
        .designate_heir(&character_id)
        .map_err(|error| error.to_string())?;
    Ok(session.campaign.clone())
}

#[tauri::command]
fn construction_options(
    state: State<'_, GameState>,
    province_id: String,
) -> Result<ProvinceConstruction, String> {
    let session = lock_session(&state)?;
    ensure_campaign_running(&session)?;
    session
        .campaign
        .construction_options(&province_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn queue_construction(
    state: State<'_, GameState>,
    province_id: String,
    building: BuildingId,
) -> Result<CampaignState, String> {
    let mut session = lock_session(&state)?;
    ensure_campaign_running(&session)?;
    session
        .campaign
        .queue_construction(&province_id, building)
        .map_err(|error| error.to_string())?;
    Ok(session.campaign.clone())
}

#[tauri::command]
fn resolve_pending_battle(
    app: AppHandle,
    state: State<'_, GameState>,
    seed: u64,
) -> Result<CampaignState, String> {
    let path = campaign_save_path(&app)?;
    let mut session = lock_session(&state)?;
    let mut next = session.clone();
    ensure_campaign_running(&session)?;
    next.campaign
        .resolve_pending_battle(seed)
        .map_err(|error| error.to_string())?;
    save_session_to_path(&next, &path)?;
    *session = next;
    Ok(session.campaign.clone())
}

#[tauri::command]
fn pending_tactical_battle_seed(state: State<'_, GameState>) -> Result<TacticalBattleSeed, String> {
    lock_session(&state)?
        .campaign
        .pending_tactical_battle_seed()
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn finish_reconciled_tactical_battle(
    app: AppHandle,
    state: State<'_, GameState>,
) -> Result<CampaignState, String> {
    let path = campaign_save_path(&app)?;
    let mut session = lock_session(&state)?;
    let mut next = session.clone();
    next.campaign
        .finish_reconciled_tactical_battle()
        .map_err(|error| error.to_string())?;
    save_session_to_path(&next, &path)?;
    *session = next;
    Ok(session.campaign.clone())
}

#[tauri::command]
fn apply_tactical_battle_result(
    app: AppHandle,
    state: State<'_, GameState>,
    document: String,
) -> Result<CampaignState, String> {
    let result = TacticalBattleResult::from_json(&document).map_err(|error| error.to_string())?;
    let path = campaign_save_path(&app)?;
    let mut session = lock_session(&state)?;
    let mut next = session.clone();
    next.campaign
        .apply_tactical_battle_result(&result)
        .map_err(|error| error.to_string())?;
    save_session_to_path(&next, &path)?;
    *session = next;
    Ok(session.campaign.clone())
}

#[tauri::command]
fn end_player_turn(
    app: AppHandle,
    state: State<'_, GameState>,
    seed: u64,
) -> Result<CampaignState, String> {
    let mut session = lock_session(&state)?;
    let mut next = session.clone();
    next.campaign
        .end_player_turn(&session.player_faction, seed)
        .map_err(|error| error.to_string())?;

    let path = campaign_save_path(&app)?;
    save_session_to_path(&next, &path)?;
    *session = next;
    Ok(session.campaign.clone())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
fn open_native_battle_renderer() -> Result<(), String> {
    Err("the native tactical renderer is currently desktop-only".to_owned())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
fn control_native_battle() -> Result<(), String> {
    Err("native tactical controls are currently desktop-only".to_owned())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
fn open_native_campaign_battle() -> Result<(), String> {
    Err("native campaign battles are currently desktop-only".to_owned())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
fn native_campaign_battle_status() -> Result<(), String> {
    Err("native campaign battles are currently desktop-only".to_owned())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
fn close_native_campaign_battle() -> Result<(), String> {
    Err("native campaign battles are currently desktop-only".to_owned())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
fn native_battle_audio_frame() -> Result<Option<()>, String> {
    Ok(None)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default().manage(GameState::default());

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let builder = builder.setup(|app| {
        native_battle::install(app)?;
        Ok(())
    });

    builder
        .invoke_handler(tauri::generate_handler![
            campaign_state,
            campaign_player_faction,
            campaign_winner,
            economy_overview,
            faction_diplomacy,
            diplomatic_command,
            start_new_campaign,
            save_campaign,
            load_campaign,
            legal_army_destinations,
            move_army,
            recruitment_options,
            queue_recruitment,
            settlement_upgrade_option,
            queue_settlement_upgrade,
            province_taxation,
            set_tax_policy,
            province_commanders,
            faction_court,
            resolve_succession_crisis,
            designate_heir,
            construction_options,
            queue_construction,
            resolve_pending_battle,
            pending_tactical_battle_seed,
            apply_tactical_battle_result,
            finish_reconciled_tactical_battle,
            open_native_campaign_battle,
            native_campaign_battle_status,
            close_native_campaign_battle,
            native_battle_audio_frame,
            end_player_turn,
            open_native_battle_renderer,
            control_native_battle
        ])
        .run(tauri::generate_context!())
        .expect("failed to run Medieval");
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn test_save_path(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("medieval-save-test-{}-{nonce}", std::process::id()))
            .join(name)
    }

    fn remove_test_directory(path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }

    #[test]
    fn hostile_movement_is_saved_before_becoming_live() {
        let path = test_save_path("campaign-save.json");
        let mut session = GameSession::default();
        move_session_army(&mut session, &path, "england-main", "paris").unwrap();
        assert!(session.campaign.pending_battle.is_some());
        assert_eq!(load_session_from_path(&path).unwrap(), session);
        remove_test_directory(&path);
    }

    #[test]
    fn failed_pending_battle_save_rolls_back_hostile_movement() {
        let path = test_save_path("campaign-save.json");
        let parent = path.parent().unwrap();
        fs::write(parent, "blocks creation of the save directory").unwrap();
        let mut session = GameSession::default();
        let before = session.clone();
        assert!(move_session_army(&mut session, &path, "england-main", "paris").is_err());
        assert_eq!(session, before);
        fs::remove_file(parent).unwrap();
    }

    #[test]
    fn session_save_round_trip_preserves_campaign_and_player_faction() {
        let path = test_save_path("campaign-save.json");
        let mut session = GameSession::default();
        session
            .campaign
            .move_army("england-main", "wessex")
            .unwrap();

        save_session_to_path(&session, &path).unwrap();
        let loaded = load_session_from_path(&path).unwrap();

        assert_eq!(loaded, session);
        remove_test_directory(&path);
    }

    #[test]
    fn save_creates_parent_directories_and_leaves_no_staging_files() {
        let path = test_save_path("nested/campaign-save.json");

        save_session_to_path(&GameSession::default(), &path).unwrap();

        assert!(path.is_file());
        assert!(!path.with_extension("json.tmp").exists());
        assert!(!path.with_extension("json.bak").exists());
        remove_test_directory(&path);
    }

    #[test]
    fn repeated_save_replaces_the_previous_document() {
        let path = test_save_path("campaign-save.json");
        let first = GameSession::default();
        save_session_to_path(&first, &path).unwrap();

        let mut second = first.clone();
        second.campaign.end_turn().unwrap();
        save_session_to_path(&second, &path).unwrap();

        assert_eq!(load_session_from_path(&path).unwrap(), second);
        remove_test_directory(&path);
    }

    #[test]
    fn interrupted_replacement_recovers_the_valid_staged_backup() {
        let path = test_save_path("campaign-save.json");
        let backup = path.with_extension("json.bak");
        let mut expected = GameSession::default();
        expected
            .campaign
            .move_army("england-main", "wessex")
            .unwrap();
        save_session_to_path(&expected, &path).unwrap();
        fs::rename(&path, &backup).unwrap();

        let loaded = load_session_from_path(&path).unwrap();

        assert_eq!(loaded, expected);
        assert!(path.is_file());
        assert!(!backup.exists());
        remove_test_directory(&path);
    }

    #[test]
    fn invalid_staged_backup_fails_closed_without_installing_it() {
        let path = test_save_path("campaign-save.json");
        let backup = path.with_extension("json.bak");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&backup, "{broken").unwrap();

        assert!(load_session_from_path(&path).is_err());
        assert!(!path.exists());
        assert!(backup.exists());
        remove_test_directory(&path);
    }

    fn saved_document(session: &GameSession) -> String {
        let path = test_save_path("campaign-save.json");
        save_session_to_path(session, &path).unwrap();
        let document = fs::read_to_string(&path).unwrap();
        remove_test_directory(&path);
        document
    }

    fn advanced_session() -> GameSession {
        let mut session = GameSession::default();
        session.campaign.end_turn().unwrap();
        session
    }

    /// What a power loss can leave of a save whose data never reached the disk.
    fn damaged_saves() -> Vec<(&'static str, Vec<u8>)> {
        let newer = saved_document(&advanced_session()).into_bytes();
        vec![
            ("empty", Vec::new()),
            ("truncated", newer[..newer.len() / 2].to_vec()),
            ("zero-filled", vec![0; newer.len()]),
            ("not JSON", b"{broken".to_vec()),
            ("not text", vec![0xff, 0xfe, 0x00, 0x9f]),
        ]
    }

    #[test]
    fn damaged_save_falls_back_to_the_backup() {
        let expected = GameSession::default();
        let previous = saved_document(&expected);
        for (damage, bytes) in damaged_saves() {
            let path = test_save_path("campaign-save.json");
            let backup = path.with_extension("json.bak");
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&backup, &previous).unwrap();
            fs::write(&path, &bytes).unwrap();

            let loaded = load_session_from_path(&path);

            assert_eq!(loaded.as_ref(), Ok(&expected), "{damage}");
            assert_eq!(fs::read_to_string(&path).unwrap(), previous, "{damage}");
            assert!(!backup.exists(), "{damage}");
            remove_test_directory(&path);
        }
    }

    #[test]
    fn damaged_save_without_a_usable_backup_reports_the_error_of_the_save() {
        for (damage, bytes) in damaged_saves() {
            for broken_backup in [None, Some("{\"schemaVersion\":")] {
                let path = test_save_path("campaign-save.json");
                let backup = path.with_extension("json.bak");
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, &bytes).unwrap();
                if let Some(document) = broken_backup {
                    fs::write(&backup, document).unwrap();
                }
                let expected = match std::str::from_utf8(&bytes) {
                    Ok(document) => decode_session_document(document).unwrap_err(),
                    Err(_) => format!("could not read campaign save {}", path.display()),
                };

                let error = load_session_from_path(&path).unwrap_err();

                assert!(error.starts_with(&expected), "{damage}: {error}");
                assert_eq!(fs::read(&path).unwrap(), bytes, "{damage}");
                assert_eq!(backup.exists(), broken_backup.is_some(), "{damage}");
                remove_test_directory(&path);
            }
        }
    }

    #[test]
    fn save_after_recovering_the_backup_leaves_only_the_save() {
        let path = test_save_path("campaign-save.json");
        let directory = path.parent().unwrap();
        fs::create_dir_all(directory).unwrap();
        fs::write(
            path.with_extension("json.bak"),
            saved_document(&GameSession::default()),
        )
        .unwrap();
        fs::write(&path, "").unwrap();
        fs::write(path.with_extension("json.tmp"), "{\"schemaVersion\":").unwrap();

        let mut session = load_session_from_path(&path).unwrap();
        session.campaign.end_turn().unwrap();
        save_session_to_path(&session, &path).unwrap();

        let files: Vec<_> = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(files, ["campaign-save.json"]);
        assert_eq!(load_session_from_path(&path).unwrap(), session);
        remove_test_directory(&path);
    }

    #[test]
    fn missing_save_fails_clearly() {
        let path = test_save_path("missing.json");
        let error = load_session_from_path(&path).unwrap_err();

        assert!(error.contains("could not read campaign save"));
        remove_test_directory(&path);
    }

    #[test]
    fn corrupt_save_does_not_replace_the_live_session() {
        let path = test_save_path("campaign-save.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{broken").unwrap();
        let mut session = GameSession::default();
        let before = session.clone();

        assert!(load_into_session(&mut session, &path).is_err());
        assert_eq!(session, before);
        remove_test_directory(&path);
    }

    #[test]
    fn unsupported_save_version_does_not_replace_the_live_session() {
        let path = test_save_path("campaign-save.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"schemaVersion":99,"futureShape":true}"#).unwrap();
        let mut session = GameSession::default();
        let before = session.clone();

        let error = load_into_session(&mut session, &path).unwrap_err();
        assert!(error.contains("unsupported campaign save schema version 99"));
        assert_eq!(session, before);
        remove_test_directory(&path);
    }

    #[test]
    fn app_save_filename_is_fixed_and_not_user_supplied() {
        assert_eq!(SAVE_FILE_NAME, "campaign-save.json");
        assert!(!SAVE_FILE_NAME.contains('/'));
        assert!(!SAVE_FILE_NAME.contains('\\'));
    }
}
