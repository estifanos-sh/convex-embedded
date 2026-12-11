import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  useSyncExternalStore,
  type PointerEvent as Pressed,
  type ReactElement,
} from "react";

import type { Id } from "~convex/_generated/dataModel";

import { Icon } from "./icon";
import { router, session, titles } from "./lib/client";
import type { Route } from "./lib/route";
import { Viewport } from "./lib/viewport";
import { NewSpace } from "./new-space";
import { Join, ScanJoin } from "./join";
import { Home, PageView, TopBar } from "./page";
import { SearchPalette } from "./search";
import { Settings } from "./settings";
import { ShareDialog } from "./share";
import { ShellContext, type Inspector, type Shell, type Toast } from "./shell";
import { Sidebar } from "./sidebar";
import { SignIn, useSession } from "./sign-in";
import { Trash } from "./trash";
import { decodeFailure, Region } from "./ui";

const SIDEBAR = { min: 220, max: 360, initial: 260 } as const;
const WIDTH_KEY = "convex-embedded-demo:sidebar";

function storedWidth(): number {
  try {
    const width = Number(localStorage.getItem(WIDTH_KEY));
    return width >= SIDEBAR.min && width <= SIDEBAR.max ? width : SIDEBAR.initial;
  } catch {
    return SIDEBAR.initial;
  }
}

function storeWidth(width: number): void {
  try {
    localStorage.setItem(WIDTH_KEY, String(width));
  } catch {}
}

/** The signed-out screen, or the workspace once a name is signed in. */
export function App(props: { viewport: Viewport }): ReactElement {
  const state = useSession(session);
  if (state.name === null) return <SignIn session={session} />;
  return <Workspace key={state.name} name={state.name} viewport={props.viewport} />;
}

type Toasted = Toast & { readonly id: number };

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
} satisfies Record<Exclude<Route["kind"], "page">, string>;

function Workspace(props: { name: string; viewport: Viewport }): ReactElement {
  const { viewport } = props;
  const compact = useSyncExternalStore(viewport.subscribe, () => viewport.compact);
  const route = useSyncExternalStore(router.subscribe, () => router.route);
  const [wideSidebar, setWideSidebar] = useState(true);
  const [drawer, setDrawer] = useState(false);
  const [width, setWidth] = useState(storedWidth);
  const [overlay, setOverlay] = useState<Overlay>(none);
  const [inspector, setInspector] = useState<Inspector>(null);
  const [toasts, setToasts] = useState<readonly Toasted[]>([]);
  const sidebar = compact ? drawer : wideSidebar;
  const toast = useCallback((next: Toast) => {
    setToasts((now) => [...now, { ...next, id: (now.at(-1)?.id ?? 0) + 1 }]);
  }, []);
  const report = useCallback(
    (error: unknown) => toast({ text: decodeFailure(error).message, tone: "refused" }),
    [toast],
  );
  const toggleSidebar = useCallback(() => {
    if (compact) setDrawer((open) => !open);
    else setWideSidebar((open) => !open);
  }, [compact]);
  const shell = useMemo<Shell>(
    () => ({
      compact,
      sidebar,
      toggleSidebar,
      search: () => setOverlay({ kind: "search" }),
      share: (space) => setOverlay({ kind: "share", space }),
      newSpace: () => setOverlay({ kind: "create" }),
      scanJoin: () => setOverlay({ kind: "scan" }),
      inspector,
      inspect: setInspector,
      report,
      toast,
    }),
    [compact, sidebar, toggleSidebar, inspector, report, toast],
  );

  useEffect(() => router.subscribe(() => setDrawer(false)), []);

  useEffect(() => {
    if (route.kind !== "page") document.title = screens[route.kind];
  }, [route.kind]);

  useEffect(() => () => titles.clear(), []);

  useEffect(() => {
    const keys = (event: KeyboardEvent): void => {
      if (!(event.metaKey || event.ctrlKey)) return;
      if (event.key === "k") {
        event.preventDefault();
        setOverlay((now) =>
          now.kind === "search" ? none : now.kind === "none" ? { kind: "search" } : now,
        );
      } else if (event.key === "\\") {
        event.preventDefault();
        toggleSidebar();
      }
    };
    addEventListener("keydown", keys);
    return () => removeEventListener("keydown", keys);
  }, [toggleSidebar]);

  const resize = (event: Pressed<HTMLDivElement>): void => {
    const handle = event.currentTarget;
    handle.setPointerCapture(event.pointerId);
    const start = event.clientX - width;
    let last = width;
    const move = (moved: PointerEvent): void => {
      last = Math.min(SIDEBAR.max, Math.max(SIDEBAR.min, moved.clientX - start));
      setWidth(last);
    };
    const up = (): void => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      storeWidth(last);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
  };

  const dismiss = (id: number): void => setToasts((now) => now.filter((one) => one.id !== id));

  return (
    <ShellContext.Provider value={shell}>
      <div
        className="app"
        data-compact={compact ? "" : undefined}
        data-sidebar={sidebar ? "open" : "closed"}
      >
        {sidebar ? (
          <>
            {compact ? (
              <div className="scrim" aria-hidden="true" onClick={() => setDrawer(false)} />
            ) : null}
            <div className="sidebarFrame" style={compact ? undefined : { width }}>
              <Sidebar name={props.name} />
              {compact ? null : (
                <div
                  className="resize"
                  role="separator"
                  aria-orientation="vertical"
                  aria-label="Resize sidebar"
                  aria-valuemin={SIDEBAR.min}
                  aria-valuemax={SIDEBAR.max}
                  aria-valuenow={width}
                  onPointerDown={resize}
                />
              )}
            </div>
          </>
        ) : null}
        <main className="main" data-surface={route.kind === "page" ? "page" : "grouped"}>
          {route.kind === "page" ? (
            <PageView id={route.id} />
          ) : (
            <div className="canvas">
              <TopBar
                crumbs={[]}
                {...(route.kind === "join" ? {} : { title: screens[route.kind] })}
              />
              <div className="canvasScroll">
                {route.kind === "join" ? (
                  <Region>
                    <Join text={route.text} />
                  </Region>
                ) : route.kind === "trash" ? (
                  <Trash now={Date.now()} />
                ) : route.kind === "settings" ? (
                  <Settings name={props.name} />
                ) : (
                  <Home />
                )}
              </div>
            </div>
          )}
        </main>
        <SearchPalette
          open={overlay.kind === "search"}
          onOpenChange={(open) => setOverlay(open ? { kind: "search" } : none)}
        />
        <ShareDialog
          space={overlay.kind === "share" ? overlay.space : null}
          me={props.name}
          onClose={() => setOverlay(none)}
        />
        <NewSpace
          open={overlay.kind === "create"}
          onOpenChange={(open) => setOverlay(open ? { kind: "create" } : none)}
        />
        <ScanJoin open={overlay.kind === "scan"} onClose={() => setOverlay(none)} />
        <div className="toasts" role="status" aria-live="polite">
          {toasts.map((each) => (
            <div key={each.id} className="toast" data-tone={each.tone}>
              <span className="toastText">{each.text}</span>
              {each.action === undefined ? null : (
                <button
                  className="toastAction"
                  type="button"
                  onClick={() => {
                    each.action?.run();
                    dismiss(each.id);
                  }}
                >
                  {each.action.label}
                </button>
              )}
              <button
                className="toastClose"
                type="button"
                aria-label="Dismiss"
                onClick={() => dismiss(each.id)}
              >
                <Icon name="close" size={18} />
              </button>
            </div>
          ))}
        </div>
      </div>
    </ShellContext.Provider>
  );
}
