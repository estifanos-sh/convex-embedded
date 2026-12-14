import { useAuthActions } from "@convex-dev/auth/react";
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
  useEffect,
  useLayoutEffect,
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
  SidebarMenuBadge,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarMenuSkeleton,
  SidebarMenuSub,
  SidebarMenuSubButton,
  SidebarMenuSubItem,
} from "@/components/ui/sidebar";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

import {
  spaceName,
  title,
  Tree,
  unsealed,
  type Drop,
  type Page,
  type Space,
} from "../../lib/workspace";
import { AddSheet, useLock } from "./keys";
import { router } from "./lib/client";
import type { Route } from "./lib/route";
import { Badge } from "./status";
import { useShell } from "./shell";
import { Banner, Region, unheld, type Failure } from "./ui";

/** How many pages of a space's tree one page of `pages:list` loads. */
const PAGE = 64;

/** The drag of a page in the sidebar carries its id under this type. */
const pageType = "application/x-convex-embedded-notes-page";

/** No page tree hides its subpages: a space's pages show whole once it is open. */
const shown: ReadonlySet<Id<"pages">> = new Set();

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
        <Region fallback={quiet}>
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
  const { signOut } = useAuthActions();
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
          <DropdownMenuItem onClick={() => void signOut()}>Sign out</DropdownMenuItem>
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

/** A device-wide list that reads a private page this device cannot open yet shows nothing. */
function quiet(failure: Failure): ReactElement | null {
  return unheld(failure) ? null : <Banner failure={failure} />;
}

type Routed = { route: Route };

function active(route: Route, page: Id<"pages">): boolean {
  return route.kind === "page" && route.id === page;
}

/** This device's pinned pages: a local table, never replicated. */
function Favorites(props: Routed): ReactElement | null {
  const { results } = usePaginatedQuery(pinned, {}, { initialNumItems: 32 });
  if (results.length === 0) return null;
  return (
    <SidebarGroup>
      <SidebarGroupLabel>Favorites</SidebarGroupLabel>
      <SidebarMenu>
        {results.map((page) => (
          <Region key={page._id} fallback={quiet}>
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
        <span>{title(answer.page) || "Untitled"}</span>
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
    { initialNumItems: 32 },
  );
  useEffect(() => {
    if (status === "CanLoadMore") loadMore(32);
  }, [status, loadMore]);
  return (
    <SidebarGroup>
      <SidebarGroupLabel>Spaces</SidebarGroupLabel>
      <SidebarMenu>
        {status === "LoadingFirstPage" ? (
          <SidebarMenuSkeleton showIcon />
        ) : results.length === 0 ? (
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

/** One space: its row opens its pages, and shows them under it. */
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
  const create = useMutation(api.pages.create);
  const move = useMutation(api.pages.move);
  const byId = useMemo(
    () => new Map(pages.results.map((page) => [page._id, page] as const)),
    [pages.results],
  );
  const tree = useMemo(() => new Tree(space.space.pages, byId, shown), [space.space.pages, byId]);
  const here = route.kind === "space" && route.id === id;
  const inside = here || (route.kind === "page" && byId.has(route.id));
  const [open, setOpen] = useState(inside);
  // Opening a page in the space opens its tree once, in the render that sees it; the person may
  // close it again while inside.
  const [was, setWas] = useState(inside);
  if (was !== inside) {
    setWas(inside);
    if (inside) setOpen(true);
  }
  const count = pages.results.length;
  // A row's actions keep one identity across a title edit, so only the edited row renders; a drop
  // reads the tree as it is when it lands.
  const current = useRef(tree);
  useLayoutEffect(() => {
    current.current = tree;
  }, [tree]);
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
  const drop = useCallback(
    (carried: string, target: Id<"pages">, where: Drop): void => {
      const page = current.current.rows.find((row) => row.page === carried)?.page;
      if (page === undefined) return;
      const to = current.current.moved(page, target, where);
      if (to === undefined) return;
      move({ id: page, ...to }).catch(shell.report);
    },
    [move, shell],
  );
  const Glyph = sealed ? ShieldCheck : Users;
  return (
    <Collapsible open={open} onOpenChange={setOpen} render={<SidebarMenuItem />}>
      <SidebarMenuButton isActive={here} onClick={() => router.go({ kind: "space", id })}>
        <Glyph aria-label={sealed ? "Sealed" : "Shared"} />
        <span>{spaceName(space) || "Untitled space"}</span>
      </SidebarMenuButton>
      {pages.status === "Exhausted" && count > 0 ? (
        <SidebarMenuBadge className="group-focus-within/menu-item:hidden group-hover/menu-item:hidden max-md:hidden">
          {count}
        </SidebarMenuBadge>
      ) : null}
      <SpaceMenu
        space={space}
        onAdd={() => add(null)}
        onEnd={() => {
          if (inside) router.go({ kind: "home" });
        }}
      />
      {tree.rows.length === 0 ? null : (
        <>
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
              {tree.rows.map((row) =>
                row.row === undefined ? null : (
                  <TreeRow
                    key={row.page}
                    page={row.row}
                    depth={row.depth}
                    active={active(route, row.page)}
                    onAdd={add}
                    onDrop={drop}
                  />
                ),
              )}
            </SidebarMenuSub>
          </CollapsibleContent>
        </>
      )}
    </Collapsible>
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
            {member.role === "viewer" ? null : (
              <DropdownMenuItem onClick={props.onAdd}>New page</DropdownMenuItem>
            )}
            <DropdownMenuItem onClick={() => shell.share(space._id)}>Share space</DropdownMenuItem>
          </DropdownMenuGroup>
          <DropdownMenuSeparator />
          <DropdownMenuGroup>
            <DropdownMenuItem variant="destructive" onClick={() => setEnding(true)}>
              {owner ? "Delete space" : "Leave space"}
            </DropdownMenuItem>
          </DropdownMenuGroup>
        </DropdownMenuContent>
      </DropdownMenu>
      <AlertDialog open={ending} onOpenChange={setEnding}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {owner ? "Delete" : "Leave"} “{spaceName(props.space) || "Untitled space"}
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
  const { results } = usePaginatedQuery(pinned, {}, { initialNumItems: 32 });
  return results.some((pin) => pin._id === props.page)
    ? "Remove from favorites"
    : "Add to favorites";
}

/** One page of a space's tree: a drag moves it, and its context menu holds its actions. */
const TreeRow = memo(function TreeRow(props: {
  page: Page;
  depth: number;
  active: boolean;
  onAdd: (parent: Id<"pages">) => void;
  /** A drop of the page a drag carries, by the id its data names; the space decodes it. */
  onDrop: (carried: string, target: Id<"pages">, where: Drop) => void;
}): ReactElement {
  const { page } = props;
  const shell = useShell();
  const trash = useMutation(api.pages.trash);
  const pin = useMutation(toggle);
  return (
    <SidebarMenuSubItem>
      <ContextMenu>
        <ContextMenuTrigger
          render={
            <SidebarMenuSubButton
              render={<button type="button" />}
              isActive={props.active}
              style={{ paddingInlineStart: 8 + props.depth * 12 }}
              draggable
              onClick={() => router.go({ kind: "page", id: page._id })}
              onDragStart={(event) => {
                event.dataTransfer.setData(pageType, page._id);
                event.dataTransfer.effectAllowed = "move";
              }}
              onDragOver={(event) => {
                if (!event.dataTransfer.types.includes(pageType)) return;
                event.preventDefault();
                event.dataTransfer.dropEffect = "move";
              }}
              onDrop={(event) => {
                event.preventDefault();
                props.onDrop(event.dataTransfer.getData(pageType), page._id, zone(event));
              }}
            />
          }
        >
          {page.icon === undefined ? (
            <FileText className="text-muted-foreground" />
          ) : (
            <span>{page.icon}</span>
          )}
          <span>{title(page) || "Untitled"}</span>
        </ContextMenuTrigger>
        <ContextMenuContent className="w-48">
          <ContextMenuGroup>
            <ContextMenuItem onClick={() => props.onAdd(page._id)}>
              Add a page inside
            </ContextMenuItem>
            <ContextMenuItem onClick={() => pin({ page: page._id }).catch(shell.report)}>
              <Favorite page={page._id} />
            </ContextMenuItem>
          </ContextMenuGroup>
          <ContextMenuSeparator />
          <ContextMenuGroup>
            <ContextMenuItem
              variant="destructive"
              onClick={() => trash({ id: page._id }).catch(shell.report)}
            >
              Move to Trash
            </ContextMenuItem>
          </ContextMenuGroup>
        </ContextMenuContent>
      </ContextMenu>
    </SidebarMenuSubItem>
  );
});
