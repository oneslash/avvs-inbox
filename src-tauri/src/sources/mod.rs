pub mod health;
pub mod notifications;
pub mod support;

use crate::models::{NewMessage, SourceCapabilityStatus};

#[derive(Debug, Clone)]
pub struct SourceSyncOutput {
    pub messages: Vec<NewMessage>,
    pub checkpoint_ts: String,
    pub capability_status: SourceCapabilityStatus,
    pub capability_reason: Option<String>,
    pub errors: Vec<String>,
}

impl SourceSyncOutput {
    pub fn success(messages: Vec<NewMessage>, checkpoint_ts: String) -> Self {
        Self {
            messages,
            checkpoint_ts,
            capability_status: SourceCapabilityStatus::Available,
            capability_reason: None,
            errors: Vec::new(),
        }
    }

    pub fn with_issue(
        checkpoint_ts: String,
        status: SourceCapabilityStatus,
        reason: Option<String>,
        error: Option<String>,
    ) -> Self {
        let mut errors = Vec::new();
        if let Some(err) = error {
            errors.push(err);
        }

        Self {
            messages: Vec::new(),
            checkpoint_ts,
            capability_status: status,
            capability_reason: reason,
            errors,
        }
    }
}

pub fn classify_aws_code(
    code: Option<&str>,
    fallback_text: &str,
) -> (SourceCapabilityStatus, Option<String>) {
    let code = code.unwrap_or_default().to_ascii_lowercase();
    let fallback = fallback_text.to_ascii_lowercase();

    if code.contains("subscriptionrequired") || fallback.contains("subscriptionrequired") {
        return (
            SourceCapabilityStatus::UnavailablePlan,
            Some("This API requires a Business or Enterprise AWS Support plan".to_string()),
        );
    }

    if code.contains("accessdenied")
        || code.contains("unauthorized")
        || code.contains("invalidclienttoken")
        || code.contains("unrecognizedclient")
        || fallback.contains("access denied")
    {
        return (
            SourceCapabilityStatus::Unauthorized,
            Some("Current profile is not authorized for this source".to_string()),
        );
    }

    if code.contains("throttling") || fallback.contains("throttl") {
        return (
            SourceCapabilityStatus::Throttled,
            Some("Requests are being throttled by AWS; retry later".to_string()),
        );
    }

    (
        SourceCapabilityStatus::Error,
        if code.is_empty() {
            Some("Unexpected source error".to_string())
        } else {
            Some(format!("AWS error code: {code}"))
        },
    )
}
