use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AwsAuthType {
    Sso,
    Static,
    AssumeRole,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AwsProfile {
    pub name: String,
    pub auth_type: AwsAuthType,
    pub default_region: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveProfile {
    pub profile_name: String,
    pub account_id: String,
    pub arn: String,
    pub default_region: Option<String>,
    pub validated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginResult {
    pub profile_name: String,
    pub success: bool,
    pub message: String,
    pub stdout: Option<String>,
    pub stderr: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MessageSource {
    Notifications,
    Health,
    Support,
}

impl MessageSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            MessageSource::Notifications => "notifications",
            MessageSource::Health => "health",
            MessageSource::Support => "support",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceCapabilityStatus {
    Available,
    UnavailablePlan,
    Unauthorized,
    Throttled,
    Error,
}

impl SourceCapabilityStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            SourceCapabilityStatus::Available => "available",
            SourceCapabilityStatus::UnavailablePlan => "unavailable_plan",
            SourceCapabilityStatus::Unauthorized => "unauthorized",
            SourceCapabilityStatus::Throttled => "throttled",
            SourceCapabilityStatus::Error => "error",
        }
    }

    pub fn from_str(value: &str) -> Self {
        match value {
            "available" => Self::Available,
            "unavailable_plan" => Self::UnavailablePlan,
            "unauthorized" => Self::Unauthorized,
            "throttled" => Self::Throttled,
            _ => Self::Error,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceCapability {
    pub source: MessageSource,
    pub status: SourceCapabilityStatus,
    pub reason: Option<String>,
    pub last_checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnifiedMessage {
    pub id: String,
    pub dedupe_key: String,
    pub source: MessageSource,
    pub source_message_id: String,
    pub title: String,
    pub body: String,
    pub severity: String,
    pub category: String,
    pub service: Option<String>,
    pub region: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub is_read: bool,
    pub console_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewMessage {
    pub dedupe_key: String,
    pub source: MessageSource,
    pub source_message_id: String,
    pub title: String,
    pub body: String,
    pub severity: String,
    pub category: String,
    pub service: Option<String>,
    pub region: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub console_url: Option<String>,
    pub payload_json: Option<String>,
}

fn default_page() -> u32 {
    1
}

fn default_page_size() -> u32 {
    50
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageQuery {
    pub sources: Option<Vec<String>>,
    pub severities: Option<Vec<String>>,
    pub regions: Option<Vec<String>>,
    pub search: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub unread_only: Option<bool>,
    #[serde(default = "default_page")]
    pub page: u32,
    #[serde(default = "default_page_size")]
    pub page_size: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessagePage {
    pub items: Vec<UnifiedMessage>,
    pub total: u64,
    pub page: u32,
    pub page_size: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncRunSummary {
    pub started_at: String,
    pub finished_at: String,
    pub inserted: u64,
    pub updated: u64,
    pub skipped: u64,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncStatus {
    pub is_running: bool,
    pub last_started_at: Option<String>,
    pub last_finished_at: Option<String>,
    pub last_summary: Option<SyncRunSummary>,
}

#[derive(Debug, Clone)]
pub struct UpsertCounts {
    pub inserted: u64,
    pub updated: u64,
    pub skipped: u64,
}

#[derive(Debug, Clone)]
pub struct Checkpoint {
    pub checkpoint_ts: String,
}
