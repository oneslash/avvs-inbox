import { CheckCircle2, CloudLightning, ShieldAlert } from "lucide-react";

import type { MessageSource, SourceCapabilityStatus } from "@/lib/types";

export const SOURCE_LABELS: Record<MessageSource, string> = {
  notifications: "User Notifications",
  health: "AWS Health",
  support: "AWS Support",
};

export const SOURCE_ORDER: MessageSource[] = [
  "notifications",
  "health",
  "support",
];

export function capabilityVariant(
  status: SourceCapabilityStatus,
): "default" | "secondary" | "outline" | "destructive" {
  if (status === "available") {
    return "default";
  }
  if (status === "throttled") {
    return "secondary";
  }
  if (status === "unavailable_plan" || status === "unauthorized") {
    return "outline";
  }
  return "destructive";
}

export function severityVariant(
  severity: string,
): "default" | "secondary" | "outline" | "destructive" {
  const normalized = severity.toLowerCase();
  if (
    normalized.includes("critical") ||
    normalized.includes("high") ||
    normalized.includes("alert")
  ) {
    return "destructive";
  }
  if (normalized.includes("medium") || normalized.includes("warning")) {
    return "secondary";
  }
  if (
    normalized.includes("informational") ||
    normalized.includes("normal") ||
    normalized.includes("low") ||
    normalized.includes("info")
  ) {
    return "outline";
  }
  return "default";
}

export function sourceIcon(source: MessageSource) {
  switch (source) {
    case "health":
      return <ShieldAlert className="h-4 w-4" />;
    case "support":
      return <CloudLightning className="h-4 w-4" />;
    default:
      return <CheckCircle2 className="h-4 w-4" />;
  }
}

export function isTauriRuntime() {
  if (typeof window === "undefined") {
    return false;
  }

  const runtime = window as Window & {
    __TAURI_INTERNALS__?: unknown;
    __TAURI__?: unknown;
  };
  return Boolean(runtime.__TAURI_INTERNALS__ || runtime.__TAURI__);
}
