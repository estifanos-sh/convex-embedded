import type { EmbeddedRevision } from "@estifanos-sh/convex-embedded/browser";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import {
  FileText,
  History,
  Lock,
  MessageSquare,
  MoreHorizontal,
  Plus,
  ShieldCheck,
  Trash2,
  TriangleAlert,
  Users,
  X,
  type LucideIcon,
} from "lucide-react";
import {
  Fragment,
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactElement,
  type ReactNode,
} from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import { pinned, toggle } from "~local/pins";
import { list as recentList, visit } from "~local/recent";

import { Alert, AlertAction, AlertDescription } from "@/components/ui/alert";
import { Badge as ShadBadge } from "@/components/ui/badge";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@/components/ui/breadcrumb";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Kbd } from "@/components/ui/kbd";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Separator } from "@/components/ui/separator";
import { SidebarTrigger } from "@/components/ui/sidebar";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";

import { ancestors, spaceName, title as named, unsealed, type Space } from "../../lib/workspace";
import type { Title } from "../../lib/title";
import { Signal } from "../../lib/signal";
import { Comments } from "./comments";
// Imported, not `lazy`: under TanStack Redact 0.2.1 a lazy memo component re-rendered by its
// parent in the same flush as its own update drops that update.
import EditorPane, { type EditorPaneHandle } from "./editor-pane";
import { History as HistoryPanel, reason } from "./history";
import { AddNotice, AddSheet, useLock } from "./keys";
import type { EditorStatus, Stroke, UploadNotice } from "./lib/body";
import { held, router, titles } from "./lib/client";
import { Line } from "./line";
import { FirstSpace } from "./new-space";
import { PageLine, SpaceList, write } from "./space-list";
import { Badge } from "./status";
import { Together } from "./together";
import { useShell } from "./shell";
import { ago, Banner, Empty, Loading, Region, refused, SealedRow, when } from "./ui";

const ICONS = [
  "📄",
  "📝",
  "📚",
  "🗂️",
  "📌",
  "💡",
  "✅",
  "🚀",
  "🎯",
  "🧭",
  "🗓️",
  "🔒",
  "🌱",
  "⭐",
  "🧪",
  "🎨",
];

/** The page's surface beside the list: its bar over its scrolling column. */
const canvas = "relative flex h-full min-w-0 flex-1 flex-col";

/** The page's column: its title, its line and its text, at a reading measure. */
const column = "mx-auto w-full max-w-3xl px-12 pt-6 pb-[40vh] max-md:px-5 max-md:pt-3";

/** The open page, or what stands in its place: loading, gone, or locked. */
/** The editor's stand-in while its first page loads, one element so the memoized editor keeps it. */
const loading = <Loading />;

export function PageView(props: { id: Id<"pages"> }): ReactElement {
  return (
    <Region
      key={props.id}
      fallback={(failure, retry) => (
        <div className={canvas}>
          <TopBar crumbs={[]} />
          <div className={column}>
            {failure.code === "EMBEDDED_SEALED" ? (
              <SealedRow failure={failure} locked={false} />
            ) : (
              <Banner failure={failure} action={{ label: "Retry", run: retry }} />
            )}
          </div>
        </div>
      )}
    >
      <Load id={props.id} />
    </Region>
  );
}

/**
 * A page whose title this browser holds no key to open: its envelope reads in place
 * (docs/spec/fields/sealed.yaml, Delivered), so the page says it is sealed and opens nothing.
 */
function Locked(): ReactElement {
  const lock = useLock();
  return (
    <div className={canvas}>
      <TopBar crumbs={[]} />
      <div className={column}>
        {lock.kind === "locked" ? (
          <AddNotice text="This page is sealed. It opens here once a device that opens your sealed spaces adds this browser." />
        ) : (
          <Alert>
            <ShieldCheck />
            <AlertDescription>Sealed. It opens here once its key arrives.</AlertDescription>
          </Alert>
        )}
      </div>
    </div>
  );
}

function Load(props: { id: Id<"pages"> }): ReactElement {
  const answer = useQuery(api.pages.get, { id: props.id });
  // A page's editor and title write plain or sealed by its space's kind, so they wait for it: a
  // guess would write a private page in plaintext.
  const space = useQuery(api.spaces.get, answer ? { id: answer.page.space } : "skip");
  const opened = answer && unsealed(answer.page.title) !== undefined ? answer.page : undefined;
  // The title's binding is the owner's, opened once its page reads; render only reads it.
  useEffect(() => {
    if (opened !== undefined) titles.open(opened._id, opened.space, named(opened));
  }, [opened]);
  const title = useSyncExternalStore(titles.held.subscribe, () => titles.held.get().get(props.id));
  if (answer === null)
    return (
      <div className={canvas}>
        <TopBar crumbs={[]} />
        <Empty
          title="This page isn't here"
          body="It was deleted, or you're no longer a member of its space."
        >
          <Button variant="outline" onClick={() => router.go({ kind: "home" })}>
            Go to Home
          </Button>
        </Empty>
      </div>
    );
  if (answer === undefined || space === undefined || (opened !== undefined && title === undefined))
    return (
      <div className={canvas}>
        <TopBar crumbs={[]} />
        <Loading />
      </div>
    );
  if (opened === undefined || title === undefined) return <Locked />;
  return (
    <Opened
      id={opened._id}
      icon={opened.icon}
      trashed={opened.trashedAt !== undefined}
      meta={answer.meta}
      space={space}
      title={title}
    />
  );
}

/**
 * A space's pages, the last edited first, under its name with Share and New page; a space with
 * none yet, as a new one, says so and offers New page.
 */
export function SpaceView(props: { id: Id<"spaces"> }): ReactElement {
  const shell = useShell();
  const answer = useQuery(api.spaces.get, { id: props.id });
  const pages = usePaginatedQuery(api.pages.list, { space: props.id }, { initialNumItems: 64 });
  const { status, loadMore } = pages;
  useEffect(() => {
    if (status === "CanLoadMore") loadMore(64);
  }, [status, loadMore]);
  if (answer === undefined)
    return (
      <div className={canvas}>
        <TopBar crumbs={[]} />
        <Loading />
      </div>
    );
  const editable = answer.member.role !== "viewer";
  const add = (): void => {
    write(props.id).catch(shell.report);
  };
  return (
    <div className={canvas}>
      <TopBar crumbs={[]} title={spaceName(answer) || "Untitled space"}>
        <>
          <Button variant="ghost" size="sm" onClick={() => shell.share(props.id)}>
            Share
          </Button>
          {editable ? (
            <Button size="sm" onClick={add}>
              <Plus />
              New page
            </Button>
          ) : null}
        </>
      </TopBar>
      <div className="min-h-0 flex-1 overflow-auto">
        <div className="mx-auto flex w-full max-w-3xl flex-col px-3 pt-2 pb-24">
          {status === "LoadingFirstPage" ? (
            <Loading />
          ) : pages.results.length === 0 ? (
            <Empty
              title="No pages yet"
              body={
                editable
                  ? "New page starts one, and everyone in the space sees it."
                  : "Pages appear here once a member writes one."
              }
            >
              {editable ? (
                <Button variant="outline" onClick={add}>
                  New page
                </Button>
              ) : undefined}
            </Empty>
          ) : (
            pages.results.map((page) => (
              <Region key={page._id} fallback={() => null}>
                <PageLine page={page} open={false} />
              </Region>
            ))
          )}
        </div>
      </div>
    </div>
  );
}

type Meta = { tags: string[]; locked?: boolean } | null;

/**
 * A page whose row has landed: its bar, its canvas and its inspector. It takes what it shows of the
 * row, never the row: a title keystroke answers `pages:get` anew, and the title is its binding's
 * to show, so the keystroke renders the title field alone.
 */
const Opened = memo(function Opened(props: {
  id: Id<"pages">;
  icon: string | undefined;
  trashed: boolean;
  meta: Meta;
  space: Space;
  title: Title;
}): ReactElement {
  const { id, meta, space, title } = props;
  const shell = useShell();
  useEffect(() => {
    const show = (): void => {
      document.title = title.draft || "Untitled";
    };
    show();
    return title.subscribe(show);
  }, [title]);
  const sealed = space.space.kind === "private";
  const [viewing, setViewing] = useState<EmbeddedRevision | null>(null);
  const [reopen, setReopen] = useState(0);
  const [status] = useState(() => new Signal<EditorStatus | null>(null));
  const editor = useRef<EditorPaneHandle | null>(null);
  const record = useMutation(visit);
  useEffect(() => {
    held.hold(id);
    record({ page: id, at: Date.now() }).catch(() => undefined);
  }, [id, record]);
  useRefusals(id, title);
  const now = Date.now();
  const crumbs = useCrumbs(id, space);
  const home = space.space._id;
  const onUpload = useCallback(
    (notice: UploadNotice) => {
      if (notice.phase === "failed")
        shell.toast({ text: `${notice.fileName} could not be stored.`, tone: "refused" });
    },
    [shell],
  );
  const reportError = useCallback(
    (message: string) => shell.toast({ text: message, tone: "refused" }),
    [shell],
  );
  const enter = useCallback(() => editor.current?.focus(), []);
  const key = useCallback((stroke: Stroke) => editor.current?.hold(stroke) === true, []);
  const restore = useMutation(api.pages.restore);
  return (
    <div className="flex h-full min-h-0">
      {shell.compact || shell.inspector === "comments" ? null : (
        <Region fallback={() => null}>
          <SpaceList space={home} open={id} />
        </Region>
      )}
      <div className={canvas}>
        <TopBar crumbs={crumbs}>
          <PageActions
            id={id}
            meta={meta}
            space={home}
            sealed={sealed}
            editable={space.member.role !== "viewer"}
          />
        </TopBar>
        <div className="min-h-0 flex-1 overflow-auto">
          <article className={cn(column, "group/page relative")}>
            {props.trashed ? (
              <Alert className="mb-4">
                <Trash2 />
                <AlertDescription>This page is in Trash.</AlertDescription>
                <AlertAction>
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => restore({ id }).catch(shell.report)}
                  >
                    Restore
                  </Button>
                </AlertAction>
              </Alert>
            ) : null}
            <PageIcon id={id} icon={props.icon} />
            <TitleField id={id} title={title} onEnter={enter} onKey={key} />
            <Properties
              id={id}
              meta={meta}
              sealed={sealed}
              editable={space.member.role !== "viewer"}
            />
            <Together space={home} />
            <Saving status={status} />
            <EditorPane
              ref={editor}
              key={`${id}:${reopen}`}
              space={home}
              documentId={id}
              empty={loading}
              reopenNonce={reopen}
              reportError={reportError}
              status={status}
              onUpload={onUpload}
            />
          </article>
        </div>
        {shell.inspector === "history" ? (
          <HistoryPanel
            page={id}
            sealed={sealed}
            now={now}
            selected={viewing}
            onSelect={setViewing}
            onRestored={() => setReopen((at) => at + 1)}
            onClose={() => {
              setViewing(null);
              shell.inspect(null);
            }}
          />
        ) : null}
      </div>
      {shell.inspector === "comments" ? (
        <Comments
          page={id}
          space={home}
          sealed={sealed}
          me={shell.me.user}
          now={now}
          onClose={() => shell.inspect(null)}
        />
      ) : null}
    </div>
  );
});

/** The write state under the title: a failed save, said once, never a spinner per keystroke. */
function Saving(props: { status: Signal<EditorStatus | null> }): ReactElement | null {
  const error = useSyncExternalStore(props.status.subscribe, () => {
    const status = props.status.get();
    return status?.kind === "failed" ? status.error : null;
  });
  if (error === null) return null;
  return <Banner failure={refused(error.code)} />;
}

/**
 * Watches the page's revisions for a write the deployment refused after this page opened, and
 * says so once, with History one tap away: the device keeps it as a `rejected` revision.
 */
function useRefusals(page: Id<"pages">, title: Title): void {
  const shell = useShell();
  const listed = useQuery(api.rev.list, {
    id: page,
    paginationOpts: { cursor: null, numItems: 16 },
  });
  const seen = useRef<Set<string> | null>(null);
  useEffect(() => {
    if (listed === undefined) return;
    const refused = listed.page.filter((revision) => revision.origin === "rejected");
    if (seen.current === null) {
      seen.current = new Set(refused.map((revision) => revision.revId));
      return;
    }
    for (const revision of refused) {
      if (seen.current.has(revision.revId)) continue;
      seen.current.add(revision.revId);
      shell.toast({
        tone: "refused",
        text: `Your edit to ${title.draft || "Untitled"} wasn't saved: ${reason(revision)}. It's kept in the page's history.`,
        action: { label: "Review", run: () => shell.inspect("history") },
      });
    }
  }, [listed, shell, title]);
}

type Crumb = { readonly id: Id<"pages">; readonly icon?: string; readonly title: string };

type Crumbs = { space: Space | null; pages: Crumb[] };

function useCrumbs(page: Id<"pages">, space: Space): Crumbs {
  const nodes = space.space.pages;
  const chain = useMemo(() => ancestors(nodes, page), [nodes, page]);
  // The bar shows the pages above this one; its own title is the title field's.
  return { space, pages: [...chain.map((id) => ({ id, title: "" })), { id: page, title: "" }] };
}

/** The bar over the canvas: the sidebar's toggle, the way back up or the screen's name, the actions. */
function TopBar(props: {
  crumbs: Crumbs | readonly [];
  /** The screen's name, where no page is open. */
  title?: ReactNode;
  children?: ReactElement;
}): ReactElement {
  const shell = useShell();
  const above = "pages" in props.crumbs ? props.crumbs.pages.slice(0, -1) : [];
  const space = "pages" in props.crumbs ? props.crumbs.space : null;
  return (
    <header className="flex h-12 shrink-0 items-center gap-2 px-3">
      <Tooltip>
        <TooltipTrigger render={<SidebarTrigger />} />
        <TooltipContent>
          {shell.sidebar ? "Hide sidebar" : "Show sidebar"} <Kbd>⌘\</Kbd>
        </TooltipContent>
      </Tooltip>
      {props.title === undefined && space === null && above.length === 0 ? null : (
        <Separator orientation="vertical" className="my-auto data-vertical:h-4" />
      )}
      <Breadcrumb className="min-w-0 flex-1">
        <BreadcrumbList className="flex-nowrap">
          {props.title === undefined ? null : (
            <BreadcrumbItem>
              <BreadcrumbPage>
                <h1 className="text-[0.8125rem] font-medium">{props.title}</h1>
              </BreadcrumbPage>
            </BreadcrumbItem>
          )}
          {space === null ? null : (
            <BreadcrumbItem className="min-w-0">
              <BreadcrumbLink
                className="truncate"
                render={<button type="button" />}
                onClick={() => router.go({ kind: "space", id: space.space._id })}
              >
                {spaceName(space) || "Untitled space"}
              </BreadcrumbLink>
            </BreadcrumbItem>
          )}
          {above.map((crumb, at) => (
            <Fragment key={crumb.id}>
              {at === 0 && space === null ? null : <BreadcrumbSeparator />}
              <BreadcrumbItem className="min-w-0">
                <BreadcrumbLink
                  className="truncate"
                  render={<button type="button" />}
                  onClick={() => router.go({ kind: "page", id: crumb.id })}
                >
                  {crumb.title === "" ? <CrumbTitle id={crumb.id} /> : crumb.title}
                </BreadcrumbLink>
              </BreadcrumbItem>
            </Fragment>
          ))}
        </BreadcrumbList>
      </Breadcrumb>
      <div className="flex shrink-0 items-center gap-1">
        {shell.compact ? <Badge compact /> : null}
        {props.children}
      </div>
    </header>
  );
}

function CrumbTitle(props: { id: Id<"pages"> }): ReactElement {
  return (
    <Region fallback={() => <>Sealed page</>}>
      <Named id={props.id} />
    </Region>
  );
}

export function Named(props: { id: Id<"pages"> }): ReactElement | null {
  const answer = useQuery(api.pages.get, { id: props.id });
  if (answer === undefined) return null;
  return <>{answer === null ? "Untitled" : named(answer.page) || "Untitled"}</>;
}

/**
 * New page, Share, History, Comments, and the page's menu, which holds Favorites, the lock and
 * Trash. New page is here as on the space's list, so a narrow window with no list makes one too.
 */
function PageActions(props: {
  id: Id<"pages">;
  meta: Meta;
  space: Id<"spaces">;
  sealed: boolean;
  editable: boolean;
}): ReactElement {
  const shell = useShell();
  const { id, meta } = props;
  const pins = usePaginatedQuery(pinned, {}, { initialNumItems: 64 });
  const favorite = pins.results.some((pin) => pin._id === id);
  const pin = useMutation(toggle);
  const lock = useMutation(api.pages.lock);
  const trash = useMutation(api.pages.trash);
  const locked = meta?.locked === true;
  const panel = (inspector: "comments" | "history", label: string, Glyph: LucideIcon) => (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={label}
            aria-pressed={shell.inspector === inspector}
            className="aria-pressed:bg-muted"
            onClick={() => shell.inspect(shell.inspector === inspector ? null : inspector)}
          />
        }
      >
        <Glyph />
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
  return (
    <>
      {props.editable ? (
        <Tooltip>
          <TooltipTrigger
            render={<Button variant="ghost" size="icon-sm" aria-label="New page" />}
            onClick={() => void write(props.space).catch(shell.report)}
          >
            <Plus />
          </TooltipTrigger>
          <TooltipContent>New page</TooltipContent>
        </Tooltip>
      ) : null}
      <Button variant="ghost" size="sm" onClick={() => shell.share(props.space)}>
        Share
      </Button>
      {panel("comments", "Comments", MessageSquare)}
      {panel("history", "History", History)}
      <DropdownMenu>
        <DropdownMenuTrigger render={<Button variant="ghost" size="icon-sm" aria-label="More" />}>
          <MoreHorizontal />
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-48">
          <DropdownMenuGroup>
            <DropdownMenuItem onClick={() => pin({ page: id }).catch(shell.report)}>
              {favorite ? "Remove from favorites" : "Add to favorites"}
            </DropdownMenuItem>
            <DropdownMenuItem onClick={() => lock({ id, locked: !locked }).catch(shell.report)}>
              {locked ? "Unlock page" : "Lock page"}
            </DropdownMenuItem>
          </DropdownMenuGroup>
          <DropdownMenuSeparator />
          <DropdownMenuGroup>
            <DropdownMenuItem
              variant="destructive"
              onClick={() => trash({ id }).then(() => router.go({ kind: "home" }), shell.report)}
            >
              Move to Trash
            </DropdownMenuItem>
          </DropdownMenuGroup>
        </DropdownMenuContent>
      </DropdownMenu>
    </>
  );
}

/**
 * The page's emoji, chosen from a short set, or none: with none, its button waits in the column's
 * top padding on hover, so the title is the first line of the page.
 */
function PageIcon(props: { id: Id<"pages">; icon: string | undefined }): ReactElement {
  const shell = useShell();
  const update = useMutation(api.pages.update);
  const [open, setOpen] = useState(false);
  const set = (icon: string | null): void => {
    setOpen(false);
    update({ id: props.id, icon }).catch(shell.report);
  };
  const empty = props.icon === undefined;
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        render={
          <Button
            variant="ghost"
            size={empty ? "xs" : "icon-lg"}
            className={cn(
              "-ml-2",
              empty
                ? "absolute top-0 text-muted-foreground opacity-0 group-hover/page:opacity-100 focus-visible:opacity-100 aria-expanded:opacity-100 max-md:hidden"
                : "mb-1 text-3xl",
            )}
          />
        }
      >
        {props.icon ?? "Add icon"}
      </PopoverTrigger>
      <PopoverContent align="start" className="w-auto">
        <div className="grid grid-cols-8 gap-0.5">
          {ICONS.map((icon) => (
            <Button
              key={icon}
              variant="ghost"
              size="icon"
              className="text-lg"
              onClick={() => set(icon)}
            >
              {icon}
            </Button>
          ))}
        </div>
        {empty ? null : (
          <Button
            variant="ghost"
            size="sm"
            className="justify-self-start"
            onClick={() => set(null)}
          >
            Remove
          </Button>
        )}
      </PopoverContent>
    </Popover>
  );
}

/** The title as its binding drafts it: a keystroke renders this field alone. */
const TitleField = memo(function TitleField(props: {
  id: Id<"pages">;
  title: Title;
  onEnter: () => void;
  /** A key pressed in the title: whether the body took it, as it does while Enter's block lands. */
  onKey: (stroke: Stroke) => boolean;
}): ReactElement {
  const shell = useShell();
  const { id, title } = props;
  useEffect(() => titles.watch(id, title), [id, title]);
  const subscribe = useCallback((notify: () => void) => title.subscribe(notify), [title]);
  const draft = useSyncExternalStore(subscribe, () => title.draft);
  return (
    <textarea
      className="field-sizing-content block w-full resize-none overflow-hidden bg-transparent text-2xl/8 font-semibold tracking-tight placeholder:text-muted-foreground focus-visible:outline-none"
      aria-label="Page title"
      placeholder="Untitled"
      rows={1}
      value={draft}
      onChange={(event) =>
        void title.type(event.currentTarget.value.replace(/\n/g, "")).catch(shell.report)
      }
      onKeyDown={(event) => {
        if (
          !event.nativeEvent.isComposing &&
          !event.metaKey &&
          !event.ctrlKey &&
          !event.altKey &&
          props.onKey({ key: event.key, shift: event.shiftKey })
        ) {
          event.preventDefault();
          return;
        }
        if (event.key !== "Enter") return;
        event.preventDefault();
        props.onEnter();
      }}
    />
  );
});

/**
 * The line under the title: whether its space is sealed or shared, view only or locked, when the
 * page was last edited and by whom ("Edited now by Ada" as a co-member's write arrives), and its
 * tags. Tags merge across devices; a locked page refuses edits.
 */
function Properties(props: {
  id: Id<"pages">;
  meta: Meta;
  sealed: boolean;
  editable: boolean;
}): ReactElement {
  const shell = useShell();
  const tag = useMutation(api.pages.tag);
  const [draft, setDraft] = useState<string | null>(null);
  const tags = [...(props.meta?.tags ?? [])].sort();
  const { id } = props;
  const Glyph = props.sealed ? ShieldCheck : Users;
  return (
    <div className="mt-1 mb-4 flex min-h-6 flex-wrap items-center gap-x-3 gap-y-1.5 text-xs text-muted-foreground">
      <span className="inline-flex items-center gap-1">
        <Glyph className="size-3.5" />
        {props.sealed ? "Sealed" : "Shared"}
      </span>
      {props.editable ? null : <span>View only</span>}
      {props.meta?.locked === true ? (
        <span className="inline-flex items-center gap-1">
          <Lock className="size-3.5" />
          Locked
        </span>
      ) : null}
      <Edited id={id} />
      {tags.map((name) => (
        <ShadBadge key={name} variant="secondary" className="pr-0.5">
          {name}
          <Button
            variant="ghost"
            size="icon-xs"
            className="size-4"
            aria-label={`Remove tag ${name}`}
            onClick={() => tag({ id, tag: name, present: false }).catch(shell.report)}
          >
            <X />
          </Button>
        </ShadBadge>
      ))}
      {draft === null ? (
        <Button
          variant="ghost"
          size="xs"
          className="-ml-2 text-muted-foreground"
          disabled={props.meta === null}
          onClick={() => setDraft("")}
        >
          Add tag
        </Button>
      ) : (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            const name = draft.trim();
            setDraft(null);
            if (name !== "") tag({ id, tag: name, present: true }).catch(shell.report);
          }}
        >
          <Input
            className="h-6 w-36 text-xs"
            aria-label="New tag"
            placeholder="Tag"
            autoFocus
            maxLength={32}
            value={draft}
            onBlur={() => setDraft(null)}
            onChange={(event) => setDraft(event.currentTarget.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape") setDraft(null);
            }}
          />
        </form>
      )}
    </div>
  );
}

/**
 * When the page was last edited and by whom: `pages:edited` answers anew on every keystroke in
 * any of the page's blocks, so it renders this line alone.
 */
function Edited(props: { id: Id<"pages"> }): ReactElement | null {
  const last = useQuery(api.pages.edited, { id: props.id });
  if (last === undefined || last === null) return null;
  return (
    <time title={when(last.at)}>
      Edited {ago(last.at, Date.now())}
      {last.by === null ? null : ` by ${last.by}`}
    </time>
  );
}

/**
 * Home, as Linear's lists: what needs you, the pages this device opened last, and the spaces, each
 * a dense line, a sealed one this browser cannot open yet marked locked.
 */
export function Home(): ReactElement {
  return (
    <div className="mx-auto flex w-full max-w-3xl flex-col gap-5 px-3 pt-2 pb-24">
      <Region>
        <Start />
      </Region>
    </div>
  );
}

/** A labelled run of lines on Home. */
function Section(props: {
  label: string;
  action?: ReactElement;
  children: ReactNode;
}): ReactElement {
  return (
    <section className="flex flex-col">
      <h2 className="flex h-7 items-center justify-between px-2 text-xs font-medium text-muted-foreground">
        {props.label}
        {props.action}
      </h2>
      {props.children}
    </section>
  );
}

function Start(): ReactElement {
  const shell = useShell();
  const { results, status, loadMore } = usePaginatedQuery(
    api.spaces.list,
    {},
    { initialNumItems: 32 },
  );
  const recent = usePaginatedQuery(recentList, {}, { initialNumItems: 8 });
  useEffect(() => {
    if (status === "CanLoadMore") loadMore(32);
  }, [status, loadMore]);
  const spaces = useMemo(
    () => new Map(results.map((space) => [space.space._id, space] as const)),
    [results],
  );
  if (status === "LoadingFirstPage") return <Loading />;
  if (results.length === 0)
    return status === "Exhausted" ? <FirstSpace onMore={shell.newSpace} /> : <Loading />;
  const now = Date.now();
  return (
    <>
      <div className="flex flex-col empty:hidden">
        {recent.results.map(({ page }) => (
          <Region key={page._id} fallback={() => null}>
            <Refused page={page._id} />
          </Region>
        ))}
      </div>
      {recent.results.length === 0 ? null : (
        <Section label="Recent">
          {recent.results.map(({ page }) => {
            const space = spaces.get(page.space);
            return (
              <Line
                key={page._id}
                title={
                  <>
                    <span className="mr-1.5 inline-flex w-4 justify-center align-[-2px]">
                      {page.icon === undefined ? (
                        <FileText className="size-4 text-muted-foreground" />
                      ) : (
                        page.icon
                      )}
                    </span>
                    <Region fallback={() => <>Sealed page</>}>
                      <Named id={page._id} />
                    </Region>
                  </>
                }
                sub={space === undefined ? undefined : spaceName(space) || "Untitled space"}
                at={{ at: page.updatedAt, now }}
                onOpen={() => router.go({ kind: "page", id: page._id })}
              />
            );
          })}
        </Section>
      )}
      <Section
        label="Spaces"
        action={
          <Tooltip>
            <TooltipTrigger
              render={<Button variant="ghost" size="icon-xs" aria-label="New space" />}
              onClick={shell.newSpace}
            >
              <Plus />
            </TooltipTrigger>
            <TooltipContent>New space</TooltipContent>
          </Tooltip>
        }
      >
        {results.map((space) => (
          <SpaceLine key={space.space._id} space={space} />
        ))}
      </Section>
    </>
  );
}

/**
 * One space on Home: sealed or shared, its name, and the mobile apps' detail line ("Sealed · View
 * only · 3 pages"); its pages one click away.
 */
function SpaceLine(props: { space: Space }): ReactElement {
  const { space, member } = props.space;
  const sealed = space.kind === "private";
  const lock = useLock();
  const locked = props.space.name !== null && unsealed(props.space.name.name) === undefined;
  const [adding, setAdding] = useState(false);
  const pages = usePaginatedQuery(api.pages.list, { space: space._id }, { initialNumItems: 64 });
  const count = pages.results.length;
  const detail = [
    sealed ? "Sealed" : "Shared",
    ...(locked ? ["Locked"] : []),
    ...(member.role === "viewer" ? ["View only"] : []),
    ...(pages.status === "Exhausted" && count > 0
      ? [count === 1 ? "1 page" : `${count} pages`]
      : []),
  ].join(" · ");
  return (
    <>
      <Line
        glyph={sealed ? ShieldCheck : Users}
        title={spaceName(props.space) || "Untitled space"}
        sub={detail}
        onOpen={() =>
          locked && lock.kind === "locked"
            ? setAdding(true)
            : router.go({ kind: "space", id: space._id })
        }
      />
      <AddSheet open={adding} onClose={() => setAdding(false)} />
    </>
  );
}

/**
 * The newest write of a recent page the deployment refused, if any: what needs you comes first on
 * Home, and opens the page's history, where the device keeps it.
 */
function Refused(props: { page: Id<"pages"> }): ReactElement | null {
  const shell = useShell();
  const listed = useQuery(api.rev.list, {
    id: props.page,
    paginationOpts: { cursor: null, numItems: 16 },
  });
  const answer = useQuery(api.pages.get, { id: props.page });
  const refused = listed?.page.find(
    (revision) => revision.origin === "rejected" && revision.status === "retained",
  );
  if (refused === undefined || answer === undefined || answer === null) return null;
  return (
    <Line
      glyph={TriangleAlert}
      tone="refused"
      title={`Your edit to ${named(answer.page) || "Untitled"} wasn't saved`}
      sub={`Not saved because ${reason(refused)}. It's kept in the page's history.`}
      onOpen={() => {
        router.go({ kind: "page", id: props.page });
        shell.inspect("history");
      }}
    />
  );
}

export { TopBar };
