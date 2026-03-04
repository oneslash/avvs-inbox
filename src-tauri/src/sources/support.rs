use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use aws_sdk_support::Client;
use chrono::{DateTime as ChronoDateTime, Utc};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::sleep;

use crate::auth;
use crate::models::{MessageSource, NewMessage, SourceCapabilityStatus};
use crate::sources::{classify_aws_code, SourceSyncOutput};
use crate::utils::parse_aws_time_or_now;

const SUPPORT_REGION: &str = "us-east-1";
const CASE_COMMUNICATION_CONCURRENCY_LIMIT: usize = 6;
const SUPPORT_THROTTLE_MAX_RETRIES: u8 = 3;

#[derive(Debug, Clone)]
struct CommunicationFetchError {
    status: SourceCapabilityStatus,
    reason: Option<String>,
    message: String,
}

#[derive(Debug, Clone)]
struct CaseEnvelope {
    case_id: String,
    display_id: String,
    subject: String,
    status: String,
    severity: String,
    category: String,
    service: Option<String>,
    created_at: String,
    console_url: Option<String>,
}

pub async fn fetch_support_communications(
    profile_name: &str,
    start_time: ChronoDateTime<Utc>,
    end_time: ChronoDateTime<Utc>,
) -> SourceSyncOutput {
    let checkpoint = end_time.to_rfc3339();

    let sdk_config = auth::load_sdk_config(profile_name, SUPPORT_REGION).await;
    let client = Client::new(&sdk_config);

    let mut messages = Vec::new();
    let mut errors = Vec::new();
    let mut capability_status = SourceCapabilityStatus::Available;
    let mut capability_reason: Option<String> = None;
    let mut next_token: Option<String> = None;

    loop {
        let mut request = client
            .describe_cases()
            .after_time(start_time.to_rfc3339())
            .before_time(end_time.to_rfc3339())
            .include_resolved_cases(true)
            .include_communications(false)
            .max_results(100);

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

                return SourceSyncOutput::with_issue(
                    checkpoint,
                    status,
                    reason,
                    Some(format!("support describe_cases failed: {formatted}")),
                );
            }
        };

        let mut cases = Vec::new();
        for case in output.cases() {
            let case_id = case.case_id().unwrap_or_default().to_string();
            if case_id.is_empty() {
                continue;
            }

            let display_id = case.display_id().unwrap_or("unknown").to_string();
            let subject = case.subject().unwrap_or("Support case update");
            let console_url = Some(format!(
                "https://console.aws.amazon.com/support/home#/case/?displayId={display_id}"
            ));
            let case_created_at = parse_aws_time_or_now(case.time_created());

            cases.push(CaseEnvelope {
                case_id,
                display_id,
                subject: subject.to_string(),
                status: case.status().unwrap_or("unknown").to_string(),
                severity: case
                    .severity_code()
                    .unwrap_or("normal")
                    .to_ascii_lowercase(),
                category: case.category_code().unwrap_or("support_case").to_string(),
                service: case.service_code().map(str::to_string),
                created_at: case_created_at,
                console_url,
            });
        }

        let mut communications_by_case =
            fetch_case_communications_batch(&client, &cases, start_time, end_time).await;

        for case in cases {
            let title = format!("Support case {}: {}", case.display_id, case.subject);
            let communications = match communications_by_case.remove(&case.case_id) {
                Some(Ok(items)) => items,
                Some(Err(err)) => {
                    errors.push(format!(
                        "support communications failed for {}: {}",
                        case.case_id, err.message
                    ));
                    if source_status_priority(&err.status)
                        >= source_status_priority(&capability_status)
                    {
                        capability_status = err.status;
                        capability_reason = err.reason;
                    }
                    Vec::new()
                }
                None => {
                    errors.push(format!(
                        "support communications missing for {}: result not returned",
                        case.case_id
                    ));
                    if source_status_priority(&SourceCapabilityStatus::Error)
                        >= source_status_priority(&capability_status)
                    {
                        capability_status = SourceCapabilityStatus::Error;
                        capability_reason =
                            Some("Failed to fetch one or more support communications".to_string());
                    }
                    Vec::new()
                }
            };

            if communications.is_empty() {
                messages.push(NewMessage {
                    dedupe_key: format!("support:{}:case", case.case_id),
                    source: MessageSource::Support,
                    source_message_id: case.case_id.clone(),
                    title: title.clone(),
                    body: format!(
                        "Case status: {}\nNo communication bodies were returned by AWS Support for this time range.",
                        case.status
                    ),
                    severity: case.severity.clone(),
                    category: case.category.clone(),
                    service: case.service.clone(),
                    region: Some(SUPPORT_REGION.to_string()),
                    created_at: case.created_at.clone(),
                    updated_at: case.created_at.clone(),
                    console_url: case.console_url.clone(),
                    payload_json: Some(
                        serde_json::json!({
                            "case_id": case.case_id.clone(),
                            "display_id": case.display_id.clone(),
                            "status": case.status.clone(),
                            "service_code": case.service.clone(),
                            "severity_code": case.severity.clone(),
                            "subject": case.subject.clone(),
                        })
                        .to_string(),
                    ),
                });
                continue;
            }

            for (index, communication) in communications.iter().enumerate() {
                let created_at = parse_aws_time_or_now(communication.time_created());
                let source_message_id = format!(
                    "{}:{}:{}",
                    case.case_id,
                    communication.time_created().unwrap_or("unknown"),
                    index
                );

                messages.push(NewMessage {
                    dedupe_key: format!("support:{source_message_id}"),
                    source: MessageSource::Support,
                    source_message_id,
                    title: title.clone(),
                    body: communication
                        .body()
                        .map(str::to_string)
                        .unwrap_or_else(|| "No communication body provided".to_string()),
                    severity: case.severity.clone(),
                    category: case.category.clone(),
                    service: case.service.clone(),
                    region: Some(SUPPORT_REGION.to_string()),
                    created_at: created_at.clone(),
                    updated_at: created_at,
                    console_url: case.console_url.clone(),
                    payload_json: Some(
                        serde_json::json!({
                            "case_id": case.case_id.clone(),
                            "display_id": case.display_id.clone(),
                            "communication_submitted_by": communication.submitted_by(),
                            "communication_time_created": communication.time_created(),
                        })
                        .to_string(),
                    ),
                });
            }
        }

        next_token = output.next_token().map(str::to_string);
        if next_token.is_none() {
            break;
        }
    }

    let mut output = SourceSyncOutput::success(messages, checkpoint);
    if !errors.is_empty() {
        if capability_status == SourceCapabilityStatus::Available {
            capability_status = SourceCapabilityStatus::Error;
            if capability_reason.is_none() {
                capability_reason =
                    Some("Failed to fetch one or more support communications".to_string());
            }
        }
        output.errors = errors;
        output.capability_status = capability_status;
        output.capability_reason = capability_reason;
    }
    output
}

async fn fetch_case_communications_batch(
    client: &Client,
    cases: &[CaseEnvelope],
    start_time: ChronoDateTime<Utc>,
    end_time: ChronoDateTime<Utc>,
) -> HashMap<String, Result<Vec<aws_sdk_support::types::Communication>, CommunicationFetchError>> {
    if cases.is_empty() {
        return HashMap::new();
    }

    let semaphore = Arc::new(Semaphore::new(CASE_COMMUNICATION_CONCURRENCY_LIMIT));
    let mut join_set = JoinSet::new();

    for case in cases {
        let case_id = case.case_id.clone();
        let client = client.clone();
        let semaphore = semaphore.clone();
        join_set.spawn(async move {
            let permit = semaphore.acquire_owned().await;
            let _permit = match permit {
                Ok(value) => value,
                Err(_) => {
                    return (
                        case_id,
                        Err(CommunicationFetchError {
                            status: SourceCapabilityStatus::Error,
                            reason: Some(
                                "Support communications concurrency gate unexpectedly closed"
                                    .to_string(),
                            ),
                            message: "support communications concurrency gate unexpectedly closed"
                                .to_string(),
                        }),
                    )
                }
            };

            let result = fetch_case_communications(&client, &case_id, start_time, end_time).await;
            (case_id, result)
        });
    }

    let mut results = HashMap::with_capacity(cases.len());
    while let Some(task) = join_set.join_next().await {
        match task {
            Ok((case_id, result)) => {
                results.insert(case_id, result);
            }
            Err(err) => {
                tracing::warn!("support communication fetch task failed to join: {err}");
            }
        }
    }

    results
}

async fn fetch_case_communications(
    client: &Client,
    case_id: &str,
    start_time: ChronoDateTime<Utc>,
    end_time: ChronoDateTime<Utc>,
) -> Result<Vec<aws_sdk_support::types::Communication>, CommunicationFetchError> {
    let mut communications = Vec::new();
    let mut next_token: Option<String> = None;

    loop {
        let mut attempts = 0_u8;
        let output = loop {
            let mut request = client
                .describe_communications()
                .case_id(case_id)
                .after_time(start_time.to_rfc3339())
                .before_time(end_time.to_rfc3339())
                .max_results(100);

            if let Some(token) = &next_token {
                request = request.next_token(token.clone());
            }

            match request.send().await {
                Ok(value) => break Ok(value),
                Err(err) => {
                    let formatted = err.to_string();
                    let code = err
                        .as_service_error()
                        .and_then(|service_err| service_err.meta().code())
                        .map(str::to_string);
                    let (status, reason) = classify_aws_code(code.as_deref(), &formatted);

                    if status == SourceCapabilityStatus::Throttled
                        && attempts < SUPPORT_THROTTLE_MAX_RETRIES
                    {
                        attempts += 1;
                        let delay_ms = 300_u64 * (1_u64 << attempts);
                        sleep(Duration::from_millis(delay_ms)).await;
                        continue;
                    }

                    break Err(CommunicationFetchError {
                        status,
                        reason,
                        message: formatted,
                    });
                }
            }
        }?;

        communications.extend(output.communications().iter().cloned());
        next_token = output.next_token().map(str::to_string);
        if next_token.is_none() {
            break;
        }
    }

    Ok(communications)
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
