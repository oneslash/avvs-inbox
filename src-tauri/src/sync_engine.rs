use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use tauri::{AppHandle, Emitter};

use crate::app_state::AppState;
use crate::models::{MessageSource, SourceCapabilityStatus, SyncRunSummary};
use crate::sources::{health, notifications, support, SourceSyncOutput};
use crate::utils::{now_rfc3339, parse_rfc3339};

const HEALTH_REGION: &str = "us-east-1";
const SUPPORT_REGION: &str = "us-east-1";
const NOTIFICATION_REGIONS_LEGACY_KEY: &str = "notification_regions";
const NOTIFICATION_REGIONS_KEY_PREFIX: &str = "notification_regions:";

pub async fn run_sync(app: &AppHandle, state: &AppState) -> Result<SyncRunSummary, String> {
    let _sync_guard = state.sync_gate.lock().await;

    let started_at = now_rfc3339();
    {
        let mut status = state.sync_status.lock();
        status.is_running = true;
        status.last_started_at = Some(started_at.clone());
    }

    let result = run_sync_inner(state).await;

    let finished_at = now_rfc3339();
    let summary = match result {
        Ok(mut summary) => {
            summary.started_at = started_at.clone();
            summary.finished_at = finished_at.clone();
            summary
        }
        Err(err) => SyncRunSummary {
            started_at: started_at.clone(),
            finished_at: finished_at.clone(),
            inserted: 0,
            updated: 0,
            skipped: 0,
            errors: vec![err],
        },
    };

    {
        let mut status = state.sync_status.lock();
        status.is_running = false;
        status.last_finished_at = Some(finished_at);
        status.last_summary = Some(summary.clone());
    }

    if let Err(err) = app.emit("sync:updated", summary.clone()) {
        tracing::warn!("failed to emit sync:updated event: {err}");
    }

    if !summary.errors.is_empty() {
        tracing::warn!(
            "sync completed with {} source errors: {}",
            summary.errors.len(),
            summary.errors.join("; ")
        );
    }

    Ok(summary)
}

async fn run_sync_inner(state: &AppState) -> Result<SyncRunSummary, String> {
    let active_profile = state
        .store
        .get_active_profile()
        .map_err(|err| format!("failed to read active profile: {err}"))?
        .ok_or_else(|| "no active AWS profile set".to_string())?;

    let profile_name = active_profile.profile_name;
    let default_region = active_profile
        .default_region
        .unwrap_or_else(|| "us-east-1".to_string());

    let notification_regions = load_notification_regions(state, &profile_name, &default_region)
        .map_err(|err| format!("failed to load notification regions: {err}"))?;

    let mut summary = SyncRunSummary::default();
    let mut notifications_status = SourceCapabilityStatus::Available;
    let mut notifications_reason: Option<String> = None;

    for region in &notification_regions {
        let notifications_start =
            resolve_checkpoint_start(state, &profile_name, "notifications", region, 90)
                .map_err(|err| format!("failed to resolve notifications checkpoint: {err}"))?;
        let notifications_end = Utc::now();
        let output = notifications::fetch_notifications(
            &profile_name,
            region,
            notifications_start,
            notifications_end,
        )
        .await;
        apply_source_output(
            state,
            &profile_name,
            "notifications",
            region,
            output,
            &mut summary,
            Some((&mut notifications_status, &mut notifications_reason)),
        )
        .map_err(|err| format!("notifications sync failed: {err}"))?;
    }

    state
        .store
        .set_source_capability(
            &profile_name,
            MessageSource::Notifications,
            notifications_status,
            notifications_reason,
        )
        .map_err(|err| format!("failed to persist notifications capability: {err}"))?;

    let health_start = resolve_checkpoint_start(state, &profile_name, "health", HEALTH_REGION, 90)
        .map_err(|err| format!("failed to resolve health checkpoint: {err}"))?;
    let health_end = Utc::now();
    let health_output = health::fetch_health_events(&profile_name, health_start, health_end).await;
    let mut health_status = SourceCapabilityStatus::Available;
    let mut health_reason: Option<String> = None;
    apply_source_output(
        state,
        &profile_name,
        "health",
        HEALTH_REGION,
        health_output,
        &mut summary,
        Some((&mut health_status, &mut health_reason)),
    )
    .map_err(|err| format!("health sync failed: {err}"))?;

    state
        .store
        .set_source_capability(
            &profile_name,
            MessageSource::Health,
            health_status,
            health_reason,
        )
        .map_err(|err| format!("failed to persist health capability: {err}"))?;

    let support_start =
        resolve_checkpoint_start(state, &profile_name, "support", SUPPORT_REGION, 730)
            .map_err(|err| format!("failed to resolve support checkpoint: {err}"))?;
    let support_end = Utc::now();
    let support_output =
        support::fetch_support_communications(&profile_name, support_start, support_end).await;
    let mut support_status = SourceCapabilityStatus::Available;
    let mut support_reason: Option<String> = None;
    apply_source_output(
        state,
        &profile_name,
        "support",
        SUPPORT_REGION,
        support_output,
        &mut summary,
        Some((&mut support_status, &mut support_reason)),
    )
    .map_err(|err| format!("support sync failed: {err}"))?;

    state
        .store
        .set_source_capability(
            &profile_name,
            MessageSource::Support,
            support_status,
            support_reason,
        )
        .map_err(|err| format!("failed to persist support capability: {err}"))?;

    Ok(summary)
}

fn apply_source_output(
    state: &AppState,
    profile_name: &str,
    source: &str,
    region: &str,
    output: SourceSyncOutput,
    summary: &mut SyncRunSummary,
    status_target: Option<(&mut SourceCapabilityStatus, &mut Option<String>)>,
) -> Result<(), String> {
    let SourceSyncOutput {
        messages,
        checkpoint_ts,
        capability_status,
        capability_reason,
        errors,
    } = output;
    let has_errors = !errors.is_empty();

    let counts = state
        .store
        .upsert_messages(profile_name, &messages)
        .map_err(|err| format!("failed to persist source messages: {err}"))?;

    summary.inserted += counts.inserted;
    summary.updated += counts.updated;
    summary.skipped += counts.skipped;

    for error in errors {
        summary.errors.push(error);
    }

    if !has_errors {
        state
            .store
            .set_checkpoint(profile_name, source, region, &checkpoint_ts, None)
            .map_err(|err| format!("failed to persist checkpoint: {err}"))?;
    } else {
        tracing::warn!(
            "checkpoint not advanced for source={source} region={region} due to source errors"
        );
    }

    if let Some((status, reason)) = status_target {
        if source_status_priority(&capability_status) >= source_status_priority(status) {
            *status = capability_status;
            *reason = capability_reason;
        }
    }

    Ok(())
}

fn resolve_checkpoint_start(
    state: &AppState,
    profile_name: &str,
    source: &str,
    region: &str,
    initial_lookback_days: i64,
) -> Result<DateTime<Utc>, anyhow::Error> {
    let checkpoint = state.store.get_checkpoint(profile_name, source, region)?;

    if let Some(checkpoint) = checkpoint {
        if let Some(parsed) = parse_rfc3339(&checkpoint.checkpoint_ts) {
            return Ok(parsed - ChronoDuration::hours(24));
        }
    }

    Ok(Utc::now() - ChronoDuration::days(initial_lookback_days))
}

fn load_notification_regions(
    state: &AppState,
    profile_name: &str,
    default_region: &str,
) -> Result<Vec<String>, anyhow::Error> {
    let profile_key = format!("{NOTIFICATION_REGIONS_KEY_PREFIX}{profile_name}");
    if let Some(saved) = state.store.get_setting(&profile_key)? {
        let regions = parse_notification_regions(&saved);
        if !regions.is_empty() {
            return Ok(regions);
        }
    }

    if let Some(saved) = state.store.get_setting(NOTIFICATION_REGIONS_LEGACY_KEY)? {
        let regions = parse_notification_regions(&saved);
        if !regions.is_empty() {
            return Ok(regions);
        }
    }

    Ok(vec![default_region.to_string()])
}

fn parse_notification_regions(value: &str) -> Vec<String> {
    let mut normalized = Vec::new();
    for region in value.split(',') {
        let trimmed = region.trim().to_string();
        if trimmed.is_empty() || normalized.contains(&trimmed) {
            continue;
        }
        normalized.push(trimmed);
    }
    normalized
}

fn source_status_priority(status: &SourceCapabilityStatus) -> u8 {
    match status {
        SourceCapabilityStatus::Available => 0,
        SourceCapabilityStatus::Throttled => 1,
        SourceCapabilityStatus::Unauthorized => 2,
        SourceCapabilityStatus::UnavailablePlan => 3,
        SourceCapabilityStatus::Error => 4,
    }
}

pub fn spawn_background_sync(app: AppHandle, state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(15)).await;
        if let Err(err) = run_sync(&app, &state).await {
            tracing::warn!("initial background sync failed: {err}");
        }

        let mut interval = tokio::time::interval(Duration::from_secs(15 * 60));
        loop {
            interval.tick().await;
            if let Err(err) = run_sync(&app, &state).await {
                tracing::warn!("background sync failed: {err}");
            }
        }
    });
}
