import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import {
  ChevronRight,
  ChevronsUpDown,
  FileText,
  House,
  Lock,
  MoreHorizontal,
  Plus,
  Search,
  ShieldCheck,
  Star,
  Users,
} from "lucide-react";
import {
  memo,
  useCallback,
  useMemo,
  useRef,
  useState,
  type DragEvent,
  type ReactElement,
} from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import { pinned, toggle } from "~local/pins";

import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Avatar, AvatarFallback } from "@/components/ui/avatar";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuGroup,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Kbd } from "@/components/ui/kbd";
import {
  Sidebar as Frame,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarMenu,
  SidebarMenuAction,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarMenuSkeleton,
  SidebarMenuSub,
  SidebarMenuSubButton,
  SidebarMenuSubItem,
} from "@/components/ui/sidebar";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

import {
  place,
  PAGE,
  spaceEditable,
  spaceWritable,
  spaceTitle,
  pageTitle,
  unsealed,
  type Drop,
  type Page,
  type Place,
  type Space,
} from "../../lib/workspace";
import { AddSheet } from "./keys";
import { router } from "./lib/client";
import type { Route } from "./lib/route";
import { Badge } from "./status";
import { useShell } from "./shell";
import { More, Region } from "./ui";
import { useLock } from "../../lib/hooks";

/** The drag of a page in the sidebar carries its id under this type. */
const pageType = "application/x-convex-embedded-notes-page";

/** How many pages of one level of a space's tree the sidebar asks for at a time. */

/** A space's tree actions, which every level of it shares. */
interface Actions {
  /** Whether this device writes what the space seals (`spaceEditable`): its rows add pages. */
  readonly editable: boolean;
  /** Whether this device's role writes in the space (`spaceWritable`): its rows move and trash. */
  readonly writable: boolean;
  readonly add: (parent: Id<"pages">) => void;
  readonly drag: (page: Id<"pages">) => void;
  /** A drop of the dragged page at `to`, `above` the pages over that place, which it must not be. */
  readonly drop: (to: Place, above: readonly Id<"pages">[]) => void;
}

/**
 * The sidebar, as Linear's: who is signed in at the top with search and New beside them, the
 * places (Home, this device's favorites), the spaces with their trees, and the sync glyph at the
 * foot. Trash is in the account's menu, beside Settings.
 */
export const Sidebar = memo(function Sidebar(props: { route: Route }): ReactElement {
  const shell = useShell();
  const { route } = props;
  return (
    <Frame variant="inset" aria-label="Workspace">
      <SidebarHeader className="flex-row items-center gap-1">
        <Account />
        <Tooltip>
          <TooltipTrigger
            render={<Button variant="ghost" size="icon-sm" aria-label="Search" />}
            onClick={shell.search}
          >
            <Search />
          </TooltipTrigger>
          <TooltipContent>
            Search <Kbd>⌘K</Kbd>
          </TooltipContent>
        </Tooltip>
        <Compose />
      </SidebarHeader>
      <SidebarContent>
        <SidebarGroup>
          <SidebarMenu>
            <SidebarMenuItem>
              <SidebarMenuButton
                isActive={route.kind === "home"}
                onClick={() => router.go({ kind: "home" })}
              >
                <House />
                <span>Home</span>
              </SidebarMenuButton>
            </SidebarMenuItem>
          </SidebarMenu>
        </SidebarGroup>
        <Region>
          <Favorites route={route} />
        </Region>
        <Spaces route={route} />
      </SidebarContent>
      <SidebarFooter className="flex-row">
        <Badge />
      </SidebarFooter>
    </Frame>
  );
});

/** Who is signed in, as Linear's workspace switcher: the avatar, the name, and its menu. */
function Account(): ReactElement {
  const { me } = useShell();
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<SidebarMenuButton className="min-w-0 flex-1 font-medium" />}>
        <Avatar size="sm">
          <AvatarFallback>{(Array.from(me.name.trim())[0] ?? "?").toUpperCase()}</AvatarFallback>
        </Avatar>
        <span className="truncate">{me.name}</span>
        <ChevronsUpDown className="ml-auto text-muted-foreground" />
      </DropdownMenuTrigger>
      <DropdownMenuContent className="w-48">
        <DropdownMenuGroup>
          <DropdownMenuItem onClick={() => router.go({ kind: "settings" })}>
            Settings
          </DropdownMenuItem>
          <DropdownMenuItem onClick={() => router.go({ kind: "trash" })}>Trash</DropdownMenuItem>
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** New: a space, or joining one by its code; a page is made inside its space. */
function Compose(): ReactElement {
  const shell = useShell();
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button variant="ghost" size="icon-sm" aria-label="New" />}>
        <Plus />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-44">
        <DropdownMenuGroup>
          <DropdownMenuItem onClick={shell.newSpace}>New space</DropdownMenuItem>
          <DropdownMenuItem onClick={shell.scanJoin}>Scan to join</DropdownMenuItem>
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

type Routed = { route: Route };

function active(route: Route, page: Id<"pages">): boolean {
  return route.kind === "page" && route.id === page;
}

/** This device's pinned pages: a local table, never replicated. */
function Favorites(props: Routed): ReactElement | null {
  const { results } = usePaginatedQuery(pinned, {}, { initialNumItems: PAGE });
  if (results.length === 0) return null;
  return (
    <SidebarGroup>
      <SidebarGroupLabel>Favorites</SidebarGroupLabel>
      <SidebarMenu>
        {results.map((page) => (
          <Region key={page._id}>
            <Linked page={page._id} active={active(props.route, page._id)} />
          </Region>
        ))}
      </SidebarMenu>
    </SidebarGroup>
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
    <SidebarMenuItem>
      <SidebarMenuButton
        isActive={props.active}
        onClick={() => router.go({ kind: "page", id: props.page })}
      >
        {answer.page.icon === undefined ? <Star /> : <span>{answer.page.icon}</span>}
        <span>{pageTitle(answer.page)}</span>
      </SidebarMenuButton>
    </SidebarMenuItem>
  );
}

/** The caller's spaces, each a section with its tree. */
function Spaces(props: Routed): ReactElement {
  const shell = useShell();
  const { results, status, loadMore } = usePaginatedQuery(
    api.spaces.list,
    {},
    { initialNumItems: PAGE },
  );
  return (
    <SidebarGroup>
      <SidebarGroupLabel>Spaces</SidebarGroupLabel>
      <SidebarMenu>
        {status === "LoadingFirstPage" ? (
          <SidebarMenuSkeleton showIcon />
        ) : results.length === 0 && status === "Exhausted" ? (
          <SidebarMenuItem>
            <SidebarMenuButton className="text-muted-foreground" onClick={shell.newSpace}>
              <Plus />
              <span>New space</span>
            </SidebarMenuButton>
          </SidebarMenuItem>
        ) : (
          results.map((space) =>
            space.name !== null && unsealed(space.name.name) === undefined ? (
              <LockedSpace key={space.space._id} />
            ) : (
              <SpaceSection key={space.space._id} space={space} route={props.route} />
            ),
          )
        )}
        <SidebarMenuItem>
          <More status={status} onMore={() => loadMore(PAGE)} />
        </SidebarMenuItem>
      </SidebarMenu>
    </SidebarGroup>
  );
}

/**
 * A sealed space whose name this browser holds no key to open (docs/spec/fields/sealed.yaml,
 * Delivered): its row says so, and on a locked browser offers to add it.
 */
function LockedSpace(): ReactElement {
  const lock = useLock();
  const [open, setOpen] = useState(false);
  return (
    <SidebarMenuItem>
      <SidebarMenuButton
        className="text-muted-foreground"
        disabled={lock.kind !== "locked"}
        onClick={() => setOpen(true)}
      >
        <Lock aria-label="Sealed" />
        <span>Locked</span>
      </SidebarMenuButton>
      <AddSheet open={open} onClose={() => setOpen(false)} />
    </SidebarMenuItem>
  );
}

/** One space: its row opens its pages, and shows its tree's top level under it. */
function SpaceSection(props: { space: Space } & Routed): ReactElement {
  const { space, route } = props;
  const shell = useShell();
  const id = space.space._id;
  const sealed = space.space.kind === "private";
  const create = useMutation(api.pages.create);
  const move = useMutation(api.pages.move);
  const editable = spaceEditable(space, useLock());
  const writable = spaceWritable(space);
  const opened = useQuery(api.pages.get, route.kind === "page" ? { id: route.id } : "skip");
  const here = route.kind === "space" && route.id === id;
  const inside = here || (route.kind === "page" && opened?.page.space === id);
  const [open, setOpen] = useState(inside);
  // Opening a page in the space opens its tree once, in the render that sees it; the person may
  // close it again while inside.
  const [was, setWas] = useState(inside);
  if (was !== inside) {
    setWas(inside);
    if (inside) setOpen(true);
  }
  // The page a drag carries, from its start to its drop: only this space's rows set it.
  const dragged = useRef<Id<"pages"> | null>(null);
  const add = useCallback(
    (parent: Id<"pages"> | null): void => {
      create({
        space: id,
        parent,
        after: null,
        title: "",
      }).then((page) => router.go({ kind: "page", id: page }), shell.report);
    },
    [create, id, shell],
  );
  const actions = useMemo<Actions>(
    () => ({
      editable,
      writable,
      add,
      drag: (page) => {
        dragged.current = page;
      },
      drop: (to, above) => {
        const page = dragged.current;
        dragged.current = null;
        if (page === null || page === to.parent || page === to.after || above.includes(page))
          return;
        move({ id: page, ...to }).catch(shell.report);
      },
    }),
    [add, editable, move, shell, writable],
  );
  const Glyph = sealed ? ShieldCheck : Users;
  return (
    <Collapsible open={open} onOpenChange={setOpen} render={<SidebarMenuItem />}>
      <SidebarMenuButton isActive={here} onClick={() => router.go({ kind: "space", id })}>
        <Glyph aria-label={sealed ? "Sealed" : "Shared"} />
        <span>{spaceTitle(space)}</span>
      </SidebarMenuButton>
      <SpaceMenu
        space={space}
        onAdd={() => add(null)}
        onEnd={() => {
          if (inside) router.go({ kind: "home" });
        }}
      />
      <CollapsibleTrigger
        render={
          <SidebarMenuAction
            className="right-auto left-1 bg-sidebar opacity-0 group-hover/menu-item:opacity-100 focus-visible:opacity-100 data-panel-open:rotate-90"
            aria-label={open ? "Hide pages" : "Show pages"}
          />
        }
      >
        <ChevronRight />
      </CollapsibleTrigger>
      <CollapsibleContent>
        <SidebarMenuSub>
          <Level space={id} parent={null} above={top} route={route} actions={actions} />
        </SidebarMenuSub>
      </CollapsibleContent>
    </Collapsible>
  );
}

const top: readonly Id<"pages">[] = [];

/**
 * One level of a space's tree, a page of it at a time: the pages under `parent` (the top level
 * when null) in their order, `above` the pages over them, the topmost first.
 */
function Level(
  props: {
    space: Id<"spaces">;
    parent: Id<"pages"> | null;
    above: readonly Id<"pages">[];
    actions: Actions;
  } & Routed,
): ReactElement | null {
  const { results, status, loadMore } = usePaginatedQuery(
    api.pages.children,
    { space: props.space, parent: props.parent },
    { initialNumItems: PAGE },
  );
  const depth = props.above.length;
  if (status === "LoadingFirstPage") return null;
  if (results.length === 0 && status === "Exhausted")
    return depth === 0 ? null : (
      <SidebarMenuSubItem>
        <span
          className="block py-1 text-xs text-muted-foreground"
          style={{ paddingInlineStart: 8 + depth * 12 }}
        >
          No pages inside
        </span>
      </SidebarMenuSubItem>
    );
  return (
    <>
      {results.map((page, at) => (
        <TreeRow
          key={page._id}
          page={page}
          previous={results[at - 1]?._id ?? null}
          above={props.above}
          route={props.route}
          actions={props.actions}
        />
      ))}
      {status === "Exhausted" ? null : (
        <SidebarMenuSubItem>
          <SidebarMenuSubButton
            render={<button type="button" />}
            className="text-muted-foreground"
            style={{ paddingInlineStart: 8 + depth * 12 }}
            aria-busy={status === "LoadingMore"}
            onClick={() => {
              if (status === "CanLoadMore") loadMore(PAGE);
            }}
          >
            <span>More pages</span>
          </SidebarMenuSubButton>
        </SidebarMenuSubItem>
      )}
    </>
  );
}

/**
 * A space's actions: a page in it, sharing it, and ending it for the caller, an owner deleting
 * it for everyone and a member leaving it, behind a confirmation that names it.
 */
function SpaceMenu(props: { space: Space; onAdd: () => void; onEnd: () => void }): ReactElement {
  const shell = useShell();
  const [ending, setEnding] = useState(false);
  const remove = useMutation(api.spaces.remove);
  const leave = useMutation(api.members.remove);
  const { member, space } = props.space;
  const owner = member.role === "owner";
  const lock = useLock();
  const editable = spaceEditable(props.space, lock);
  const end = (): void => {
    setEnding(false);
    props.onEnd();
    (owner ? remove({ id: space._id }) : leave({ id: member._id })).catch(shell.report);
  };
  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger render={<SidebarMenuAction showOnHover aria-label="Space actions" />}>
          <MoreHorizontal />
        </DropdownMenuTrigger>
        <DropdownMenuContent side="right" align="start" className="w-44">
          <DropdownMenuGroup>
            {editable ? <DropdownMenuItem onClick={props.onAdd}>New page</DropdownMenuItem> : null}
            <DropdownMenuItem onClick={() => shell.share(space._id)}>Share space</DropdownMenuItem>
          </DropdownMenuGroup>
          {lock.kind === "locked" ? null : (
            <>
              <DropdownMenuSeparator />
              <DropdownMenuGroup>
                <DropdownMenuItem variant="destructive" onClick={() => setEnding(true)}>
                  {owner ? "Delete space" : "Leave space"}
                </DropdownMenuItem>
              </DropdownMenuGroup>
            </>
          )}
        </DropdownMenuContent>
      </DropdownMenu>
      <AlertDialog open={ending} onOpenChange={setEnding}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {owner ? "Delete" : "Leave"} “{spaceTitle(props.space)}
              ”?
            </AlertDialogTitle>
            <AlertDialogDescription>
              {owner
                ? "Its pages, comments and files are deleted for everyone in it, right away. This can't be undone."
                : "Its pages leave your devices, and you stop getting its changes. An owner can invite you back."}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction variant="destructive" onClick={end}>
              {owner ? "Delete" : "Leave"}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

/** Which third of a row a drag is over: the top before it, the bottom after it, the middle inside. */
function zone(event: DragEvent<HTMLElement>): Drop {
  const rect = event.currentTarget.getBoundingClientRect();
  const y = (event.clientY - rect.top) / rect.height;
  return y < 0.3 ? "before" : y > 0.7 ? "after" : "inside";
}

/** A favorite toggle's label, read only while the menu that shows it is open. */
function Favorite(props: { page: Id<"pages"> }): string {
  const { results } = usePaginatedQuery(pinned, {}, { initialNumItems: PAGE });
  return results.some((pin) => pin._id === props.page)
    ? "Remove from favorites"
    : "Add to favorites";
}

/**
 * One page of a space's tree: a drag moves it, its context menu holds its actions, and its
 * chevron shows the level under it.
 */
const TreeRow = memo(function TreeRow(
  props: {
    page: Page;
    /** The sibling shown before it, which a drop before it goes after. */
    previous: Id<"pages"> | null;
    above: readonly Id<"pages">[];
    actions: Actions;
  } & Routed,
): ReactElement {
  const { page, actions } = props;
  const shell = useShell();
  const trash = useMutation(api.pages.trash);
  const pin = useMutation(toggle);
  const [open, setOpen] = useState(false);
  const depth = props.above.length;
  const under = useMemo(() => [...props.above, page._id], [props.above, page._id]);
  return (
    <>
      <SidebarMenuSubItem>
        <button
          type="button"
          className="absolute top-1.5 z-10 flex size-4 items-center justify-center rounded-sm text-muted-foreground hover:bg-sidebar-accent"
          style={{ insetInlineStart: depth * 12 - 10 }}
          aria-label={open ? "Hide pages inside" : "Show pages inside"}
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          <ChevronRight className={open ? "size-3 rotate-90" : "size-3"} />
        </button>
        <ContextMenu>
          <ContextMenuTrigger
            render={
              <SidebarMenuSubButton
                render={<button type="button" />}
                isActive={active(props.route, page._id)}
                style={{ paddingInlineStart: 8 + depth * 12 }}
                draggable={actions.writable}
                onClick={() => router.go({ kind: "page", id: page._id })}
                onDragStart={(event) => {
                  event.dataTransfer.setData(pageType, page._id);
                  event.dataTransfer.effectAllowed = "move";
                  actions.drag(page._id);
                }}
                onDragOver={(event) => {
                  if (!actions.writable || !event.dataTransfer.types.includes(pageType)) return;
                  event.preventDefault();
                  event.dataTransfer.dropEffect = "move";
                }}
                onDrop={(event) => {
                  event.preventDefault();
                  const where = zone(event);
                  actions.drop(
                    place(page, props.previous, where),
                    where === "inside" ? under : props.above,
                  );
                }}
              />
            }
          >
            {page.icon === undefined ? (
              <FileText className="text-muted-foreground" />
            ) : (
              <span>{page.icon}</span>
            )}
            <span>{pageTitle(page)}</span>
          </ContextMenuTrigger>
          <ContextMenuContent className="w-48">
            <ContextMenuGroup>
              {actions.editable ? (
                <ContextMenuItem onClick={() => actions.add(page._id)}>
                  Add a page inside
                </ContextMenuItem>
              ) : null}
              <ContextMenuItem onClick={() => pin({ page: page._id }).catch(shell.report)}>
                <Favorite page={page._id} />
              </ContextMenuItem>
            </ContextMenuGroup>
            {actions.writable ? (
              <>
                <ContextMenuSeparator />
                <ContextMenuGroup>
                  <ContextMenuItem
                    variant="destructive"
                    onClick={() => trash({ id: page._id }).catch(shell.report)}
                  >
                    Move to Trash
                  </ContextMenuItem>
                </ContextMenuGroup>
              </>
            ) : null}
          </ContextMenuContent>
        </ContextMenu>
      </SidebarMenuSubItem>
      {open ? (
        <Level
          space={page.space}
          parent={page._id}
          above={under}
          route={props.route}
          actions={actions}
        />
      ) : null}
    </>
  );
});
