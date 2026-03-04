import { useEffect, useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import {
  getActiveProfile,
  getNotificationRegions,
  getSourceCapabilities,
  listAwsProfiles,
  loginSso,
  setActiveProfile,
  setNotificationRegions,
} from "@/lib/tauri-api";
import type { SourceCapability } from "@/lib/types";
import {
  SOURCE_LABELS,
  SOURCE_ORDER,
  capabilityVariant,
  isTauriRuntime,
  sourceIcon,
} from "@/lib/ui";
import { formatTimestamp } from "@/lib/utils";

interface SettingsPageProps {
  setStatusMessage: (message: string) => void;
}

const HAS_TAURI_RUNTIME = isTauriRuntime();

export default function SettingsPage({ setStatusMessage }: SettingsPageProps) {
  const queryClient = useQueryClient();
  const [regionInput, setRegionInput] = useState("");
  const [selectedProfile, setSelectedProfile] = useState("");

  const activeProfileQuery = useQuery({
    queryKey: ["active-profile"],
    queryFn: getActiveProfile,
    enabled: HAS_TAURI_RUNTIME,
    retry: 0,
  });

  const profilesQuery = useQuery({
    queryKey: ["profiles"],
    queryFn: listAwsProfiles,
    enabled: HAS_TAURI_RUNTIME,
    retry: 0,
    refetchInterval: 60_000,
  });

  const notificationRegionsQuery = useQuery({
    queryKey: ["notification-regions"],
    queryFn: getNotificationRegions,
    enabled: HAS_TAURI_RUNTIME && Boolean(activeProfileQuery.data),
    retry: 0,
  });

  const capabilitiesQuery = useQuery({
    queryKey: ["source-capabilities"],
    queryFn: getSourceCapabilities,
    enabled: HAS_TAURI_RUNTIME && Boolean(activeProfileQuery.data),
    retry: 0,
  });

  const activateProfileMutation = useMutation({
    mutationFn: setActiveProfile,
    onSuccess: async (profile) => {
      setStatusMessage(`Active profile set to ${profile.profile_name}`);
      await queryClient.invalidateQueries({ queryKey: ["active-profile"] });
      await queryClient.invalidateQueries({ queryKey: ["source-capabilities"] });
      await queryClient.invalidateQueries({ queryKey: ["sync-status"] });
      await queryClient.invalidateQueries({ queryKey: ["messages"] });
      await queryClient.invalidateQueries({ queryKey: ["notification-regions"] });
    },
    onError: (error) => setStatusMessage(String(error)),
  });

  const loginMutation = useMutation({
    mutationFn: loginSso,
    onSuccess: (result) => setStatusMessage(result.message),
    onError: (error) => setStatusMessage(`SSO login failed: ${String(error)}`),
  });

  const saveRegionsMutation = useMutation({
    mutationFn: (value: string) => {
      const regions = value
        .split(",")
        .map((region) => region.trim())
        .filter((region) => region.length > 0);
      return setNotificationRegions(regions);
    },
    onSuccess: async () => {
      setStatusMessage("Notification regions updated");
      await queryClient.invalidateQueries({ queryKey: ["notification-regions"] });
      await queryClient.invalidateQueries({ queryKey: ["messages"] });
    },
    onError: (error) => setStatusMessage(`Failed to save regions: ${String(error)}`),
  });

  const capabilities: SourceCapability[] = useMemo(() => {
    if (!activeProfileQuery.data) {
      return [];
    }

    const records = capabilitiesQuery.data ?? [];
    return SOURCE_ORDER.map((source) => {
      const found = records.find((item) => item.source === source);
      if (found) {
        return found;
      }

      return {
        source,
        status: "error",
        reason: "No status reported yet",
        last_checked_at: "",
      };
    });
  }, [activeProfileQuery.data, capabilitiesQuery.data]);

  useEffect(() => {
    const configured = notificationRegionsQuery.data;
    if (configured && configured.length > 0) {
      setRegionInput(configured.join(","));
      return;
    }

    if (activeProfileQuery.data?.default_region) {
      setRegionInput(activeProfileQuery.data.default_region);
    }
  }, [activeProfileQuery.data?.default_region, notificationRegionsQuery.data]);

  useEffect(() => {
    if (activeProfileQuery.data?.profile_name) {
      setSelectedProfile(activeProfileQuery.data.profile_name);
    }
  }, [activeProfileQuery.data?.profile_name]);

  return (
    <div className="grid h-full content-start gap-3 xl:grid-cols-[minmax(380px,680px)_minmax(280px,1fr)]">
      <Card className="h-fit">
        <CardHeader>
          <CardTitle>Settings</CardTitle>
          <CardDescription>
            Authorization and notification region coverage.
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-3">
          <div className="rounded-md border bg-muted/40 p-3 text-xs">
            <div className="font-medium text-foreground">Authorization</div>
            <p className="mt-1 text-muted-foreground">
              Select an AWS profile and validate identity with STS.
            </p>
            <Select
              value={selectedProfile || undefined}
              onValueChange={setSelectedProfile}
              disabled={!HAS_TAURI_RUNTIME}
            >
              <SelectTrigger className="mt-2">
                <SelectValue placeholder="Select profile" />
              </SelectTrigger>
              <SelectContent>
                {profilesQuery.data?.map((profile) => (
                  <SelectItem key={profile.name} value={profile.name}>
                    {profile.name} ({profile.auth_type})
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>

            <div className="mt-2 grid grid-cols-2 gap-2">
              <Button
                size="sm"
                variant="outline"
                onClick={() => {
                  if (selectedProfile) {
                    loginMutation.mutate(selectedProfile);
                  }
                }}
                disabled={!HAS_TAURI_RUNTIME || !selectedProfile || loginMutation.isPending}
              >
                {loginMutation.isPending ? "Signing in..." : "SSO Login"}
              </Button>
              <Button
                size="sm"
                onClick={() => {
                  if (selectedProfile) {
                    activateProfileMutation.mutate(selectedProfile);
                  }
                }}
                disabled={
                  !HAS_TAURI_RUNTIME ||
                  !selectedProfile ||
                  activateProfileMutation.isPending
                }
              >
                {activateProfileMutation.isPending ? "Validating..." : "Set Active"}
              </Button>
            </div>

            {profilesQuery.isError ? (
              <Alert variant="destructive" className="mt-2">
                <AlertTitle>Could not read profiles</AlertTitle>
                <AlertDescription>
                  Verify AWS CLI profiles are configured on this machine.
                </AlertDescription>
              </Alert>
            ) : null}
          </div>

          <div className="rounded-md border bg-muted/40 p-3 text-xs">
            <div className="font-medium text-foreground">Notifications Regions</div>
            <p className="mt-1 text-muted-foreground">
              Comma-separated AWS regions used for User Notifications polling.
            </p>
            <Input
              className="mt-2"
              value={regionInput}
              onChange={(event) => setRegionInput(event.target.value)}
              disabled={!HAS_TAURI_RUNTIME || !activeProfileQuery.data}
              placeholder="us-east-1,eu-west-1"
            />
            <Button
              className="mt-2"
              size="sm"
              variant="outline"
              onClick={() => saveRegionsMutation.mutate(regionInput)}
              disabled={
                !HAS_TAURI_RUNTIME ||
                !activeProfileQuery.data ||
                saveRegionsMutation.isPending
              }
            >
              Save Regions
            </Button>
          </div>

          <div className="rounded-md border bg-muted/40 p-3 text-xs">
            <div className="font-medium text-foreground">Background Sync</div>
            <p className="mt-1 text-muted-foreground">
              Interval is fixed to every 15 minutes while the app is open.
            </p>
          </div>

          {activeProfileQuery.data ? (
            <div className="rounded-md border p-3 text-xs">
              <div className="font-medium text-foreground">Active profile</div>
              <div className="mt-1 text-muted-foreground">
                {activeProfileQuery.data.profile_name} ({activeProfileQuery.data.account_id})
              </div>
              <div className="mt-1 text-muted-foreground">
                Last validated {formatTimestamp(activeProfileQuery.data.validated_at)}
              </div>
            </div>
          ) : (
            <Alert className="border-dashed">
              <AlertTitle>No active profile</AlertTitle>
              <AlertDescription>
                Choose a profile in Authorization, sign in if needed, then set it active.
              </AlertDescription>
            </Alert>
          )}
        </CardContent>
      </Card>

      <Card className="h-fit">
        <CardHeader>
          <CardTitle>Source Status</CardTitle>
          <CardDescription>
            Latest capability status persisted for each source.
          </CardDescription>
        </CardHeader>
        <CardContent>
          {capabilities.length === 0 ? (
            <Alert className="border-dashed">
              <AlertTitle>No source status yet</AlertTitle>
              <AlertDescription>
                Run sync once to persist per-source capability information.
              </AlertDescription>
            </Alert>
          ) : (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Source</TableHead>
                  <TableHead>Status</TableHead>
                  <TableHead>Checked</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {capabilities.map((capability) => (
                  <TableRow key={capability.source}>
                    <TableCell>
                      <div className="flex items-center gap-2 text-[13px] font-medium">
                        {sourceIcon(capability.source)}
                        {SOURCE_LABELS[capability.source]}
                      </div>
                      {capability.reason ? (
                        <p className="mt-1 text-[11px] text-muted-foreground">
                          {capability.reason}
                        </p>
                      ) : null}
                    </TableCell>
                    <TableCell>
                      <Badge variant={capabilityVariant(capability.status)}>
                        {capability.status}
                      </Badge>
                    </TableCell>
                    <TableCell className="text-xs text-muted-foreground">
                      {capability.last_checked_at
                        ? formatTimestamp(capability.last_checked_at)
                        : "-"}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </CardContent>
      </Card>
    </div>
  );
}
