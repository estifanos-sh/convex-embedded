import { useAuthActions } from "@convex-dev/auth/react";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import {
  ChevronRight,
  ChevronsUpDown,
  House,
  MoreHorizontal,
  Plus,
  Search,
  ShieldCheck,
  Star,
  Users,
} from "lucide-react";
import { memo, useEffect, useMemo, useState, type DragEvent, type ReactElement } from "react";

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
  SidebarGroupAction,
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

import { title, Tree, type Drop, type Page, type Space } from "../../lib/workspace";
import { router } from "./lib/client";
import type { Route } from "./lib/route";
import { SpaceName } from "./space-name";
import { Badge } from "./status";
import { useShell } from "./shell";
import { Banner, Region, SealedRow, unheld, type Failure } from "./ui";

/** How many pages of a space's tree one page of `pages:list` loads. */
const PAGE = 64;

/** The drag of a page in the sidebar carries its id under this type. */
const pageType = "application/x-convex-embedded-notes-page";

/** No page tree hides its subpages: a space's pages show whole once it is open. */
const shown: ReadonlySet<Id<"pages">> = new Set();

/**
 * The sidebar, as Linear's: who is signed in at the top with search and New beside them, the
 * places (Home, this device's favorites), the spaces with their trees, and the sync glyph at the
 * foot. Trash is in Settings, as on mobile.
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
          <DropdownMenuItem onClick={() => void signOut()}>Sign out</DropdownMenuItem>
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** New, as the mobile apps' compose menu: a page in one of the spaces, a space, or joining one. */
function Compose(): ReactElement {
  const shell = useShell();
  const { results } = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 32 });
  const create = useMutation(api.pages.create);
  const add = (space: Space): void => {
    create({
      space: space.space._id,
      parent: null,
      after: null,
      title: "",
      ...(space.space.kind === "private" ? { sealed: "" } : {}),
    }).then((page) => router.go({ kind: "page", id: page }), shell.report);
  };
  const writable = results.filter((space) => space.member.role !== "viewer");
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button variant="ghost" size="icon-sm" aria-label="New" />}>
        <Plus />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-56">
        {writable.length === 0 ? null : (
          <>
            <DropdownMenuGroup>
              {writable.map((space) => (
                <DropdownMenuItem key={space.space._id} onClick={() => add(space)}>
                  <span className="truncate">
                    New page in <SpaceName space={space} />
                  </span>
                </DropdownMenuItem>
              ))}
            </DropdownMenuGroup>
            <DropdownMenuSeparator />
          </>
        )}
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
      <SidebarGroupAction aria-label="New space" title="New space" onClick={shell.newSpace}>
        <Plus />
      </SidebarGroupAction>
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
      </SidebarMenu>
    </SidebarGroup>
  );
}

/** A sealed space this browser cannot open yet: its name is sealed with its pages. */
function LockedSpace(): ReactElement {
  return (
    <SidebarMenuItem>
      <SidebarMenuButton aria-disabled className="text-muted-foreground">
        <ShieldCheck />
        <span>Sealed space</span>
      </SidebarMenuButton>
    </SidebarMenuItem>
  );
}

/** One space: its row opens its home page and shows its pages under it. */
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
  const home = space.space.home;
  const inside = route.kind === "page" && (route.id === home || byId.has(route.id));
  const [open, setOpen] = useState(inside);
  useEffect(() => {
    if (inside) setOpen(true);
  }, [inside]);
  const count = pages.results.filter((page) => page._id !== home).length;
  const add = (parent: Id<"pages"> | null): void => {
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
    move({ id: page, ...to }).catch(shell.report);
  };
  const Glyph = sealed ? ShieldCheck : Users;
  return (
    <Collapsible open={open} onOpenChange={setOpen} render={<SidebarMenuItem />}>
      <SidebarMenuButton
        isActive={home !== undefined && active(route, home)}
        onClick={() => {
          if (home !== undefined) router.go({ kind: "page", id: home });
        }}
      >
        <Glyph aria-label={sealed ? "Sealed" : "Shared"} />
        <span>
          <SpaceName space={space} />
        </span>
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
              {owner ? "Delete" : "Leave"} “<SpaceName space={props.space} />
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

/** A page id carried by a drag, once it is one this sidebar started. */
function dragged(event: DragEvent<HTMLElement>): Id<"pages"> | undefined {
  const text = event.dataTransfer.getData(pageType);
  return carried(text) ? text : undefined;
}

function carried(text: string): text is Id<"pages"> {
  return text !== "";
}

/** One page of a space's tree: a drag moves it, and its context menu holds its actions. */
const TreeRow = memo(function TreeRow(props: {
  page: Page;
  depth: number;
  active: boolean;
  onAdd: (parent: Id<"pages">) => void;
  onDrop: (page: Id<"pages">, target: Id<"pages">, where: Drop) => void;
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
                const moving = dragged(event);
                if (moving !== undefined) props.onDrop(moving, page._id, zone(event));
              }}
            />
          }
        >
          {page.icon === undefined ? null : <span>{page.icon}</span>}
          <span>{title(page) || "Untitled"}</span>
        </ContextMenuTrigger>
        <ContextMenuContent className="w-48">
          <ContextMenuGroup>
            <ContextMenuItem onClick={() => props.onAdd(page._id)}>
              Add a page inside
            </ContextMenuItem>
            <ContextMenuItem onClick={() => pin({ page: page._id }).catch(shell.report)}>
              Add to favorites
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
