use std::sync::Arc;

use tauri::{AppHandle, State};

use crate::app_state::AppState;
use crate::auth;
use crate::models::{
    ActiveProfile, AwsProfile, LoginResult, MessagePage, MessageQuery, SourceCapability,
    SyncRunSummary, SyncStatus, UnifiedMessage,
};
use crate::sync_engine;

const NOTIFICATION_REGIONS_LEGACY_KEY: &str = "notification_regions";
const NOTIFICATION_REGIONS_KEY_PREFIX: &str = "notification_regions:";

#[tauri::command]
pub fn list_aws_profiles() -> Result<Vec<AwsProfile>, String> {
    auth::list_profiles().map_err(|err| format!("failed to list AWS profiles: {err:#}"))
}

#[tauri::command]
pub fn login_sso(profile_name: String) -> Result<LoginResult, String> {
    auth::login_sso(&profile_name).map_err(|err| format!("failed to run aws sso login: {err:#}"))
}

#[tauri::command]
pub async fn set_active_profile(
    profile_name: String,
    state: State<'_, Arc<AppState>>,
) -> Result<ActiveProfile, String> {
    let profiles =
        auth::list_profiles().map_err(|err| format!("failed to list profiles: {err:#}"))?;
    let matching = profiles
        .iter()
        .find(|profile| profile.name == profile_name)
        .cloned()
        .ok_or_else(|| format!("profile '{profile_name}' was not found"))?;

    let validated = auth::validate_profile_identity(&profile_name, matching.default_region).await.map_err(|err| {
        format!(
            "failed to validate profile with sts:GetCallerIdentity. Ensure credentials are valid: {err:#}"
        )
    })?;

    let _sync_guard = state.sync_gate.lock().await;
    let previous_active = state
        .store
        .get_active_profile()
        .map_err(|err| format!("failed to read current active profile: {err:#}"))?;

    let should_reset_cache = previous_active.as_ref().is_none_or(|previous| {
        previous.profile_name != validated.profile_name
            || previous.account_id != validated.account_id
    });

    if should_reset_cache {
        state.store.clear_cached_message_data().map_err(|err| {
            format!("failed to reset cached messages for profile switch: {err:#}")
        })?;
    }

    state
        .store
        .set_active_profile(&validated)
        .map_err(|err| format!("failed to persist active profile: {err:#}"))?;

    Ok(validated)
}

#[tauri::command]
pub fn get_source_capabilities(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<SourceCapability>, String> {
    let active = state
        .store
        .get_active_profile()
        .map_err(|err| format!("failed to read active profile: {err:#}"))?;

    if let Some(profile) = active {
        return state
            .store
            .list_source_capabilities(&profile.profile_name)
            .map_err(|err| format!("failed to fetch source capabilities: {err:#}"));
    }

    Ok(Vec::new())
}

#[tauri::command]
pub async fn sync_now(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<SyncRunSummary, String> {
    sync_engine::run_sync(&app, state.inner().as_ref()).await
}

#[tauri::command]
pub fn get_sync_status(state: State<'_, Arc<AppState>>) -> Result<SyncStatus, String> {
    Ok(state.sync_status.lock().clone())
}

#[tauri::command]
pub fn list_messages(
    query: MessageQuery,
    state: State<'_, Arc<AppState>>,
) -> Result<MessagePage, String> {
    let active_profile = state
        .store
        .get_active_profile()
        .map_err(|err| format!("failed to read active profile: {err:#}"))?
        .ok_or_else(|| "no active AWS profile set".to_string())?;

    state
        .store
        .list_messages(&active_profile.profile_name, &query)
        .map_err(|err| format!("failed to list messages: {err:#}"))
}

#[tauri::command]
pub fn get_message(id: String, state: State<'_, Arc<AppState>>) -> Result<UnifiedMessage, String> {
    let active_profile = state
        .store
        .get_active_profile()
        .map_err(|err| format!("failed to read active profile: {err:#}"))?
        .ok_or_else(|| "no active AWS profile set".to_string())?;

    state
        .store
        .get_message(&active_profile.profile_name, &id)
        .map_err(|err| format!("failed to get message: {err:#}"))?
        .ok_or_else(|| format!("message '{id}' not found"))
}

#[tauri::command]
pub fn set_message_read(
    id: String,
    read: bool,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    let active_profile = state
        .store
        .get_active_profile()
        .map_err(|err| format!("failed to read active profile: {err:#}"))?
        .ok_or_else(|| "no active AWS profile set".to_string())?;

    state
        .store
        .set_message_read(&active_profile.profile_name, &id, read)
        .map_err(|err| format!("failed to update message read status: {err:#}"))
}

#[tauri::command]
pub fn get_active_profile(
    state: State<'_, Arc<AppState>>,
) -> Result<Option<ActiveProfile>, String> {
    state
        .store
        .get_active_profile()
        .map_err(|err| format!("failed to load active profile: {err:#}"))
}

#[tauri::command]
pub fn set_notification_regions(
    regions: Vec<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    let normalized = normalize_notification_regions(regions);

    if normalized.is_empty() {
        return Err("at least one notification region must be provided".to_string());
    }

    let active_profile = state
        .store
        .get_active_profile()
        .map_err(|err| format!("failed to read active profile: {err:#}"))?
        .ok_or_else(|| "no active AWS profile set".to_string())?;
    let key = notification_regions_key_for_profile(&active_profile.profile_name);

    state
        .store
        .set_setting(&key, &normalized.join(","))
        .map_err(|err| format!("failed to save notification regions: {err:#}"))
}

#[tauri::command]
pub fn get_notification_regions(state: State<'_, Arc<AppState>>) -> Result<Vec<String>, String> {
    let active_profile = state
        .store
        .get_active_profile()
        .map_err(|err| format!("failed to read active profile: {err:#}"))?;

    if let Some(profile) = active_profile {
        let profile_key = notification_regions_key_for_profile(&profile.profile_name);
        let scoped = state
            .store
            .get_setting(&profile_key)
            .map_err(|err| format!("failed to read notification regions: {err:#}"))?;
        if let Some(value) = scoped {
            let regions = parse_notification_regions(&value);
            if !regions.is_empty() {
                return Ok(regions);
            }
        }
    }

    let legacy = state
        .store
        .get_setting(NOTIFICATION_REGIONS_LEGACY_KEY)
        .map_err(|err| format!("failed to read notification regions: {err:#}"))?;

    let Some(value) = legacy else {
        return Ok(Vec::new());
    };

    Ok(parse_notification_regions(&value))
}

fn notification_regions_key_for_profile(profile_name: &str) -> String {
    format!("{NOTIFICATION_REGIONS_KEY_PREFIX}{profile_name}")
}

fn normalize_notification_regions(regions: Vec<String>) -> Vec<String> {
    let mut normalized = Vec::new();
    for region in regions {
        let trimmed = region.trim().to_string();
        if trimmed.is_empty() || normalized.contains(&trimmed) {
            continue;
        }
        normalized.push(trimmed);
    }
    normalized
}

fn parse_notification_regions(value: &str) -> Vec<String> {
    normalize_notification_regions(value.split(',').map(str::to_string).collect())
}
