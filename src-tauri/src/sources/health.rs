use std::collections::HashMap;
use std::time::Duration;

use aws_sdk_health::types::{DateTimeRange, EventFilter};
use aws_sdk_health::Client;
use aws_smithy_types::date_time::Format;
use aws_smithy_types::DateTime;
use chrono::{DateTime as ChronoDateTime, Utc};
use tokio::time::sleep;

use crate::auth;
use crate::models::{MessageSource, NewMessage, SourceCapabilityStatus};
use crate::sources::{classify_aws_code, SourceSyncOutput};
use crate::utils::now_rfc3339;

const HEALTH_REGION: &str = "us-east-1";

pub async fn fetch_health_events(
    profile_name: &str,
    start_time: ChronoDateTime<Utc>,
    end_time: ChronoDateTime<Utc>,
) -> SourceSyncOutput {
    let checkpoint = end_time.to_rfc3339();

    let sdk_config = auth::load_sdk_config(profile_name, HEALTH_REGION).await;
    let client = Client::new(&sdk_config);

    let mut messages = Vec::new();
    let mut next_token: Option<String> = None;

    loop {
        let time_range = DateTimeRange::builder()
            .from(DateTime::from_secs(start_time.timestamp()))
            .to(DateTime::from_secs(end_time.timestamp()))
            .build();

        let filter = EventFilter::builder().start_times(time_range).build();

        let mut request = client.describe_events().filter(filter).max_results(100);
        if let Some(token) = &next_token {
            request = request.next_token(token.clone());
        }

        let output = match request.send().await {
            Ok(value) => value,
            Err(err) => {
                let code = err
                    .as_service_error()
                    .and_then(|service_err| service_err.meta().code());
                let formatted = err.to_string();
                let (status, reason) = classify_aws_code(code, &formatted);

                if status == SourceCapabilityStatus::Throttled {
                    sleep(Duration::from_millis(600)).await;
                }

                return SourceSyncOutput::with_issue(
                    checkpoint,
                    status,
                    reason,
                    Some(format!("health describe_events failed: {formatted}")),
                );
            }
        };

        let page_events = output.events().to_vec();
        let details = fetch_health_event_details(&client, &page_events).await;

        for event in page_events {
            let arn = event.arn().unwrap_or_default().to_string();
            if arn.is_empty() {
                continue;
            }

            let title = format!(
                "{} {}",
                event.service().unwrap_or("AWS"),
                event.event_type_code().unwrap_or("Health Event")
            )
            .trim()
            .to_string();

            let body = details
                .get(&arn)
                .cloned()
                .unwrap_or_else(|| "No detailed description available".to_string());

            let actionability = event
                .actionability()
                .map(|value| value.as_str())
                .unwrap_or("INFORMATIONAL");
            let severity = match actionability {
                "ACTION_REQUIRED" => "high",
                "ACTION_MAY_BE_REQUIRED" => "medium",
                _ => "informational",
            }
            .to_string();

            let category = event
                .event_type_category()
                .map(|category| category.as_str().to_ascii_lowercase())
                .unwrap_or_else(|| "health".to_string());

            let created_at = event
                .start_time()
                .map(smithy_to_rfc3339)
                .unwrap_or_else(now_rfc3339);

            let updated_at = event
                .last_updated_time()
                .map(smithy_to_rfc3339)
                .unwrap_or_else(|| created_at.clone());

            messages.push(NewMessage {
                dedupe_key: format!("health:{arn}"),
                source: MessageSource::Health,
                source_message_id: arn.clone(),
                title,
                body,
                severity,
                category,
                service: event.service().map(str::to_string),
                region: event.region().map(str::to_string),
                created_at,
                updated_at,
                console_url: Some(
                    "https://health.aws.amazon.com/health/home#/event-log".to_string(),
                ),
                payload_json: Some(
                    serde_json::json!({
                        "arn": arn,
                        "service": event.service(),
                        "event_type_code": event.event_type_code(),
                        "status_code": event.status_code().map(|status| status.as_str()),
                        "region": event.region(),
                    })
                    .to_string(),
                ),
            });
        }

        next_token = output.next_token().map(str::to_string);
        if next_token.is_none() {
            break;
        }
    }

    SourceSyncOutput::success(messages, checkpoint)
}

async fn fetch_health_event_details(
    client: &Client,
    events: &[aws_sdk_health::types::Event],
) -> HashMap<String, String> {
    let mut descriptions = HashMap::new();
    let mut arns = events
        .iter()
        .filter_map(|event| event.arn().map(str::to_string))
        .collect::<Vec<_>>();

    if arns.is_empty() {
        return descriptions;
    }

    while !arns.is_empty() {
        let chunk = arns.drain(..arns.len().min(10)).collect::<Vec<_>>();
        let mut attempts = 0_u8;

        loop {
            let request = client
                .describe_event_details()
                .set_event_arns(Some(chunk.clone()));
            match request.send().await {
                Ok(output) => {
                    for detail in output.successful_set() {
                        let event = detail.event();
                        let arn = event.and_then(|value| value.arn()).unwrap_or_default();
                        if arn.is_empty() {
                            continue;
                        }

                        if let Some(description) = detail
                            .event_description()
                            .and_then(|text| text.latest_description().map(str::to_string))
                        {
                            descriptions.insert(arn.to_string(), description);
                        }
                    }
                    break;
                }
                Err(err) => {
                    let code = err
                        .as_service_error()
                        .and_then(|service_err| service_err.meta().code())
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if code.contains("throttling") && attempts < 2 {
                        attempts += 1;
                        sleep(Duration::from_millis(350_u64 * (1_u64 << attempts))).await;
                        continue;
                    }
                    break;
                }
            }
        }
    }

    descriptions
}

fn smithy_to_rfc3339(value: &DateTime) -> String {
    value
        .fmt(Format::DateTime)
        .unwrap_or_else(|_| now_rfc3339())
}
