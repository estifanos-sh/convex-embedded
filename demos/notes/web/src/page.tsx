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
  type ComponentProps,
  type ReactElement,
  type ReactNode,
} from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import { holds, toggle } from "~local/pins";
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

import {
  spaceDetail,
  spaceEditable,
  spaceWritable,
  spaceLocked,
  PAGE,
  spaceTitle,
  pageTitle,
  title as named,
  unsealed,
  type Seated,
  type Space,
} from "../../lib/workspace";
import { said } from "../../lib/failure";
import { PageTitle } from "../../lib/titles";
import { Comments } from "./comments";
// Imported, not `lazy`: under TanStack Redact 0.2.1 a lazy memo component re-rendered by its
// parent in the same flush as its own update drops that update.
import EditorPane, { type EditorPaneHandle } from "./editor-pane";
import { History as HistoryPanel } from "./history";
import {
  RECENT,
  called,
  refusal,
  refusedLine,
  refusedTitle,
  unexplained,
  unsavedTitle,
  why,
} from "../../lib/refused";
import { AddNotice, AddSheet, useLock } from "./keys";
import { client, clock, router } from "./lib/client";
import { useSignal } from "./lib/signal";
import { Line } from "./line";
import { Rows } from "./rows";
import { FirstSpace } from "./new-space";
import { PageLine, SpaceList, usePages, write } from "./space-list";
import { Badge } from "./status";
import { Together } from "./together";
import { useShell } from "./shell";
import { Banner, Details, Empty, Loading, More, Region, SealedRow, when } from "./ui";
import { ago } from "../../lib/when";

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
          <TopBar />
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
      <TopBar />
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
  useSeat(space);
  const opened = answer && unsealed(answer.page.title) !== undefined ? answer.page : undefined;
  if (answer === null)
    return (
      <div className={canvas}>
        <TopBar />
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
  if (answer === undefined || space === undefined)
    return (
      <div className={canvas}>
        <TopBar />
        <Loading />
      </div>
    );
  if (opened === undefined) return <Locked />;
  return (
    <Titled
      key={opened._id}
      id={opened._id}
      icon={opened.icon}
      trashed={opened.trashedAt !== undefined}
      meta={answer.meta}
      space={space}
      seed={named(opened)}
    />
  );
}

/** The open page with its title, drafted from the name the page read when it opened. */
function Titled(
  props: Omit<ComponentProps<typeof Opened>, "title"> & { seed: string },
): ReactElement {
  const { seed, ...opened } = props;
  const [title] = useState(() => new PageTitle(client, opened.space.space._id, opened.id, seed));
  return <Opened {...opened} title={title} />;
}

/**
 * A space's pages, the last edited first, under its name with Share and New page; a space with
 * none yet, as a new one, says so and offers New page.
 */
export function SpaceView(props: { id: Id<"spaces"> }): ReactElement {
  const shell = useShell();
  const answer = useQuery(api.spaces.get, { id: props.id });
  useSeat(answer);
  const pages = usePages(props.id);
  const lock = useLock();
  const scroller = useRef<HTMLDivElement>(null);
  if (answer === undefined)
    return (
      <div className={canvas}>
        <TopBar />
        <Loading />
      </div>
    );
  const editable = spaceEditable(answer, lock);
  const add = (): void => {
    write(props.id).catch(shell.report);
  };
  return (
    <div className={canvas}>
      <TopBar title={spaceTitle(answer)}>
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
      <div ref={scroller} className="min-h-0 flex-1 overflow-auto">
        <div
          className="mx-auto flex w-full max-w-3xl flex-col px-3 pt-2 pb-24"
          data-loaded={pages.results.length}
        >
          {pages.status === "LoadingFirstPage" ? (
            <Loading />
          ) : pages.results.length === 0 && pages.status === "Exhausted" ? (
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
            <>
              <Rows
                items={pages.results}
                scroller={scroller}
                id={(page) => page._id}
                row={(page) => (
                  <PageLine page={page} edit={pages.edits.get(page._id)} open={false} />
                )}
              />
              <More status={pages.status} onMore={() => pages.loadMore(PAGE)} />
            </>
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
  title: PageTitle;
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
  const editable = spaceEditable(space, useLock());
  const writable = spaceWritable(space);
  const [reopen, setReopen] = useState(0);
  const editor = useRef<EditorPaneHandle | null>(null);
  const record = useMutation(visit);
  useEffect(() => {
    record({ page: id, at: Date.now() }).catch(shell.report);
  }, [id, record, shell]);
  const now = useSignal(clock.now);
  const crumbs = useCrumbs(id, space);
  const home = space.space._id;
  const onRefused = useCallback(
    (name: string) => shell.toast({ text: `${name} could not be stored.`, tone: "refused" }),
    [shell],
  );
  const reopened = useCallback(() => setReopen((at) => at + 1), []);
  const enter = useCallback(() => editor.current?.focus(), []);
  const restore = useMutation(api.pages.restore);
  return (
    <div className="flex h-full min-h-0">
      {shell.compact || shell.inspector === "comments" ? null : (
        <Region>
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
            editable={editable}
            writable={writable}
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
            <Refusal page={id} />
            <PageIcon id={id} icon={props.icon} writable={writable} />
            <TitleField title={title} editable={editable} onEnter={enter} />
            <Properties
              id={id}
              meta={meta}
              sealed={sealed}
              editable={editable}
              writable={writable}
            />
            <Together space={home} />
            <EditorPane
              ref={editor}
              key={`${id}:${reopen}`}
              space={home}
              documentId={id}
              empty={loading}
              report={shell.report}
              onReopen={reopened}
              onRefused={onRefused}
              editable={editable}
            />
          </article>
        </div>
        {shell.inspector === "history" ? (
          <HistoryPanel
            page={id}
            sealed={sealed}
            editable={editable}
            now={now}
            onClose={() => shell.inspect(null)}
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

/**
 * The page's write the deployment refused, while it needs you ({@link refusal}), with History one
 * tap away: the device keeps it there as a `rejected` revision.
 */
/** Seats the caller in a space `spaces:get` answers them unseated in, as it opens (`spaces.ts`, `seat`). */
function useSeat(space: Seated | undefined): void {
  const seat = useMutation(api.spaces.seat);
  const shell = useShell();
  const unseated = space?.seated === false ? space.space._id : undefined;
  useEffect(() => {
    if (unseated !== undefined) seat({ space: unseated }).catch(shell.report);
  }, [unseated, seat, shell]);
}

function Refusal(props: { page: Id<"pages"> }): ReactElement | null {
  const shell = useShell();
  const refused = refusal(useQuery(api.rev.newest, { id: props.page }));
  if (refused === undefined) return null;
  return (
    <Alert className="mb-4" variant="destructive">
      <TriangleAlert />
      <AlertDescription>
        Your edit wasn’t saved. {refusedLine(refused)}
        {unexplained(refused) === undefined ? null : <Details code={unexplained(refused)} />}
      </AlertDescription>
      <AlertAction>
        <Button variant="outline" size="sm" onClick={() => shell.inspect("history")}>
          Review
        </Button>
      </AlertAction>
    </Alert>
  );
}

/** The way back up from a page: its space, and the pages above it; its own title is the title field's. */
type Crumbs = { readonly space: Space; readonly above: readonly Id<"pages">[] };

function useCrumbs(page: Id<"pages">, space: Space): Crumbs {
  const chain = useQuery(api.pages.ancestors, { id: page });
  const above = useMemo(() => (chain ?? []).map((row) => row._id), [chain]);
  return { space, above };
}

/** The bar over the canvas: the sidebar's toggle, the way back up or the screen's name, the actions. */
function TopBar(props: {
  crumbs?: Crumbs;
  /** The screen's name, where no page is open. */
  title?: ReactNode;
  children?: ReactElement;
}): ReactElement {
  const shell = useShell();
  const above = props.crumbs?.above ?? [];
  const space = props.crumbs?.space ?? null;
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
                {spaceTitle(space)}
              </BreadcrumbLink>
            </BreadcrumbItem>
          )}
          {above.map((crumb, at) => (
            <Fragment key={crumb}>
              {at === 0 && space === null ? null : <BreadcrumbSeparator />}
              <BreadcrumbItem className="min-w-0">
                <BreadcrumbLink
                  className="truncate"
                  render={<button type="button" />}
                  onClick={() => router.go({ kind: "page", id: crumb })}
                >
                  <CrumbTitle id={crumb} />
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
    <Region fallback={(failure) => <>{said(failure)}</>}>
      <Named id={props.id} />
    </Region>
  );
}

export function Named(props: { id: Id<"pages"> }): ReactElement | null {
  const answer = useQuery(api.pages.get, { id: props.id });
  if (answer === undefined) return null;
  return <>{answer === null ? "Untitled" : pageTitle(answer.page)}</>;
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
  writable: boolean;
}): ReactElement {
  const shell = useShell();
  const { id, meta } = props;
  const favorite = useQuery(holds, { page: id }) === true;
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
            {props.writable ? (
              <DropdownMenuItem onClick={() => lock({ id, locked: !locked }).catch(shell.report)}>
                {locked ? "Unlock page" : "Lock page"}
              </DropdownMenuItem>
            ) : null}
          </DropdownMenuGroup>
          {props.writable ? (
            <>
              <DropdownMenuSeparator />
              <DropdownMenuGroup>
                <DropdownMenuItem
                  variant="destructive"
                  onClick={() =>
                    trash({ id }).then(() => router.go({ kind: "home" }), shell.report)
                  }
                >
                  Move to Trash
                </DropdownMenuItem>
              </DropdownMenuGroup>
            </>
          ) : null}
        </DropdownMenuContent>
      </DropdownMenu>
    </>
  );
}

/**
 * The page's emoji, chosen from a short set, or none: with none, its button waits in the column's
 * top padding on hover, so the title is the first line of the page.
 */
function PageIcon(props: {
  id: Id<"pages">;
  icon: string | undefined;
  writable: boolean;
}): ReactElement | null {
  const shell = useShell();
  const update = useMutation(api.pages.update);
  const [open, setOpen] = useState(false);
  const set = (icon: string | null): void => {
    setOpen(false);
    update({ id: props.id, icon }).catch(shell.report);
  };
  const empty = props.icon === undefined;
  if (!props.writable)
    return empty ? null : <span className="mb-1 block text-3xl">{props.icon}</span>;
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
  title: PageTitle;
  editable: boolean;
  onEnter: () => void;
}): ReactElement {
  const shell = useShell();
  const { title } = props;
  useEffect(() => title.follow(), [title]);
  const draft = useSyncExternalStore(title.subscribe, () => title.draft);
  return (
    <textarea
      className="field-sizing-content block w-full resize-none overflow-hidden bg-transparent text-2xl/8 font-semibold tracking-tight placeholder:text-muted-foreground focus-visible:outline-none"
      aria-label="Page title"
      placeholder="Untitled"
      rows={1}
      readOnly={!props.editable}
      value={draft}
      onChange={(event) =>
        void title.type(event.currentTarget.value.replace(/\n/g, "")).catch(shell.report)
      }
      onKeyDown={(event) => {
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
  writable: boolean;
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
          {props.writable ? (
            <Button
              variant="ghost"
              size="icon-xs"
              className="size-4"
              aria-label={`Remove tag ${name}`}
              onClick={() => tag({ id, tag: name, present: false }).catch(shell.report)}
            >
              <X />
            </Button>
          ) : null}
        </ShadBadge>
      ))}
      {!props.writable ? null : draft === null ? (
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
  const now = useSignal(clock.now);
  if (last === undefined || last === null) return null;
  return (
    <time title={when(last.at)}>
      Edited {ago(last.at, now)}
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
  const listed = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: PAGE });
  const results = listed.results;
  const recent = usePaginatedQuery(recentList, {}, { initialNumItems: RECENT });
  const now = useSignal(clock.now);
  const spaces = useMemo(
    () => new Map(results.map((space) => [space.space._id, space] as const)),
    [results],
  );
  if (listed.status === "LoadingFirstPage") return <Loading />;
  if (results.length === 0 && listed.status === "Exhausted")
    return <FirstSpace onMore={shell.newSpace} />;
  return (
    <>
      <Region>
        <NotSaved />
      </Region>
      <div className="flex flex-col empty:hidden">
        {recent.results.map(({ page }) => (
          <Region key={page._id}>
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
                    <Region fallback={(failure) => <>{said(failure)}</>}>
                      <Named id={page._id} />
                    </Region>
                  </>
                }
                sub={space === undefined ? undefined : spaceTitle(space)}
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
        <More status={listed.status} onMore={() => listed.loadMore(PAGE)} />
      </Section>
    </>
  );
}

/**
 * The calls the deployment refused once no caller was left to hear them (`rev:unsaved`): first on
 * Home, each saying what it was and why, until Dismiss removes it. Nothing shows until the list's
 * first page lands, and it grows a page at a time.
 */
function NotSaved(): ReactElement | null {
  const shell = useShell();
  const dismiss = useMutation(api.rev.dismiss);
  const unsaved = usePaginatedQuery(api.rev.unsaved, {}, { initialNumItems: PAGE });
  const now = useSignal(clock.now);
  if (unsaved.results.length === 0) return null;
  return (
    <Section label="Not saved">
      {unsaved.results.map((call) => {
        const refused = called(call);
        const code = unexplained(refused);
        return (
          <div key={call.revId}>
            <div className="flex items-center gap-1">
              <div className="min-w-0 flex-1">
                <Line
                  glyph={TriangleAlert}
                  tone="refused"
                  title={unsavedTitle(call)}
                  sub={why(refused)}
                  at={{ at: call.createdAt, now }}
                />
              </div>
              <Button
                variant="ghost"
                size="xs"
                onClick={() => dismiss({ revId: call.revId }).catch(shell.report)}
              >
                Dismiss
              </Button>
            </div>
            {code === undefined ? null : (
              <div className="px-8 pb-1">
                <Details code={code} />
              </div>
            )}
          </div>
        );
      })}
      <More status={unsaved.status} onMore={() => unsaved.loadMore(PAGE)} />
    </Section>
  );
}

/**
 * One space on Home: sealed or shared, its name, and the mobile apps' detail line ("Sealed · View
 * only · 3 pages"); its pages one click away.
 */
function SpaceLine(props: { space: Space }): ReactElement {
  const { space } = props.space;
  const sealed = space.kind === "private";
  const lock = useLock();
  const locked = spaceLocked(props.space);
  const [adding, setAdding] = useState(false);
  const detail = spaceDetail(props.space);
  return (
    <>
      <Line
        glyph={sealed ? ShieldCheck : Users}
        title={spaceTitle(props.space)}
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
 * A recent page's write the deployment refused, while it needs you ({@link refusal}): it comes first on
 * Home, and opens the page's history, where the device keeps it.
 */
function Refused(props: { page: Id<"pages"> }): ReactElement | null {
  const shell = useShell();
  const refused = refusal(useQuery(api.rev.newest, { id: props.page }));
  const answer = useQuery(api.pages.get, { id: props.page });
  if (refused === undefined || answer === undefined || answer === null) return null;
  const code = unexplained(refused);
  return (
    <div>
      <Line
        glyph={TriangleAlert}
        tone="refused"
        title={refusedTitle(pageTitle(answer.page))}
        sub={refusedLine(refused)}
        onOpen={() => {
          router.go({ kind: "page", id: props.page });
          shell.inspect("history");
        }}
      />
      {code === undefined ? null : (
        <div className="px-8 pb-1">
          <Details code={code} />
        </div>
      )}
    </div>
  );
}

export { TopBar };
