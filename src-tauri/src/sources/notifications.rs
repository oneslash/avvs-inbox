use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use aws_sdk_notifications::Client;
use aws_smithy_types::date_time::Format;
use aws_smithy_types::DateTime;
use chrono::{DateTime as ChronoDateTime, Utc};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::sleep;

use crate::auth;
use crate::models::{MessageSource, NewMessage, SourceCapabilityStatus};
use crate::sources::{classify_aws_code, SourceSyncOutput};
use crate::utils::now_rfc3339;

const DETAIL_CONCURRENCY_LIMIT: usize = 8;

#[derive(Debug)]
struct NotificationEventEnvelope {
    arn: String,
    title: String,
    severity: String,
    category: String,
    service: Option<String>,
    region: Option<String>,
    created_at: String,
}

#[derive(Debug)]
struct NotificationDetail {
    body: String,
    console_url: Option<String>,
    source_id: Option<String>,
    payload_json: Option<String>,
}

pub async fn fetch_notifications(
    profile_name: &str,
    region: &str,
    start_time: ChronoDateTime<Utc>,
    end_time: ChronoDateTime<Utc>,
) -> SourceSyncOutput {
    let checkpoint = end_time.to_rfc3339();

    let sdk_config = auth::load_sdk_config(profile_name, region).await;
    let client = Client::new(&sdk_config);

    let mut messages = Vec::new();
    let mut next_token: Option<String> = None;

    loop {
        let mut attempts = 0_u8;
        let page = loop {
            let mut request = client
                .list_notification_events()
                .start_time(DateTime::from_secs(start_time.timestamp()))
                .end_time(DateTime::from_secs(end_time.timestamp()))
                .max_results(50);

            if let Some(token) = &next_token {
                request = request.next_token(token.clone());
            }

            match request.send().await {
                Ok(output) => break Ok(output),
                Err(err) => {
                    let code = err
                        .as_service_error()
                        .and_then(|service_err| service_err.meta().code());
                    let formatted = err.to_string();
                    let (status, reason) = classify_aws_code(code, &formatted);

                    if status == SourceCapabilityStatus::Throttled && attempts < 3 {
                        attempts += 1;
                        let delay_ms = 250_u64 * (1_u64 << attempts);
                        sleep(Duration::from_millis(delay_ms)).await;
                        continue;
                    }

                    return SourceSyncOutput::with_issue(
                        checkpoint,
                        status,
                        reason,
                        Some(format!("notifications list failed: {formatted}")),
                    );
                }
            }
        };

        let output = match page {
            Ok(value) => value,
            Err(err) => {
                return SourceSyncOutput::with_issue(
                    checkpoint,
                    SourceCapabilityStatus::Error,
                    Some("Failed to fetch notifications".to_string()),
                    Some(err),
                )
            }
        };

        let mut page_events = Vec::new();
        for event in output.notification_events() {
            let arn = event.arn().to_string();
            let created_at = smithy_to_rfc3339(event.creation_time());

            let summary = event.notification_event();
            let title = summary
                .and_then(|value| value.message_components())
                .map(|components| components.headline().to_string())
                .unwrap_or_else(|| "AWS Notification".to_string());

            let severity = summary
                .map(|value| value.notification_type().as_str().to_ascii_lowercase())
                .unwrap_or_else(|| "informational".to_string());

            let category = summary
                .and_then(|value| value.source_event_metadata())
                .map(|metadata| metadata.event_type().to_string())
                .unwrap_or_else(|| "notification".to_string());

            let service = summary
                .and_then(|value| value.source_event_metadata())
                .map(|metadata| metadata.source().to_string());

            let region = summary
                .and_then(|value| value.source_event_metadata())
                .and_then(|metadata| metadata.event_origin_region().map(str::to_string));

            page_events.push(NotificationEventEnvelope {
                arn,
                title,
                severity,
                category,
                service,
                region,
                created_at,
            });
        }

        let arns = page_events
            .iter()
            .map(|event| event.arn.clone())
            .collect::<Vec<_>>();
        let mut details_by_arn = fetch_notification_details(&client, &arns).await;

        for event in page_events {
            let detail = details_by_arn
                .remove(&event.arn)
                .unwrap_or_else(|| Err("detail lookup missing from batch response".to_string()));
            let (body, console_url, source_id, payload_json) = match detail {
                Ok(detail) => (
                    detail.body,
                    detail.console_url,
                    detail.source_id.unwrap_or_else(|| event.arn.clone()),
                    detail.payload_json,
                ),
                Err(err) => (
                    event.title.clone(),
                    None,
                    event.arn.clone(),
                    Some(serde_json::json!({ "arn": event.arn, "detail_error": err }).to_string()),
                ),
            };

            messages.push(NewMessage {
                dedupe_key: format!("notifications:{}", event.arn),
                source: MessageSource::Notifications,
                source_message_id: source_id,
                title: event.title,
                body,
                severity: event.severity,
                category: event.category,
                service: event.service,
                region: event.region,
                created_at: event.created_at.clone(),
                updated_at: event.created_at,
                console_url,
                payload_json,
            });
        }

        next_token = output.next_token().map(str::to_string);
        if next_token.is_none() {
            break;
        }
    }

    SourceSyncOutput::success(messages, checkpoint)
}

async fn fetch_notification_detail(
    client: &Client,
    arn: &str,
) -> Result<NotificationDetail, String> {
    let mut attempts = 0_u8;

    loop {
        let request = client.get_notification_event().arn(arn);
        match request.send().await {
            Ok(output) => {
                let content = output.content();
                let body = content
                    .and_then(|schema| schema.message_components())
                    .and_then(|components| {
                        components
                            .complete_description()
                            .map(str::to_string)
                            .or_else(|| components.paragraph_summary().map(str::to_string))
                            .or_else(|| components.headline().map(str::to_string))
                    })
                    .unwrap_or_else(|| "No additional description available".to_string());

                let source_id = content.map(|schema| schema.id().to_string());
                let console_url =
                    content.and_then(|schema| schema.source_event_detail_url().map(str::to_string));
                let payload_json = Some(
                    serde_json::json!({
                        "arn": output.arn(),
                        "notification_configuration_arn": output.notification_configuration_arn(),
                        "created_at": smithy_to_rfc3339(output.creation_time()),
                        "source_id": source_id,
                    })
                    .to_string(),
                );

                return Ok(NotificationDetail {
                    body,
                    console_url,
                    source_id,
                    payload_json,
                });
            }
            Err(err) => {
                let code = err
                    .as_service_error()
                    .and_then(|service_err| service_err.meta().code())
                    .unwrap_or_default()
                    .to_ascii_lowercase();

                if code.contains("throttling") && attempts < 2 {
                    attempts += 1;
                    sleep(Duration::from_millis(200_u64 * (1_u64 << attempts))).await;
                    continue;
                }

                return Err(err.to_string());
            }
        }
    }
}

async fn fetch_notification_details(
    client: &Client,
    arns: &[String],
) -> HashMap<String, Result<NotificationDetail, String>> {
    if arns.is_empty() {
        return HashMap::new();
    }

    let semaphore = Arc::new(Semaphore::new(DETAIL_CONCURRENCY_LIMIT));
    let mut join_set = JoinSet::new();
    for arn in arns {
        let arn = arn.clone();
        let client = client.clone();
        let semaphore = semaphore.clone();
        join_set.spawn(async move {
            let permit = semaphore.acquire_owned().await;
            let _permit = match permit {
                Ok(value) => value,
                Err(_) => {
                    return (
                        arn,
                        Err("notification detail concurrency gate unexpectedly closed".to_string()),
                    )
                }
            };

            let detail = fetch_notification_detail(&client, &arn).await;
            (arn, detail)
        });
    }

    let mut results = HashMap::with_capacity(arns.len());
    while let Some(task) = join_set.join_next().await {
        match task {
            Ok((arn, result)) => {
                results.insert(arn, result);
            }
            Err(err) => {
                tracing::warn!("notification detail fetch task failed to join: {err}");
            }
        }
    }

    results
}

fn smithy_to_rfc3339(value: &DateTime) -> String {
    value
        .fmt(Format::DateTime)
        .unwrap_or_else(|_| now_rfc3339())
}
