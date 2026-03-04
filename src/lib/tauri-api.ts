import { invoke } from "@tauri-apps/api/core";

import type {
  ActiveProfile,
  AwsProfile,
  LoginResult,
  MessagePage,
  MessageQuery,
  SourceCapability,
  SyncRunSummary,
  SyncStatus,
  UnifiedMessage,
} from "@/lib/types";

export function listAwsProfiles() {
  return invoke<AwsProfile[]>("list_aws_profiles");
}

export function loginSso(profileName: string) {
  return invoke<LoginResult>("login_sso", { profileName });
}

export function setActiveProfile(profileName: string) {
  return invoke<ActiveProfile>("set_active_profile", { profileName });
}

export function getActiveProfile() {
  return invoke<ActiveProfile | null>("get_active_profile");
}

export function getSourceCapabilities() {
  return invoke<SourceCapability[]>("get_source_capabilities");
}

export function syncNow() {
  return invoke<SyncRunSummary>("sync_now");
}

export function getSyncStatus() {
  return invoke<SyncStatus>("get_sync_status");
}

export function listMessages(query: MessageQuery) {
  return invoke<MessagePage>("list_messages", { query });
}

export function getMessage(id: string) {
  return invoke<UnifiedMessage>("get_message", { id });
}

export function setMessageRead(id: string, read: boolean) {
  return invoke<void>("set_message_read", { id, read });
}

export function setNotificationRegions(regions: string[]) {
  return invoke<void>("set_notification_regions", { regions });
}

export function getNotificationRegions() {
  return invoke<string[]>("get_notification_regions");
}
