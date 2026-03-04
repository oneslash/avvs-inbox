import { useEffect, useMemo, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  keepPreviousData,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { ArrowRight, ExternalLink, Inbox, Loader2, Search } from "lucide-react";
import { Link } from "react-router-dom";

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
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Separator } from "@/components/ui/separator";
import { Skeleton } from "@/components/ui/skeleton";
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
  getMessage,
  getNotificationRegions,
  listMessages,
  setMessageRead,
} from "@/lib/tauri-api";
import type { MessagePage, MessageQuery, UnifiedMessage } from "@/lib/types";
import { isTauriRuntime, severityVariant, SOURCE_LABELS, sourceIcon } from "@/lib/ui";
import { cn, formatTimestamp, shorten } from "@/lib/utils";

interface InboxPageProps {
  setStatusMessage: (message: string) => void;
}

function findDefaultMessageId(messages: UnifiedMessage[]): string | null {
  if (messages.length === 0) {
    return null;
  }

  const firstUnread = messages.find((message) => !message.is_read);
  return (firstUnread ?? messages[0]).id;
}

const HAS_TAURI_RUNTIME = isTauriRuntime();

export default function InboxPage({ setStatusMessage }: InboxPageProps) {
  const queryClient = useQueryClient();

  const [selectedMessageId, setSelectedMessageId] = useState<string | null>(null);
  const [sourceFilter, setSourceFilter] = useState("all");
  const [severityFilter, setSeverityFilter] = useState("all");
  const [regionFilter, setRegionFilter] = useState("all");
  const [fromDate, setFromDate] = useState("");
  const [toDate, setToDate] = useState("");
  const [unreadOnly, setUnreadOnly] = useState(false);
  const [searchText, setSearchText] = useState("");
  const [page, setPage] = useState(1);

  const activeProfileQuery = useQuery({
    queryKey: ["active-profile"],
    queryFn: getActiveProfile,
    enabled: HAS_TAURI_RUNTIME,
    retry: 0,
  });

  const notificationRegionsQuery = useQuery({
    queryKey: ["notification-regions"],
    queryFn: getNotificationRegions,
    enabled: HAS_TAURI_RUNTIME && Boolean(activeProfileQuery.data),
    retry: 0,
  });

  const messageQuery: MessageQuery = useMemo(() => {
    const normalizedSearch = searchText.trim();
    const query: MessageQuery = {
      page,
      page_size: 30,
      unread_only: unreadOnly,
    };

    if (sourceFilter !== "all") {
      query.sources = [sourceFilter];
    }
    if (severityFilter !== "all") {
      query.severities = [severityFilter];
    }
    if (regionFilter !== "all") {
      query.regions = [regionFilter];
    }
    if (fromDate) {
      query.from = `${fromDate}T00:00:00Z`;
    }
    if (toDate) {
      query.to = `${toDate}T23:59:59Z`;
    }
    if (normalizedSearch) {
      query.search = normalizedSearch;
    }

    return query;
  }, [
    fromDate,
    page,
    regionFilter,
    searchText,
    severityFilter,
    sourceFilter,
    toDate,
    unreadOnly,
  ]);

  const messagesQuery = useQuery({
    queryKey: ["messages", messageQuery],
    queryFn: () => listMessages(messageQuery),
    enabled: HAS_TAURI_RUNTIME && Boolean(activeProfileQuery.data),
    retry: 0,
    placeholderData: keepPreviousData,
  });

  const detailQuery = useQuery({
    queryKey: ["message", selectedMessageId],
    queryFn: () => getMessage(selectedMessageId as string),
    enabled: HAS_TAURI_RUNTIME && Boolean(selectedMessageId),
    retry: 0,
  });

  const setReadMutation = useMutation({
    mutationFn: ({ id, read }: { id: string; read: boolean }) =>
      setMessageRead(id, read),
    onMutate: async ({ id, read }) => {
      const previousMessages = queryClient.getQueryData<MessagePage>([
        "messages",
        messageQuery,
      ]);
      const previousDetail = queryClient.getQueryData<UnifiedMessage>([
        "message",
        id,
      ]);

      if (previousMessages) {
        queryClient.setQueryData<MessagePage>(["messages", messageQuery], {
          ...previousMessages,
          items: previousMessages.items.map((message) =>
            message.id === id ? { ...message, is_read: read } : message,
          ),
        });
      }

      if (previousDetail) {
        queryClient.setQueryData<UnifiedMessage>(["message", id], {
          ...previousDetail,
          is_read: read,
        });
      }

      return { previousMessages, previousDetail, messageId: id };
    },
    onSuccess: async (_result, variables) => {
      await queryClient.invalidateQueries({ queryKey: ["messages"] });
      await queryClient.invalidateQueries({ queryKey: ["message", variables.id] });
    },
    onError: (error, _variables, context) => {
      if (context?.previousMessages) {
        queryClient.setQueryData(
          ["messages", messageQuery],
          context.previousMessages,
        );
      }
      if (context?.previousDetail) {
        queryClient.setQueryData(
          ["message", context.messageId],
          context.previousDetail,
        );
      }
      setStatusMessage(`Failed to update read state: ${String(error)}`);
    },
  });

  const currentPageItems = messagesQuery.data?.items ?? [];

  const knownRegions = useMemo(() => {
    const configuredRegions = notificationRegionsQuery.data ?? [];
    const messageRegions = (messagesQuery.data?.items ?? [])
      .map((message) => message.region?.trim())
      .filter((region): region is string => Boolean(region));

    return [...new Set([...configuredRegions, ...messageRegions])];
  }, [messagesQuery.data?.items, notificationRegionsQuery.data]);

  const totalPages = Math.max(
    1,
    Math.ceil((messagesQuery.data?.total ?? 0) / (messagesQuery.data?.page_size ?? 30)),
  );

  const resetFiltersDisabled =
    sourceFilter === "all" &&
    severityFilter === "all" &&
    regionFilter === "all" &&
    !fromDate &&
    !toDate &&
    !unreadOnly &&
    !searchText;

  const selectedMessage: UnifiedMessage | undefined =
    detailQuery.data ??
    currentPageItems.find((message) => message.id === selectedMessageId);

  useEffect(() => {
    const defaultMessageId = findDefaultMessageId(currentPageItems);
    if (!defaultMessageId) {
      setSelectedMessageId(null);
      return;
    }

    if (
      !selectedMessageId ||
      !currentPageItems.some((message) => message.id === selectedMessageId)
    ) {
      setSelectedMessageId(defaultMessageId);
    }
  }, [currentPageItems, selectedMessageId]);

  if (!activeProfileQuery.data) {
    return (
      <div className="grid h-full place-items-center p-4">
        <Alert className="w-full max-w-[620px] border-dashed">
          <Inbox className="h-4 w-4" />
          <AlertTitle>Inbox is waiting for authorization</AlertTitle>
          <AlertDescription className="mt-1 space-y-3">
            <p>
              Connect an AWS profile first, then notifications and support messages
              will appear here.
            </p>
            <div className="rounded-md border bg-muted/40 p-3 text-xs text-muted-foreground">
              1. Open Settings
              <br />
              2. Sign in with your SSO profile
              <br />
              3. Set profile active and run the first sync
            </div>
            <Button asChild size="sm">
              <Link to="/settings">
                Open Settings
                <ArrowRight className="h-3.5 w-3.5" />
              </Link>
            </Button>
          </AlertDescription>
        </Alert>
      </div>
    );
  }

  return (
    <div className="flex h-full min-h-0 flex-col gap-2">
      <Card>
        <CardHeader className="pb-2">
          <CardTitle className="text-sm">Inbox Filters</CardTitle>
          <CardDescription className="text-xs">
            {(messagesQuery.data?.total ?? 0).toLocaleString()} cached messages
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-2">
          <div className="grid gap-2 xl:grid-cols-[minmax(0,2fr)_repeat(4,minmax(0,1fr))]">
            <div className="relative xl:col-span-2">
              <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-muted-foreground" />
              <Input
                value={searchText}
                onChange={(event) => {
                  setSearchText(event.target.value);
                  setPage(1);
                }}
                className="pl-9"
                placeholder="Search title, body, category, severity"
              />
            </div>

            <Select
              value={sourceFilter}
              onValueChange={(value) => {
                setSourceFilter(value);
                setPage(1);
              }}
            >
              <SelectTrigger>
                <SelectValue placeholder="Source" />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="all">All sources</SelectItem>
                <SelectItem value="notifications">Notifications</SelectItem>
                <SelectItem value="health">Health</SelectItem>
                <SelectItem value="support">Support</SelectItem>
              </SelectContent>
            </Select>

            <Select
              value={severityFilter}
              onValueChange={(value) => {
                setSeverityFilter(value);
                setPage(1);
              }}
            >
              <SelectTrigger>
                <SelectValue placeholder="Severity" />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="all">All severity</SelectItem>
                <SelectItem value="critical">Critical</SelectItem>
                <SelectItem value="high">High</SelectItem>
                <SelectItem value="medium">Medium</SelectItem>
                <SelectItem value="low">Low</SelectItem>
                <SelectItem value="informational">Informational</SelectItem>
                <SelectItem value="normal">Normal</SelectItem>
              </SelectContent>
            </Select>

            <Input
              type="date"
              value={fromDate}
              onChange={(event) => {
                setFromDate(event.target.value);
                setPage(1);
              }}
            />
            <Input
              type="date"
              value={toDate}
              onChange={(event) => {
                setToDate(event.target.value);
                setPage(1);
              }}
            />
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <div className="flex items-center gap-2">
              <Checkbox
                id="unread-only"
                checked={unreadOnly}
                onCheckedChange={(checked) => {
                  setUnreadOnly(checked === true);
                  setPage(1);
                }}
              />
              <Label htmlFor="unread-only" className="text-xs">
                Unread only
              </Label>
            </div>

            <Select
              value={regionFilter}
              onValueChange={(value) => {
                setRegionFilter(value);
                setPage(1);
              }}
            >
              <SelectTrigger className="w-[170px]">
                <SelectValue placeholder="Region" />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="all">All regions</SelectItem>
                {knownRegions.map((region) => (
                  <SelectItem key={region} value={region}>
                    {region}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>

            <Button
              size="sm"
              variant="outline"
              disabled={resetFiltersDisabled}
              onClick={() => {
                setSourceFilter("all");
                setSeverityFilter("all");
                setRegionFilter("all");
                setFromDate("");
                setToDate("");
                setUnreadOnly(false);
                setSearchText("");
                setPage(1);
              }}
            >
              Reset Filters
            </Button>

            <div className="ml-auto flex items-center gap-2 text-xs text-muted-foreground">
              <span>
                {currentPageItems.length} shown of{" "}
                {(messagesQuery.data?.total ?? 0).toLocaleString()}, page{" "}
                {messagesQuery.data?.page ?? page} / {totalPages}
              </span>
              <Button
                variant="outline"
                size="sm"
                onClick={() => setPage((current) => Math.max(1, current - 1))}
                disabled={page <= 1}
              >
                Previous
              </Button>
              <Button
                variant="outline"
                size="sm"
                onClick={() => setPage((current) => Math.min(totalPages, current + 1))}
                disabled={page >= totalPages}
              >
                Next
              </Button>
            </div>
          </div>
        </CardContent>
      </Card>

      <Card className="min-h-0 flex-1 overflow-hidden">
        <ResizablePanelGroup direction="horizontal" className="min-h-0">
          <ResizablePanel defaultSize={55} minSize={38}>
            <div className="flex h-full min-h-0 flex-col">
              <div className="flex h-9 shrink-0 items-center justify-between border-b px-3 text-xs text-muted-foreground">
                <span>Messages</span>
                <span>{messagesQuery.isFetching ? "Refreshing..." : "Ready"}</span>
              </div>

              {messagesQuery.isError ? (
                <Alert variant="destructive" className="m-3">
                  <AlertTitle>Could not load messages</AlertTitle>
                  <AlertDescription>
                    Failed to read local cache for the selected filters.
                  </AlertDescription>
                </Alert>
              ) : null}

              {!messagesQuery.isLoading &&
              !messagesQuery.isError &&
              currentPageItems.length === 0 ? (
                <Alert className="m-3 border-dashed">
                  <AlertTitle>No messages in this view</AlertTitle>
                  <AlertDescription>
                    Change filters or run sync to pull newer events.
                  </AlertDescription>
                </Alert>
              ) : null}

              <div className="min-h-0 flex-1 overflow-hidden">
                <ScrollArea className="h-full">
                  <Table>
                    <TableHeader className="sticky top-0 z-10 bg-background">
                      <TableRow>
                        <TableHead className="w-[170px]">Source</TableHead>
                        <TableHead>Message</TableHead>
                        <TableHead className="w-[130px]">Severity</TableHead>
                        <TableHead className="w-[190px]">Received</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {messagesQuery.isLoading
                        ? Array.from({ length: 10 }).map((_, index) => (
                            <TableRow key={`skeleton-${index}`}>
                              <TableCell>
                                <Skeleton className="h-4 w-[120px]" />
                              </TableCell>
                              <TableCell>
                                <Skeleton className="h-4 w-[90%]" />
                                <Skeleton className="mt-2 h-3 w-[65%]" />
                              </TableCell>
                              <TableCell>
                                <Skeleton className="h-4 w-[70px]" />
                              </TableCell>
                              <TableCell>
                                <Skeleton className="h-4 w-[120px]" />
                              </TableCell>
                            </TableRow>
                          ))
                        : null}

                      {currentPageItems.map((message) => {
                        const selected = selectedMessageId === message.id;
                        return (
                          <TableRow
                            key={message.id}
                            data-state={selected ? "selected" : undefined}
                            className={cn("cursor-pointer", !message.is_read && "bg-primary/5")}
                            onClick={() => setSelectedMessageId(message.id)}
                          >
                            <TableCell className="align-top">
                              <div className="flex items-center gap-2 text-xs">
                                {sourceIcon(message.source)}
                                <span>{SOURCE_LABELS[message.source]}</span>
                              </div>
                            </TableCell>
                            <TableCell className="align-top">
                              <div className="flex items-start gap-2">
                                {!message.is_read ? (
                                  <span className="mt-1.5 h-1.5 w-1.5 rounded-full bg-primary" />
                                ) : null}
                                <div>
                                  <div className="text-[13px] font-medium leading-snug">
                                    {shorten(message.title, 110)}
                                  </div>
                                  <p className="mt-1 text-xs text-muted-foreground">
                                    {shorten(message.body, 145)}
                                  </p>
                                </div>
                              </div>
                            </TableCell>
                            <TableCell className="align-top">
                              <Badge variant={severityVariant(message.severity)}>
                                {message.severity}
                              </Badge>
                            </TableCell>
                            <TableCell className="align-top text-xs text-muted-foreground">
                              {formatTimestamp(message.created_at)}
                              {message.region ? (
                                <div className="mt-1 text-[11px]">{message.region}</div>
                              ) : null}
                            </TableCell>
                          </TableRow>
                        );
                      })}
                    </TableBody>
                  </Table>
                </ScrollArea>
              </div>
            </div>
          </ResizablePanel>

          <ResizableHandle withHandle />

          <ResizablePanel defaultSize={45} minSize={30}>
            <div className="flex h-full min-h-0 flex-col">
              <div className="flex h-9 shrink-0 items-center justify-between border-b px-3">
                <div className="text-xs text-muted-foreground">
                  {selectedMessage
                    ? SOURCE_LABELS[selectedMessage.source]
                    : "Message Detail"}
                </div>
                {selectedMessage ? (
                  <div className="flex items-center gap-2">
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={() =>
                        setReadMutation.mutate({
                          id: selectedMessage.id,
                          read: !selectedMessage.is_read,
                        })
                      }
                      disabled={setReadMutation.isPending}
                    >
                      {setReadMutation.isPending ? (
                        <>
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                          Saving...
                        </>
                      ) : selectedMessage.is_read ? (
                        "Mark Unread"
                      ) : (
                        "Mark Read"
                      )}
                    </Button>
                    {selectedMessage.console_url ? (
                      <Button
                        size="sm"
                        variant="secondary"
                        onClick={() => {
                          void openUrl(selectedMessage.console_url as string);
                        }}
                      >
                        <ExternalLink className="h-3.5 w-3.5" />
                        AWS Console
                      </Button>
                    ) : null}
                  </div>
                ) : null}
              </div>

              <div className="min-h-0 flex-1 overflow-hidden">
                <ScrollArea className="h-full">
                  <div className="space-y-3 p-3">
                    {detailQuery.isLoading ? (
                      <div className="space-y-2 rounded-md border p-3">
                        <Skeleton className="h-4 w-[45%]" />
                        <Skeleton className="h-4 w-[82%]" />
                        <Skeleton className="h-24 w-full" />
                      </div>
                    ) : null}

                    {!selectedMessage ? (
                      <Alert className="border-dashed">
                        <AlertTitle>Select a message</AlertTitle>
                        <AlertDescription>
                          Choose a row on the left to inspect full content and metadata.
                        </AlertDescription>
                      </Alert>
                    ) : (
                      <>
                        <div className="flex flex-wrap items-center gap-2">
                          <Badge variant={severityVariant(selectedMessage.severity)}>
                            {selectedMessage.severity}
                          </Badge>
                          <Badge variant="outline">{selectedMessage.category}</Badge>
                          {selectedMessage.region ? (
                            <Badge variant="outline">{selectedMessage.region}</Badge>
                          ) : null}
                          {selectedMessage.service ? (
                            <Badge variant="outline">{selectedMessage.service}</Badge>
                          ) : null}
                          {!selectedMessage.is_read ? (
                            <Badge variant="secondary">Unread</Badge>
                          ) : null}
                        </div>

                        <h2 className="text-base font-semibold leading-snug">
                          {selectedMessage.title}
                        </h2>

                        <div className="rounded-md border bg-muted/40 p-3 text-sm leading-6">
                          <p className="whitespace-pre-wrap break-words">
                            {selectedMessage.body}
                          </p>
                        </div>

                        <Separator />

                        <Table>
                          <TableBody>
                            <TableRow>
                              <TableCell className="w-[140px] text-muted-foreground">
                                Created
                              </TableCell>
                              <TableCell>{formatTimestamp(selectedMessage.created_at)}</TableCell>
                            </TableRow>
                            <TableRow>
                              <TableCell className="text-muted-foreground">Updated</TableCell>
                              <TableCell>{formatTimestamp(selectedMessage.updated_at)}</TableCell>
                            </TableRow>
                            <TableRow>
                              <TableCell className="text-muted-foreground">Source ID</TableCell>
                              <TableCell className="break-all">
                                {selectedMessage.source_message_id}
                              </TableCell>
                            </TableRow>
                            <TableRow>
                              <TableCell className="text-muted-foreground">Dedupe Key</TableCell>
                              <TableCell className="break-all">
                                {selectedMessage.dedupe_key}
                              </TableCell>
                            </TableRow>
                          </TableBody>
                        </Table>
                      </>
                    )}
                  </div>
                </ScrollArea>
              </div>
            </div>
          </ResizablePanel>
        </ResizablePanelGroup>
      </Card>
    </div>
  );
}
