import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Menu } from "@base-ui/react/menu";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import {
  memo,
  useEffect,
  useMemo,
  useState,
  useSyncExternalStore,
  type DragEvent,
  type ReactElement,
} from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import { principal } from "~convex/lib/access";
import { devices } from "~convex/_embedded/keys";
import { pinned, toggle } from "~local/pins";

import { title, Tree, type Drop, type Page, type Row, type Space } from "../../lib/workspace";
import { Icon } from "./icon";
import { SpaceName } from "./space-name";
import { router, session } from "./lib/client";
import { useLock } from "./keys";
import { DeviceMark, Person } from "./mark";
import { Badge } from "./status";
import { useShell } from "./shell";
import { Banner, Loading, Region, SealedRow, unheld, type Failure } from "./ui";

/** How many pages of a space's tree one page of `pages:list` loads. */
const PAGE = 64;

/** The drag of a page in the sidebar carries its id under this type. */
const pageType = "application/x-convex-embedded-notes-page";

function useRoute() {
  return useSyncExternalStore(router.subscribe, () => router.route);
}

/**
 * The sidebar: the app's name over the sync state in words, search, this device's favorites, one
 * section per space with its page tree, Trash and Settings, and who is signed in on this browser.
 */
export const Sidebar = memo(function Sidebar(props: { name: string }): ReactElement {
  const shell = useShell();
  const route = useRoute();
  return (
    <nav className="sidebar" aria-label="Workspace">
      <header className="sidebarHead">
        <div className="sidebarTitleRow">
          <Badge />
          {shell.compact ? null : (
            <button
              className="iconButton"
              type="button"
              aria-label="Hide sidebar"
              title="Hide sidebar (⌘\)"
              onClick={shell.toggleSidebar}
            >
              <Icon name="sidebar" size={20} />
            </button>
          )}
        </div>
      </header>
      <button className="sidebarSearch" type="button" onClick={shell.search}>
        <Icon name="search" size={18} />
        <span className="sidebarSearchLabel">Search</span>
        <kbd>⌘K</kbd>
      </button>
      <div className="sidebarScroll">
        <div className="sidebarSection">
          <button
            className="sidebarRow"
            type="button"
            data-active={route.kind === "home" ? "" : undefined}
            onClick={() => router.go({ kind: "home" })}
          >
            <span className="rowTitle">Home</span>
          </button>
        </div>
        <Region fallback={quiet}>
          <Favorites route={route} />
        </Region>
        <Spaces route={route} />
        <div className="sidebarSection">
          <button
            className="sidebarRow"
            type="button"
            data-active={route.kind === "trash" ? "" : undefined}
            onClick={() => router.go({ kind: "trash" })}
          >
            <span className="rowTitle">Trash</span>
          </button>
          <button
            className="sidebarRow"
            type="button"
            data-active={route.kind === "settings" ? "" : undefined}
            onClick={() => router.go({ kind: "settings" })}
          >
            <span className="rowTitle">Settings</span>
          </button>
        </div>
      </div>
      <Account name={props.name} />
    </nav>
  );
});

/** Who is signed in, beside this browser's own mark: the same mark its Devices row shows. */
function Account(props: { name: string }): ReactElement {
  const listed = useQuery(devices, {});
  const current = listed?.find((device) => device.current);
  return (
    <Menu.Root>
      <Menu.Trigger className="account">
        {current === undefined ? (
          <Person user={principal(props.name)} name={props.name} size={28} />
        ) : (
          <DeviceMark device={current.device} size={28} />
        )}
        <span className="accountText">
          <span className="accountName">{props.name}</span>
          <span className="accountSub">This browser</span>
        </span>
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Positioner className="positioner" side="top" align="start" sideOffset={6}>
          <Menu.Popup className="popup menu">
            <Menu.Item className="menuItem" onClick={() => router.go({ kind: "settings" })}>
              Settings
            </Menu.Item>
            <Menu.Item className="menuItem" onClick={() => session.signOut()}>
              Sign out
            </Menu.Item>
          </Menu.Popup>
        </Menu.Positioner>
      </Menu.Portal>
    </Menu.Root>
  );
}

/** A device-wide list that reads a private page this device cannot open yet shows nothing. */
function quiet(failure: Failure): ReactElement | null {
  return unheld(failure) ? null : <Banner failure={failure} />;
}

type Routed = { route: ReturnType<typeof useRoute> };

function active(route: Routed["route"], page: Id<"pages">): boolean {
  return route.kind === "page" && route.id === page;
}

function PageGlyph(props: { page: Pick<Page, "icon"> }): ReactElement | null {
  return props.page.icon === undefined ? null : (
    <span className="emoji" aria-hidden="true">
      {props.page.icon}
    </span>
  );
}

/** This device's pinned pages: a local table, never replicated. */
function Favorites(props: Routed): ReactElement | null {
  const { results } = usePaginatedQuery(pinned, {}, { initialNumItems: 32 });
  if (results.length === 0) return null;
  return (
    <section className="sidebarSection">
      <h3 className="sectionLabel">Favorites</h3>
      {results.map((page) => (
        <Region key={page._id} fallback={quiet}>
          <Linked page={page._id} active={active(props.route, page._id)} />
        </Region>
      ))}
    </section>
  );
}

/**
 * A page this device lists by id, named as `pages:get` answers it: a local table's answer types a
 * private title as its envelope, while the replicated answer types it opened.
 */
function Linked(props: { page: Id<"pages">; active: boolean }): ReactElement | null {
  const answer = useQuery(api.pages.get, { id: props.page });
  if (answer === undefined || answer === null) return null;
  return (
    <button
      className="sidebarRow"
      type="button"
      data-active={props.active ? "" : undefined}
      onClick={() => router.go({ kind: "page", id: props.page })}
    >
      <PageGlyph page={answer.page} />
      <span className="rowTitle">{title(answer.page) || "Untitled"}</span>
    </button>
  );
}

/** The caller's spaces, each a section with its tree. */
function Spaces(props: Routed): ReactElement {
  const shell = useShell();
  const { results, status, loadMore } = usePaginatedQuery(
    api.spaces.list,
    {},
    { initialNumItems: 32 },
  );
  useEffect(() => {
    if (status === "CanLoadMore") loadMore(32);
  }, [status, loadMore]);
  return (
    <section className="sidebarSection">
      <h3 className="sectionLabel sectionLabelRow">
        Spaces
        <span className="sectionActions">
          <button
            className="iconButton small"
            type="button"
            aria-label="New space"
            title="New space"
            onClick={shell.newSpace}
          >
            <Icon name="new" size={16} />
          </button>
          <button
            className="iconButton small"
            type="button"
            aria-label="Scan to join"
            title="Scan to join"
            onClick={shell.scanJoin}
          >
            <Icon name="scanCode" size={16} />
          </button>
        </span>
      </h3>
      {status === "LoadingFirstPage" ? (
        <Loading />
      ) : results.length === 0 ? (
        <button className="sidebarRow quiet" type="button" onClick={shell.newSpace}>
          <span className="rowTitle">New space</span>
        </button>
      ) : (
        results.map((space) => (
          <Region
            key={space.space._id}
            fallback={(failure) =>
              unheld(failure) ? <LockedSpace /> : <SealedRow failure={failure} locked={false} />
            }
          >
            <SpaceSection space={space} route={props.route} />
          </Region>
        ))
      )}
    </section>
  );
}

function LockedSpace(): ReactElement {
  const lock = useLock();
  return (
    <SealedRow failure={{ code: "EMBEDDED_UNHELD", message: "" }} locked={lock.kind === "locked"} />
  );
}

/** One space: its home page as its row, and its page tree under it. */
function SpaceSection(props: { space: Space } & Routed): ReactElement {
  const { space, route } = props;
  const shell = useShell();
  const id = space.space._id;
  const sealed = space.space.kind === "private";
  const pages = usePaginatedQuery(api.pages.list, { space: id }, { initialNumItems: PAGE });
  const { status, loadMore } = pages;
  useEffect(() => {
    if (status === "CanLoadMore") loadMore(PAGE);
  }, [status, loadMore]);
  const [open, setOpen] = useState(true);
  const [expanded, setExpanded] = useState<ReadonlySet<Id<"pages">>>(() => new Set());
  const create = useMutation(api.pages.create);
  const move = useMutation(api.pages.move);
  const byId = useMemo(
    () => new Map(pages.results.map((page) => [page._id, page] as const)),
    [pages.results],
  );
  const tree = useMemo(() => {
    const collapsed = new Set(
      space.space.pages.map((node) => node.page).filter((page) => !expanded.has(page)),
    );
    return new Tree(space.space.pages, byId, collapsed);
  }, [space.space.pages, byId, expanded]);
  const home = space.space.home;
  const toggle = (page: Id<"pages">): void =>
    setExpanded((now) => {
      const next = new Set(now);
      if (!next.delete(page)) next.add(page);
      return next;
    });
  const add = (parent: Id<"pages"> | null): void => {
    if (parent !== null) setExpanded((now) => new Set(now).add(parent));
    create({
      space: id,
      parent,
      after: null,
      title: "",
      ...(sealed ? { sealed: "" } : {}),
    }).then((page) => router.go({ kind: "page", id: page }), shell.report);
  };
  const drop = (page: Id<"pages">, target: Id<"pages">, where: Drop): void => {
    const to = tree.moved(page, target, where);
    if (to === undefined) return;
    if (where === "inside") setExpanded((now) => new Set(now).add(target));
    move({ id: page, ...to }).catch(shell.report);
  };
  return (
    <div className="space">
      <div
        className="sidebarRow spaceRow"
        data-active={home !== undefined && active(route, home) ? "" : undefined}
      >
        <button
          className="disclosure"
          type="button"
          aria-label={open ? "Collapse space" : "Expand space"}
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          <Icon name="disclosure" size={16} />
        </button>
        <button
          className="rowMain"
          type="button"
          onClick={() => home !== undefined && router.go({ kind: "page", id: home })}
        >
          <span className="rowTitle">
            <SpaceName space={space} />
          </span>
          {sealed ? <Icon name="locked" size={16} className="muted" label="Private" /> : null}
        </button>
        <span className="rowActions">
          <SpaceMenu
            space={space}
            onEnd={() => {
              if (route.kind === "page" && (route.id === home || byId.has(route.id)))
                router.go({ kind: "home" });
            }}
          />
          <button
            className="iconButton small"
            type="button"
            aria-label="New page"
            title="New page"
            onClick={() => add(null)}
          >
            <Icon name="new" size={16} />
          </button>
        </span>
      </div>
      {open ? (
        pages.status === "LoadingFirstPage" ? (
          <Loading />
        ) : tree.rows.length === 0 ? (
          <p className="treeEmpty">No pages yet</p>
        ) : (
          <div role="tree" aria-label="Pages">
            {tree.rows.map((row) => (
              <TreeRow
                key={row.page}
                row={row}
                active={active(route, row.page)}
                open={expanded.has(row.page)}
                onToggle={toggle}
                onAdd={add}
                onDrop={drop}
              />
            ))}
          </div>
        )
      ) : null}
    </div>
  );
}

/**
 * A space's actions: share it, and end it for the caller, an owner deleting it for everyone and a
 * member leaving it, each behind a confirmation that names it.
 */
function SpaceMenu(props: { space: Space; onEnd: () => void }): ReactElement {
  const shell = useShell();
  const [ending, setEnding] = useState(false);
  const remove = useMutation(api.spaces.remove);
  const leave = useMutation(api.members.remove);
  const { member, space } = props.space;
  const owner = member.role === "owner";
  const end = (): void => {
    setEnding(false);
    props.onEnd();
    (owner ? remove({ id: space._id }) : leave({ id: member._id })).catch(shell.report);
  };
  return (
    <>
      <Menu.Root>
        <Menu.Trigger className="iconButton small" aria-label="Space actions">
          <Icon name="more" size={16} />
        </Menu.Trigger>
        <Menu.Portal>
          <Menu.Positioner className="positioner" side="bottom" align="start" sideOffset={4}>
            <Menu.Popup className="popup menu">
              <Menu.Item className="menuItem" onClick={() => shell.share(space._id)}>
                Share space
              </Menu.Item>
              <Menu.Item className="menuItem danger" onClick={() => setEnding(true)}>
                {owner ? "Delete space" : "Leave space"}
              </Menu.Item>
            </Menu.Popup>
          </Menu.Positioner>
        </Menu.Portal>
      </Menu.Root>
      <AlertDialog.Root open={ending} onOpenChange={setEnding}>
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="backdrop" />
          <AlertDialog.Popup className="sheet confirm">
            <AlertDialog.Title className="sheetTitle">
              {owner ? "Delete" : "Leave"} “<SpaceName space={props.space} />
              ”?
            </AlertDialog.Title>
            <AlertDialog.Description className="sheetLede">
              {owner
                ? "Its pages, comments and files are deleted for everyone in it, right away. This can't be undone."
                : "Its pages leave your devices, and you stop getting its changes. An owner can invite you back."}
            </AlertDialog.Description>
            <div className="actions end">
              <AlertDialog.Close className="button">Cancel</AlertDialog.Close>
              <button className="button destructive" type="button" onClick={end}>
                {owner ? "Delete" : "Leave"}
              </button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </>
  );
}

/** Which third of a row a drag is over: the top before it, the bottom after it, the middle inside. */
function zone(event: DragEvent<HTMLElement>): Drop {
  const rect = event.currentTarget.getBoundingClientRect();
  const y = (event.clientY - rect.top) / rect.height;
  return y < 0.3 ? "before" : y > 0.7 ? "after" : "inside";
}

/** A page id carried by a drag, once it is one this sidebar started. */
function dragged(event: DragEvent<HTMLElement>): Id<"pages"> | undefined {
  const text = event.dataTransfer.getData(pageType);
  return carried(text) ? text : undefined;
}

function carried(text: string): text is Id<"pages"> {
  return text !== "";
}

const TreeRow = memo(function TreeRow(props: {
  row: Row;
  active: boolean;
  open: boolean;
  onToggle: (page: Id<"pages">) => void;
  onAdd: (parent: Id<"pages">) => void;
  onDrop: (page: Id<"pages">, target: Id<"pages">, where: Drop) => void;
}): ReactElement | null {
  const { row } = props;
  const shell = useShell();
  const [over, setOver] = useState<Drop | null>(null);
  const trash = useMutation(api.pages.trash);
  const pin = useMutation(toggle);
  const page = row.row;
  if (page === undefined) return null;
  return (
    <div
      className="sidebarRow treeRow"
      role="treeitem"
      aria-selected={props.active}
      aria-expanded={row.children ? props.open : undefined}
      data-active={props.active ? "" : undefined}
      data-drop={over ?? undefined}
      style={{ paddingInlineStart: 4 + row.depth * 14 }}
      draggable
      onDragStart={(event) => {
        event.dataTransfer.setData(pageType, row.page);
        event.dataTransfer.effectAllowed = "move";
      }}
      onDragOver={(event) => {
        if (!event.dataTransfer.types.includes(pageType)) return;
        event.preventDefault();
        event.dataTransfer.dropEffect = "move";
        const at = zone(event);
        if (at !== over) setOver(at);
      }}
      onDragLeave={() => setOver(null)}
      onDrop={(event) => {
        event.preventDefault();
        setOver(null);
        const moving = dragged(event);
        if (moving !== undefined) props.onDrop(moving, row.page, zone(event));
      }}
    >
      <button
        className="disclosure"
        type="button"
        aria-label={props.open ? "Collapse" : "Expand"}
        data-open={props.open ? "" : undefined}
        data-empty={row.children ? undefined : ""}
        onClick={() => props.onToggle(row.page)}
      >
        <Icon name="disclosure" size={16} />
      </button>
      <button
        className="rowMain"
        type="button"
        onClick={() => router.go({ kind: "page", id: row.page })}
      >
        <PageGlyph page={page} />
        <span className="rowTitle">{title(page) || "Untitled"}</span>
      </button>
      <span className="rowActions">
        <Menu.Root>
          <Menu.Trigger className="iconButton small" aria-label="Page actions">
            <Icon name="more" size={16} />
          </Menu.Trigger>
          <Menu.Portal>
            <Menu.Positioner className="positioner" side="bottom" align="start" sideOffset={4}>
              <Menu.Popup className="popup menu">
                <Menu.Item
                  className="menuItem"
                  onClick={() => pin({ page: row.page }).catch(shell.report)}
                >
                  Add to favorites
                </Menu.Item>
                <Menu.Item
                  className="menuItem danger"
                  onClick={() => trash({ id: row.page }).catch(shell.report)}
                >
                  Move to Trash
                </Menu.Item>
              </Menu.Popup>
            </Menu.Positioner>
          </Menu.Portal>
        </Menu.Root>
        <button
          className="iconButton small"
          type="button"
          aria-label="Add a page inside"
          title="Add a page inside"
          onClick={() => props.onAdd(row.page)}
        >
          <Icon name="new" size={16} />
        </button>
      </span>
    </div>
  );
});
