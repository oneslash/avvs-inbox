import type { MouseEvent as ReactMouseEvent } from "react";
import { NavLink, useLocation } from "react-router-dom";
import { Command, Inbox, Settings, ShieldAlert } from "lucide-react";

import {
  Avatar,
  AvatarFallback,
} from "@/components/ui/avatar";
import { Badge } from "@/components/ui/badge";
import { isTauriRuntime } from "@/lib/ui";
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarSeparator,
  SidebarRail,
} from "@/components/ui/sidebar";

const navigation = [
  { title: "Inbox", url: "/inbox", icon: Inbox },
  { title: "Settings", url: "/settings", icon: Settings },
];

const HAS_MACOS =
  typeof navigator !== "undefined" &&
  /Mac|iPhone|iPad|iPod/.test(navigator.platform);
const HAS_OVERLAY_TRAFFIC_LIGHTS =
  isTauriRuntime() &&
  HAS_MACOS;

interface AppSidebarProps {
  onOpenCommandPalette: () => void;
  onDragWindowStart?: (event: ReactMouseEvent<HTMLElement>) => void;
}

export function AppSidebar({
  onOpenCommandPalette,
  onDragWindowStart,
}: AppSidebarProps) {
  const location = useLocation();

  return (
    <Sidebar
      collapsible="icon"
      variant="sidebar"
      className="border-r border-sidebar-border/90"
    >
      <SidebarHeader
        data-tauri-drag-region
        onMouseDown={onDragWindowStart}
        className={
          HAS_OVERLAY_TRAFFIC_LIGHTS
            ? "select-none pt-10 group-data-[collapsible=icon]:pt-11"
            : "select-none pt-3"
        }
      >
        <div className="flex items-center gap-2 rounded-lg px-2.5 py-2 group-data-[collapsible=icon]:justify-center group-data-[collapsible=icon]:px-0">
          <div className="grid size-8 place-content-center rounded-lg border border-sidebar-border bg-sidebar text-sidebar-foreground">
            <ShieldAlert className="h-4 w-4" />
          </div>
          <div className="grid flex-1 text-left text-sm leading-tight group-data-[collapsible=icon]:hidden">
            <span className="truncate text-[13.5px] font-medium text-sidebar-foreground">
              AWS Message Center
            </span>
            <span className="truncate text-[11px] text-sidebar-foreground/55">
              Desktop Console
            </span>
          </div>
        </div>
      </SidebarHeader>

      <SidebarContent className="pt-1">
        <SidebarGroup>
          <SidebarGroupLabel>Navigation</SidebarGroupLabel>
          <SidebarGroupContent>
            <SidebarMenu>
              {navigation.map((item) => (
                <SidebarMenuItem key={item.title}>
                  <SidebarMenuButton
                    asChild
                    isActive={location.pathname === item.url}
                    tooltip={item.title}
                    className="rounded-lg"
                  >
                    <NavLink to={item.url}>
                      <item.icon />
                      <span>{item.title}</span>
                    </NavLink>
                  </SidebarMenuButton>
                </SidebarMenuItem>
              ))}
            </SidebarMenu>
          </SidebarGroupContent>
        </SidebarGroup>
      </SidebarContent>

      <SidebarFooter>
        <SidebarSeparator />
        <SidebarMenu>
          <SidebarMenuItem>
            <SidebarMenuButton className="h-10 rounded-lg group-data-[collapsible=icon]:justify-center">
              <Avatar className="h-6 w-6 rounded-md">
                <AvatarFallback className="rounded-md border border-sidebar-border bg-sidebar text-[11px] text-sidebar-foreground">
                  AWS
                </AvatarFallback>
              </Avatar>
              <span className="group-data-[collapsible=icon]:hidden">Single Account Mode</span>
            </SidebarMenuButton>
          </SidebarMenuItem>
          <SidebarMenuItem>
            <SidebarMenuButton
              onClick={onOpenCommandPalette}
              className="h-10 rounded-lg group-data-[collapsible=icon]:justify-center"
            >
              <Command />
              <span className="group-data-[collapsible=icon]:hidden">Command Palette</span>
              <Badge
                variant="outline"
                className="ml-auto border-sidebar-border text-[10px] group-data-[collapsible=icon]:hidden"
              >
                ⌘K
              </Badge>
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarFooter>
      <SidebarRail />
    </Sidebar>
  );
}
