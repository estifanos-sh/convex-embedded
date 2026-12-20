import { useConvexAuth, useQuery } from "convex/react";
import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  useSyncExternalStore,
  type ReactElement,
} from "react";
import { toast as notify } from "sonner";

import { api } from "~convex/_generated/api";
import type { Doc, Id } from "~convex/_generated/dataModel";

import { SidebarInset, SidebarProvider, useSidebar } from "@/components/ui/sidebar";
import { Toaster } from "@/components/ui/sonner";
import { TooltipProvider } from "@/components/ui/tooltip";

import { client, router, failures } from "./lib/client";
import type { Route } from "./lib/route";
import { useIsMobile } from "./hooks/use-mobile";
import { NewSpace } from "./new-space";
import { Join, ScanJoin } from "./join";
import { Home, PageView, SpaceView, TopBar } from "./page";
import { SearchPalette } from "./search";
import { Settings } from "./settings";
import { ShareDialog } from "./share";
import { ShellContext, type Inspector, type Shell, type Toast } from "./shell";
import { Sidebar } from "./sidebar";
import { SignIn } from "./sign-in";
import { StartFailed } from "./startup-error";
import { Trash } from "./trash";
import { said } from "../../lib/failure";
import { Loading, Region } from "./ui";

const subscribe = (listener: () => void): (() => void) => client.subscribeToFailure(listener);
const read = () => client.failure();

/**
 * The signed-out screen, or the workspace once a passkey signed someone in. Until Convex Auth
 * knows, the screen loads, or names the failure that stopped the device from starting
 * (`client.failure()`, docs/spec/sync/status.yaml, Failed), which no later answer ends.
 */
export function App(): ReactElement {
  const { isLoading, isAuthenticated } = useConvexAuth();
  const failure = useSyncExternalStore(subscribe, read);
  if (isLoading) return failure === null ? <Loading /> : <StartFailed failure={failure} />;
  if (!isAuthenticated) return <SignIn />;
  return <Named />;
}

/** The workspace of the signed-in person, once their name is on this device (`people.me`). */
function Named(): ReactElement {
  const me = useQuery(api.people.me, {});
  if (me === undefined || me === null) return <Loading />;
  return <Workspace key={me.user} me={me} />;
}

/** The one modal over the workspace. */
type Overlay =
  | { readonly kind: "none" }
  | { readonly kind: "search" }
  | { readonly kind: "share"; readonly space: Id<"spaces"> }
  | { readonly kind: "create" }
  | { readonly kind: "scan" };

const none: Overlay = { kind: "none" };

/** The tab's title on each screen but a page, which its own title names. */
const screens = {
  home: "Home",
  trash: "Trash",
  settings: "Settings",
  join: "Invitation",
} satisfies Record<Exclude<Route["kind"], "page" | "space">, string>;

function Workspace(props: { me: Doc<"people"> }): ReactElement {
  return (
    <TooltipProvider>
      <SidebarProvider className="h-svh">
        <Frame me={props.me} />
      </SidebarProvider>
      <Toaster position="bottom-right" />
    </TooltipProvider>
  );
}

/** The sidebar, the screen the route names beside it, and the one modal over them. */
function Frame(props: { me: Doc<"people"> }): ReactElement {
  const { me } = props;
  const compact = useIsMobile();
  const route = useSyncExternalStore(router.subscribe, () => router.route);
  const sidebar = useSidebar();
  const [overlay, setOverlay] = useState<Overlay>(none);
  const [inspector, setInspector] = useState<Inspector>(null);
  const toast = useCallback((next: Toast) => {
    const action = {
      ...(next.action === undefined
        ? {}
        : { action: { label: next.action.label, onClick: next.action.run } }),
      ...(next.detail === undefined ? {} : { description: next.detail }),
    };
    if (next.tone === "refused") notify.error(next.text, action);
    else notify(next.text, action);
  }, []);
  const report = useCallback(
    (error: unknown) => {
      const failure = failures.decode(error);
      toast({
        text: said(failure),
        tone: "refused",
        ...(failure.kind === "unsaid" ? { detail: failure.code ?? "No code" } : {}),
      });
    },
    [toast],
  );
  const shell = useMemo<Shell>(
    () => ({
      me,
      compact,
      sidebar: compact ? sidebar.openMobile : sidebar.open,
      toggleSidebar: sidebar.toggleSidebar,
      search: () => setOverlay({ kind: "search" }),
      share: (space) => setOverlay({ kind: "share", space }),
      newSpace: () => setOverlay({ kind: "create" }),
      scanJoin: () => setOverlay({ kind: "scan" }),
      inspector,
      inspect: setInspector,
      report,
      toast,
    }),
    [
      me,
      compact,
      sidebar.open,
      sidebar.openMobile,
      sidebar.toggleSidebar,
      inspector,
      report,
      toast,
    ],
  );
  const { setOpenMobile } = sidebar;

  useEffect(() => router.subscribe(() => setOpenMobile(false)), [setOpenMobile]);

  useEffect(() => {
    if (route.kind !== "page" && route.kind !== "space") document.title = screens[route.kind];
  }, [route.kind]);

  useEffect(() => {
    const keys = (event: KeyboardEvent): void => {
      if (!(event.metaKey || event.ctrlKey) || event.key !== "k") return;
      event.preventDefault();
      setOverlay((now) =>
        now.kind === "search" ? none : now.kind === "none" ? { kind: "search" } : now,
      );
    };
    addEventListener("keydown", keys);
    return () => removeEventListener("keydown", keys);
  }, []);

  return (
    <ShellContext.Provider value={shell}>
      <Sidebar route={route} />
      <SidebarInset className="min-w-0 overflow-hidden">
        {route.kind === "page" ? (
          <PageView id={route.id} />
        ) : route.kind === "space" ? (
          <Region key={route.id}>
            <SpaceView id={route.id} />
          </Region>
        ) : (
          <>
            <TopBar {...(route.kind === "join" ? {} : { title: screens[route.kind] })} />
            <div className="min-h-0 flex-1 overflow-auto">
              {route.kind === "join" ? (
                <Region>
                  <Join invite={route.invite} />
                </Region>
              ) : route.kind === "trash" ? (
                <Trash />
              ) : route.kind === "settings" ? (
                <Settings name={me.name} />
              ) : (
                <Home />
              )}
            </div>
          </>
        )}
      </SidebarInset>
      <SearchPalette
        open={overlay.kind === "search"}
        onOpenChange={(open) => setOverlay(open ? { kind: "search" } : none)}
      />
      <ShareDialog
        space={overlay.kind === "share" ? overlay.space : null}
        me={me.user}
        onClose={() => setOverlay(none)}
      />
      <NewSpace
        open={overlay.kind === "create"}
        onOpenChange={(open) => setOverlay(open ? { kind: "create" } : none)}
      />
      <ScanJoin open={overlay.kind === "scan"} onClose={() => setOverlay(none)} />
    </ShellContext.Provider>
  );
}
