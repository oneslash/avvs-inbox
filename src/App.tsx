import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  type CSSProperties,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  HashRouter,
  Navigate,
  Route,
  Routes,
  useNavigate,
} from "react-router-dom";
import {
  Command as CommandIcon,
  Loader2,
  RefreshCw,
  Settings,
  Inbox,
} from "lucide-react";

import { AppSidebar } from "@/components/app-sidebar";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
  CommandShortcut,
} from "@/components/ui/command";
import { Separator } from "@/components/ui/separator";
import {
  SidebarInset,
  SidebarProvider,
  SidebarTrigger,
} from "@/components/ui/sidebar";
import { getActiveProfile, getSyncStatus, syncNow } from "@/lib/tauri-api";
import type { SyncRunSummary } from "@/lib/types";
import { isTauriRuntime } from "@/lib/ui";
import { formatTimestamp } from "@/lib/utils";
import InboxPage from "@/pages/InboxPage";
import SettingsPage from "@/pages/SettingsPage";
import { toast } from "sonner";

const HAS_TAURI_RUNTIME = isTauriRuntime();
const HAS_MACOS =
  typeof navigator !== "undefined" &&
  /Mac|iPhone|iPad|iPod/.test(navigator.platform);
const HAS_OVERLAY_TRAFFIC_LIGHTS = HAS_TAURI_RUNTIME && HAS_MACOS;
const NON_DRAG_SELECTOR =
  '[data-tauri-no-drag],button,a,input,select,textarea,[role="button"],[contenteditable="true"]';

function App() {
  return (
    <HashRouter>
      <AppShell />
    </HashRouter>
  );
}

function AppShell() {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [commandOpen, setCommandOpen] = useState(false);

  const activeProfileQuery = useQuery({
    queryKey: ["active-profile"],
    queryFn: getActiveProfile,
    enabled: HAS_TAURI_RUNTIME,
    retry: 0,
  });

  const syncStatusQuery = useQuery({
    queryKey: ["sync-status"],
    queryFn: getSyncStatus,
    enabled: HAS_TAURI_RUNTIME && Boolean(activeProfileQuery.data),
    retry: 0,
    refetchInterval: 15_000,
  });

  const syncMutation = useMutation({
    mutationFn: syncNow,
    onSuccess: async (result) => {
      const baseMessage = `Sync complete: +${result.inserted} inserted, ${result.updated} updated, ${result.skipped} unchanged`;
      const message =
        result.errors.length === 0
          ? baseMessage
          : `${baseMessage}. ${result.errors.length} source error(s); review Source Status in Settings.`;
      setStatusMessage(message);
      await queryClient.invalidateQueries({ queryKey: ["messages"] });
      await queryClient.invalidateQueries({ queryKey: ["sync-status"] });
      await queryClient.invalidateQueries({ queryKey: ["source-capabilities"] });
    },
    onError: (error) => {
      const message = `Sync failed: ${String(error)}`;
      setStatusMessage(message);
    },
  });

  const runSync = useCallback(() => {
    if (!HAS_TAURI_RUNTIME || !activeProfileQuery.data || syncMutation.isPending) {
      return;
    }
    syncMutation.mutate();
  }, [activeProfileQuery.data, syncMutation]);

  const handleWindowDragStart = useCallback((event: ReactMouseEvent<HTMLElement>) => {
    if (!HAS_TAURI_RUNTIME || event.button !== 0) {
      return;
    }

    const target = event.target as HTMLElement | null;
    if (!target || target.closest(NON_DRAG_SELECTOR)) {
      return;
    }

    event.preventDefault();
    void getCurrentWindow().startDragging().catch(() => {
      // Ignore drag failures so normal clicks still work.
    });
  }, []);

  const syncStatusText = useMemo(() => {
    if (!activeProfileQuery.data) {
      return "No active profile";
    }
    if (syncStatusQuery.data?.is_running) {
      return "Background sync running";
    }
    if (
      syncStatusQuery.data?.last_finished_at &&
      (syncStatusQuery.data.last_summary?.errors.length ?? 0) > 0
    ) {
      return `Last sync ${formatTimestamp(syncStatusQuery.data.last_finished_at)} with ${syncStatusQuery.data.last_summary?.errors.length ?? 0} source error(s)`;
    }
    if (syncStatusQuery.data?.last_finished_at) {
      return `Last sync ${formatTimestamp(syncStatusQuery.data.last_finished_at)}`;
    }
    return "No sync has run yet";
  }, [activeProfileQuery.data, syncStatusQuery.data]);

  useEffect(() => {
    if (!statusMessage) {
      return;
    }

    if (/(fail|error|unavailable)/i.test(statusMessage)) {
      toast.error(statusMessage);
    } else {
      toast.message(statusMessage);
    }

    const timeout = setTimeout(() => setStatusMessage(null), 6000);
    return () => clearTimeout(timeout);
  }, [statusMessage]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const mod = event.metaKey || event.ctrlKey;
      if (!mod) {
        return;
      }

      const key = event.key.toLowerCase();
      if (key === "k") {
        event.preventDefault();
        setCommandOpen((open) => !open);
      } else if (key === "1") {
        event.preventDefault();
        navigate("/inbox");
      } else if (key === "2") {
        event.preventDefault();
        navigate("/settings");
      } else if (key === "r") {
        event.preventDefault();
        runSync();
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [navigate, runSync]);

  useEffect(() => {
    if (!HAS_TAURI_RUNTIME) {
      return;
    }

    let unlisten: UnlistenFn | undefined;
    let disposed = false;

    void listen<SyncRunSummary>("sync:updated", async () => {
      await queryClient.invalidateQueries({ queryKey: ["messages"] });
      await queryClient.invalidateQueries({ queryKey: ["sync-status"] });
      await queryClient.invalidateQueries({ queryKey: ["source-capabilities"] });
    })
      .then((listener) => {
        if (disposed) {
          void listener();
          return;
        }
        unlisten = listener;
      })
      .catch((error) => {
        const message = `Realtime sync events unavailable: ${String(error)}`;
        setStatusMessage(message);
      });

    return () => {
      disposed = true;
      if (unlisten) {
        void unlisten();
      }
    };
  }, [queryClient]);

  return (
    <SidebarProvider
      defaultOpen
      style={
        {
          "--sidebar-width": "15.5rem",
          "--sidebar-width-icon": "3.25rem",
        } as CSSProperties
      }
    >
      <AppSidebar
        onOpenCommandPalette={() => setCommandOpen(true)}
        onDragWindowStart={handleWindowDragStart}
      />
      <SidebarInset className="bg-background">
        <header
          data-tauri-drag-region
          onMouseDown={handleWindowDragStart}
          className={`flex h-11 shrink-0 select-none items-center gap-2 border-b border-border/80 bg-background/75 px-3 backdrop-blur supports-[backdrop-filter]:bg-background/60 ${
            HAS_OVERLAY_TRAFFIC_LIGHTS ? "md:peer-data-[state=collapsed]:pl-16" : ""
          }`}
        >
          <SidebarTrigger data-tauri-no-drag />
          <div className="ml-auto flex items-center gap-2">
            <Badge data-tauri-no-drag variant="outline" className="text-[11px]">
              {activeProfileQuery.data?.profile_name ?? "No profile"}
            </Badge>
            <Button
              data-tauri-no-drag
              size="sm"
              variant="ghost"
              onClick={() => setCommandOpen(true)}
            >
              <CommandIcon className="h-3.5 w-3.5" />
              Command
            </Button>
            <Button
              data-tauri-no-drag
              size="sm"
              onClick={runSync}
              disabled={!HAS_TAURI_RUNTIME || !activeProfileQuery.data || syncMutation.isPending}
            >
              {syncMutation.isPending ? (
                <>
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  Syncing...
                </>
              ) : (
                <>
                  <RefreshCw className="h-3.5 w-3.5" />
                  Sync Now
                </>
              )}
            </Button>
          </div>
        </header>

        <div
          data-tauri-drag-region
          onMouseDown={handleWindowDragStart}
          className="flex h-7 select-none items-center gap-2 border-b border-border/70 bg-background/60 px-3 text-[11px] text-muted-foreground"
        >
          <span>{syncStatusText}</span>
          {statusMessage ? (
            <>
              <Separator orientation="vertical" className="h-3" />
              <span className="text-foreground">{statusMessage}</span>
            </>
          ) : null}
          {!HAS_TAURI_RUNTIME ? (
            <>
              <Separator orientation="vertical" className="h-3" />
              <span className="text-amber-700">
                Web preview mode. Use{" "}
                <code className="rounded bg-amber-100 px-1">pnpm tauri dev</code>
              </span>
            </>
          ) : null}
        </div>

        <main className="min-h-0 flex-1 overflow-hidden bg-background p-2">
          {!HAS_TAURI_RUNTIME ? (
            <Alert className="mb-3 bg-amber-50/70 text-amber-900">
              <AlertDescription className="text-xs">
                Tauri APIs are disabled in web preview mode.
              </AlertDescription>
            </Alert>
          ) : null}
          <Routes>
            <Route path="/" element={<Navigate to="/inbox" replace />} />
            <Route path="/authorization" element={<Navigate to="/settings" replace />} />
            <Route path="/inbox" element={<InboxPage setStatusMessage={setStatusMessage} />} />
            <Route
              path="/settings"
              element={<SettingsPage setStatusMessage={setStatusMessage} />}
            />
            <Route path="*" element={<Navigate to="/inbox" replace />} />
          </Routes>
        </main>

        <CommandDialog open={commandOpen} onOpenChange={setCommandOpen}>
          <CommandInput placeholder="Type a command..." />
          <CommandList>
            <CommandEmpty>No results found.</CommandEmpty>
            <CommandGroup heading="Navigation">
              <CommandItem
                onSelect={() => {
                  navigate("/inbox");
                  setCommandOpen(false);
                }}
              >
                <Inbox className="h-4 w-4" />
                <span>Go to Inbox</span>
                <CommandShortcut>⌘1</CommandShortcut>
              </CommandItem>
              <CommandItem
                onSelect={() => {
                  navigate("/settings");
                  setCommandOpen(false);
                }}
              >
                <Settings className="h-4 w-4" />
                <span>Go to Settings</span>
                <CommandShortcut>⌘2</CommandShortcut>
              </CommandItem>
            </CommandGroup>
            <CommandSeparator />
            <CommandGroup heading="Actions">
              <CommandItem
                onSelect={() => {
                  runSync();
                  setCommandOpen(false);
                }}
              >
                <RefreshCw className="h-4 w-4" />
                <span>Sync now</span>
                <CommandShortcut>⌘R</CommandShortcut>
              </CommandItem>
            </CommandGroup>
          </CommandList>
        </CommandDialog>
      </SidebarInset>
    </SidebarProvider>
  );
}

export default App;
