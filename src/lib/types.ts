export type AwsAuthType = "sso" | "static" | "assume_role";

export interface AwsProfile {
  name: string;
  auth_type: AwsAuthType;
  default_region?: string;
}

export interface ActiveProfile {
  profile_name: string;
  account_id: string;
  arn: string;
  default_region?: string;
  validated_at: string;
}

export interface LoginResult {
  profile_name: string;
  success: boolean;
  message: string;
  stdout?: string;
  stderr?: string;
}

export type MessageSource = "notifications" | "health" | "support";

export type SourceCapabilityStatus =
  | "available"
  | "unavailable_plan"
  | "unauthorized"
  | "throttled"
  | "error";

export interface SourceCapability {
  source: MessageSource;
  status: SourceCapabilityStatus;
  reason?: string;
  last_checked_at: string;
}

export interface UnifiedMessage {
  id: string;
  dedupe_key: string;
  source: MessageSource;
  source_message_id: string;
  title: string;
  body: string;
  severity: string;
  category: string;
  service?: string;
  region?: string;
  created_at: string;
  updated_at: string;
  is_read: boolean;
  console_url?: string;
}

export interface MessageQuery {
  sources?: string[];
  severities?: string[];
  regions?: string[];
  search?: string;
  from?: string;
  to?: string;
  unread_only?: boolean;
  page: number;
  page_size: number;
}

export interface MessagePage {
  items: UnifiedMessage[];
  total: number;
  page: number;
  page_size: number;
}

export interface SyncRunSummary {
  started_at: string;
  finished_at: string;
  inserted: number;
  updated: number;
  skipped: number;
  errors: string[];
}

export interface SyncStatus {
  is_running: boolean;
  last_started_at?: string;
  last_finished_at?: string;
  last_summary?: SyncRunSummary;
}
