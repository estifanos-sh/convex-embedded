import type { EmbeddedRevision } from "@estifanos-sh/convex-embedded/browser";
import { Menu } from "@base-ui/react/menu";
import { Popover } from "@base-ui/react/popover";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactElement,
} from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import { pinned, toggle } from "~local/pins";
import { list as recentList, visit } from "~local/recent";

import { ancestors, title as named, type Page, type Space } from "../../lib/workspace";
import type { Title } from "../../lib/title";
import { Signal } from "../../lib/signal";
import { Comments } from "./comments";
// Imported, not `lazy`: under TanStack Redact 0.2.1 a lazy memo component re-rendered by its
// parent in the same flush as its own update drops that update.
import EditorPane, { type EditorPaneHandle } from "./editor-pane";
import { History, reason } from "./history";
import { Icon } from "./icon";
import { AddNotice, useLock } from "./keys";
import type { EditorStatus, Stroke, UploadNotice } from "./lib/body";
import { held, router, session, titles } from "./lib/client";
import { FirstSpace } from "./new-space";
import { SpaceList } from "./space-list";
import { SpaceName } from "./space-name";
import { Badge } from "./status";
import { Together } from "./together";
import { useShell } from "./shell";
import {
  ago,
  Banner,
  brief,
  Empty,
  Loading,
  Region,
  SealedRow,
  unheld,
  when,
  type Failure,
} from "./ui";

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

/** The open page, or what stands in its place: loading, gone, or locked. */
export function PageView(props: { id: Id<"pages"> }): ReactElement {
  const lock = useLock();
  return (
    <Region
      key={props.id}
      fallback={(failure, retry) =>
        unheld(failure) && lock.kind === "locked" ? (
          <div className="canvas">
            <TopBar crumbs={[]} />
            <div className="column">
              <AddNotice text="This page is sealed. It opens here once a device that has your notes adds this browser." />
            </div>
          </div>
        ) : (
          <div className="canvas">
            <TopBar crumbs={[]} />
            <div className="column">
              {unheld(failure) ? (
                <SealedRow failure={failure} locked={false} />
              ) : (
                <Banner failure={failure} action={{ label: "Retry", run: retry }} />
              )}
            </div>
          </div>
        )
      }
    >
      <Load id={props.id} />
    </Region>
  );
}

function Load(props: { id: Id<"pages"> }): ReactElement {
  const answer = useQuery(api.pages.get, { id: props.id });
  if (answer === undefined)
    return (
      <div className="canvas">
        <TopBar crumbs={[]} />
        <Loading />
      </div>
    );
  if (answer === null)
    return (
      <div className="canvas">
        <TopBar crumbs={[]} />
        <Empty
          title="This page isn't here"
          body="It was deleted, or you're no longer a member of its space."
        >
          <button className="button" type="button" onClick={() => router.go({ kind: "home" })}>
            Go to Home
          </button>
        </Empty>
      </div>
    );
  return <Opened id={props.id} page={answer.page} meta={answer.meta} />;
}

type Meta = { tags: string[]; locked?: boolean } | null;

/**
 * A page whose row has landed: its bar, its canvas and its inspector, under the id it was opened
 * by. A page made on this device is refiled under its hosted id once its insert settles
 * (`docs/spec/storage/ids.md`, Settled), and the id it was minted under still reads it: keyed by
 * the row's own id, the editor and the title would be built again mid-keystroke.
 */
function Opened(props: { id: Id<"pages">; page: Page; meta: Meta }): ReactElement {
  const { id, page, meta } = props;
  const shell = useShell();
  useEffect(() => router.settle(id, page._id), [id, page._id]);
  const shown = named(page) || "Untitled";
  useEffect(() => {
    document.title = shown;
  }, [shown]);
  const space = useQuery(api.spaces.get, { id: page.space });
  const sealed = space?.space.kind === "private";
  const [viewing, setViewing] = useState<EmbeddedRevision | null>(null);
  const [reopen, setReopen] = useState(0);
  const [status] = useState(() => new Signal<EditorStatus | null>(null));
  const editor = useRef<EditorPaneHandle | null>(null);
  const record = useMutation(visit);
  useEffect(() => {
    held.hold(id);
    record({ page: id, at: Date.now() }).catch(() => undefined);
  }, [id, record]);
  useRefusals(id, named(page));
  const now = Date.now();
  const crumbs = useCrumbs(page, space?.space);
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
  const trashed = page.trashedAt !== undefined;
  const restore = useMutation(api.pages.restore);
  return (
    <div className="pageArea">
      {shell.compact ? null : (
        <Region fallback={() => null}>
          <SpaceList space={page.space} open={page._id} />
        </Region>
      )}
      <div className="canvas" data-surface="page">
        <TopBar crumbs={crumbs}>
          <PageActions page={page} meta={meta} space={page.space} sealed={sealed} />
        </TopBar>
        <div className="canvasScroll">
          {trashed ? (
            <div className="notice" role="status">
              <span className="noticeText">This page is in Trash.</span>
              <button
                className="button small"
                type="button"
                onClick={() => restore({ id }).catch(shell.report)}
              >
                Restore
              </button>
            </div>
          ) : null}
          <article className="column page">
            <PageIcon page={page} />
            {space === undefined ? null : (
              <TitleField
                id={id}
                title={titles.get(id, page.space, sealed, named(page))}
                onEnter={() => editor.current?.focus()}
                onKey={(stroke) => editor.current?.hold(stroke) === true}
              />
            )}
            <Properties
              page={page}
              meta={meta}
              sealed={sealed}
              editable={space !== undefined && space.member.role !== "viewer"}
              now={now}
            />
            <Together space={page.space} />
            <Saving status={status} />
            {space === undefined ? (
              <Loading />
            ) : (
              <EditorPane
                ref={editor}
                key={`${id}:${reopen}`}
                space={page.space}
                sealed={sealed}
                documentId={id}
                empty={<Loading />}
                reopenNonce={reopen}
                reportError={reportError}
                status={status}
                onUpload={onUpload}
              />
            )}
          </article>
        </div>
        {shell.inspector === "history" ? (
          <History
            page={id}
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
          space={page.space}
          sealed={sealed}
          me={session.state.name ?? ""}
          now={now}
          onClose={() => shell.inspect(null)}
        />
      ) : null}
    </div>
  );
}

/** The write state under the title: a failed save, said once, never a spinner per keystroke. */
function Saving(props: { status: Signal<EditorStatus | null> }): ReactElement | null {
  const error = useSyncExternalStore(props.status.subscribe, () => {
    const status = props.status.get();
    return status?.kind === "failed" ? status.error : null;
  });
  if (error === null) return null;
  const failure: Failure = { code: error.code, message: error.message };
  return <Banner failure={failure} />;
}

/**
 * Watches the page's revisions for a write the deployment refused after this page opened, and
 * says so once, with History one tap away: the device keeps it as a `rejected` revision.
 */
function useRefusals(page: Id<"pages">, title: string): void {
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
        text: `Your edit to ${title || "Untitled"} wasn't saved: ${reason(revision)}. It's kept in the page's history.`,
        action: { label: "Review", run: () => shell.inspect("history") },
      });
    }
  }, [listed, shell, title]);
}

type Crumb = { readonly id: Id<"pages">; readonly icon?: string; readonly title: string };

function useCrumbs(
  page: Page,
  space:
    | {
        kind: string;
        home?: Id<"pages">;
        pages: { _id?: string; parent?: string | number; page: Id<"pages"> }[];
      }
    | undefined,
): { space: { sealed: boolean } | null; pages: Crumb[] } {
  const chain = useMemo(
    () => (space === undefined ? [] : ancestors(space.pages, page._id)),
    [space, page._id],
  );
  const home = space?.home;
  const ids = [...(home === undefined || home === page._id ? [] : [home]), ...chain];
  return {
    space: space === undefined ? null : { sealed: space.kind === "private" },
    pages: [
      ...ids.map((id) => ({ id, title: "" })),
      { id: page._id, ...(page.icon === undefined ? {} : { icon: page.icon }), title: named(page) },
    ],
  };
}

/** The bar over the canvas: the sidebar's toggle when it is hidden, the way back up, the actions. */
function TopBar(props: {
  crumbs: { space: { sealed: boolean } | null; pages: Crumb[] } | readonly [];
  /** The screen's name, where no page is open. */
  title?: string;
  children?: ReactElement;
}): ReactElement {
  const shell = useShell();
  const above = "pages" in props.crumbs ? props.crumbs.pages.slice(0, -1) : [];
  return (
    <header className="topBar">
      {shell.sidebar && !shell.compact ? null : (
        <button
          className="iconButton"
          type="button"
          aria-label="Show sidebar"
          title="Show sidebar (⌘\)"
          onClick={shell.toggleSidebar}
        >
          <Icon name="sidebar" size={20} />
        </button>
      )}
      {props.title === undefined ? null : <h1 className="topTitle">{props.title}</h1>}
      <nav className="crumbs" aria-label="Breadcrumb">
        {above.map((crumb, at) => (
          <span key={crumb.id} className="crumb">
            {at === 0 ? null : <Icon name="disclosure" size={16} className="crumbSeparator" />}
            <button type="button" onClick={() => router.go({ kind: "page", id: crumb.id })}>
              {crumb.title === "" ? <CrumbTitle id={crumb.id} /> : crumb.title}
            </button>
          </span>
        ))}
      </nav>
      <div className="topActions">
        {shell.compact ? <Badge /> : null}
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

function Named(props: { id: Id<"pages"> }): ReactElement | null {
  const answer = useQuery(api.pages.get, { id: props.id });
  if (answer === undefined) return null;
  return <>{answer === null ? "Untitled" : named(answer.page) || "Untitled"}</>;
}

/** Share, History, Comments, and the page's menu, which holds Favorites, the lock and Trash. */
function PageActions(props: {
  page: Page;
  meta: Meta;
  space: Id<"spaces">;
  sealed: boolean;
}): ReactElement {
  const shell = useShell();
  const { page, meta } = props;
  const pins = usePaginatedQuery(pinned, {}, { initialNumItems: 64 });
  const favorite = pins.results.some((pin) => pin._id === page._id);
  const pin = useMutation(toggle);
  const lock = useMutation(api.pages.lock);
  const trash = useMutation(api.pages.trash);
  const locked = meta?.locked === true;
  return (
    <>
      <button className="button quiet" type="button" onClick={() => shell.share(props.space)}>
        Share
      </button>
      <button
        className="iconButton"
        type="button"
        aria-label="Comments"
        title="Comments"
        aria-pressed={shell.inspector === "comments"}
        onClick={() => shell.inspect(shell.inspector === "comments" ? null : "comments")}
      >
        <Icon name="comment" size={20} />
      </button>
      <button
        className="iconButton"
        type="button"
        aria-label="History"
        title="History"
        aria-pressed={shell.inspector === "history"}
        onClick={() => shell.inspect(shell.inspector === "history" ? null : "history")}
      >
        <Icon name="history" size={20} />
      </button>
      <Menu.Root>
        <Menu.Trigger className="iconButton" aria-label="More">
          <Icon name="more" size={20} />
        </Menu.Trigger>
        <Menu.Portal>
          <Menu.Positioner className="positioner" side="bottom" align="end" sideOffset={4}>
            <Menu.Popup className="popup menu">
              <Menu.Item
                className="menuItem"
                onClick={() => pin({ page: page._id }).catch(shell.report)}
              >
                {favorite ? "Remove from favorites" : "Add to favorites"}
              </Menu.Item>
              <Menu.Item
                className="menuItem"
                onClick={() => lock({ id: page._id, locked: !locked }).catch(shell.report)}
              >
                {locked ? "Unlock page" : "Lock page"}
              </Menu.Item>
              <Menu.Separator className="menuSeparator" />
              <Menu.Item
                className="menuItem danger"
                onClick={() =>
                  trash({ id: page._id }).then(() => router.go({ kind: "home" }), shell.report)
                }
              >
                Move to Trash
              </Menu.Item>
            </Menu.Popup>
          </Menu.Positioner>
        </Menu.Portal>
      </Menu.Root>
    </>
  );
}

/** The page's emoji, chosen from a short set, or none. */
function PageIcon(props: { page: Page }): ReactElement {
  const shell = useShell();
  const update = useMutation(api.pages.update);
  const set = (icon: string | null): void => {
    update({ id: props.page._id, icon }).catch(shell.report);
  };
  return (
    <Popover.Root>
      <Popover.Trigger
        className="pageIcon"
        data-empty={props.page.icon === undefined ? "" : undefined}
      >
        {props.page.icon ?? "Add icon"}
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Positioner className="positioner" side="bottom" align="start" sideOffset={6}>
          <Popover.Popup className="popup iconPicker">
            {ICONS.map((icon) => (
              <Popover.Close key={icon} className="iconChoice" onClick={() => set(icon)}>
                {icon}
              </Popover.Close>
            ))}
            {props.page.icon === undefined ? null : (
              <Popover.Close className="button quiet small iconRemove" onClick={() => set(null)}>
                Remove
              </Popover.Close>
            )}
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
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
      className="pageTitle"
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
  page: Page;
  meta: Meta;
  sealed: boolean;
  editable: boolean;
  now: number;
}): ReactElement {
  const shell = useShell();
  const tag = useMutation(api.pages.tag);
  const [draft, setDraft] = useState<string | null>(null);
  const tags = [...(props.meta?.tags ?? [])].sort();
  const id = props.page._id;
  const last = useQuery(api.pages.edited, { id });
  return (
    <div className="properties">
      <span className="property">
        <Icon name={props.sealed ? "sealed" : "shared"} size={16} />
        {props.sealed ? "Sealed" : "Shared"}
      </span>
      {props.editable ? null : <span className="property">View only</span>}
      {props.meta?.locked === true ? (
        <span className="property">
          <Icon name="locked" size={16} />
          Locked
        </span>
      ) : null}
      {last === undefined || last === null ? null : (
        <time className="edited" title={when(last.at)}>
          Edited {ago(last.at, props.now)}
          {last.by === null ? null : ` by ${last.by}`}
        </time>
      )}
      {tags.map((name) => (
        <span key={name} className="tag">
          {name}
          <button
            type="button"
            aria-label={`Remove tag ${name}`}
            onClick={() => tag({ id, tag: name, present: false }).catch(shell.report)}
          >
            <Icon name="close" size={16} />
          </button>
        </span>
      ))}
      {draft === null ? (
        <button
          className="addTag"
          type="button"
          disabled={props.meta === null}
          onClick={() => setDraft("")}
        >
          Add tag
        </button>
      ) : (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            const name = draft.trim();
            setDraft(null);
            if (name !== "") tag({ id, tag: name, present: true }).catch(shell.report);
          }}
        >
          <input
            className="tagInput"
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
 * Home, as Linear's lists: a locked browser's way in as one line, what needs you, the pages this
 * device opened last (each space's home aside), and the spaces, each a dense line.
 */
export function Home(): ReactElement {
  const lock = useLock();
  return (
    <div className="home">
      {lock.kind === "locked" ? (
        <AddNotice text="Sealed spaces open once a device that has your notes adds this browser." />
      ) : null}
      <Region>
        <Start />
      </Region>
    </div>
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
  const opened = recent.results.filter(
    ({ page }) => spaces.get(page.space)?.space.home !== page._id,
  );
  return (
    <>
      <div className="lines needs">
        {recent.results.map(({ page }) => (
          <Region key={page._id} fallback={() => null}>
            <Refused page={page._id} />
          </Region>
        ))}
      </div>
      {opened.length === 0 ? null : (
        <section>
          <h2 className="sectionLabel">Recent</h2>
          <div className="lines">
            {opened.map(({ page }) => {
              const space = spaces.get(page.space);
              return (
                <button
                  key={page._id}
                  className="line"
                  type="button"
                  onClick={() => router.go({ kind: "page", id: page._id })}
                >
                  <span className="lineTitle">
                    <Region fallback={() => <>Sealed page</>}>
                      <Named id={page._id} />
                    </Region>
                  </span>
                  <span className="lineSub">
                    {space === undefined ? null : (
                      <Region fallback={() => <>Sealed space</>}>
                        <SpaceName space={space} />
                      </Region>
                    )}
                  </span>
                  <time className="lineTime" title={when(page.updatedAt)}>
                    {brief(page.updatedAt, now)}
                  </time>
                </button>
              );
            })}
          </div>
        </section>
      )}
      <section>
        <h2 className="sectionLabel sectionLabelRow">
          Spaces
          <button
            className="iconButton small"
            type="button"
            aria-label="New space"
            title="New space"
            onClick={shell.newSpace}
          >
            <Icon name="new" size={16} />
          </button>
        </h2>
        <div className="lines">
          {results.map((space) => (
            <Region
              key={space.space._id}
              fallback={(failure) =>
                unheld(failure) ? <LockedSpaceLine /> : <Banner failure={failure} />
              }
            >
              <SpaceLine space={space} />
            </Region>
          ))}
        </div>
      </section>
    </>
  );
}

/**
 * One space on Home: sealed or shared, its name, and the mobile apps' detail line ("Sealed · View
 * only · 3 pages"); its home page one click away.
 */
function SpaceLine(props: { space: Space }): ReactElement {
  const { space, member } = props.space;
  const home = space.home;
  const sealed = space.kind === "private";
  const pages = usePaginatedQuery(api.pages.list, { space: space._id }, { initialNumItems: 64 });
  const count = pages.results.filter((page) => page._id !== home).length;
  const detail = [
    sealed ? "Sealed" : "Shared",
    ...(member.role === "viewer" ? ["View only"] : []),
    ...(pages.status === "Exhausted" && count > 0
      ? [count === 1 ? "1 page" : `${count} pages`]
      : []),
  ].join(" · ");
  return (
    <button
      className="line glyphed"
      type="button"
      disabled={home === undefined}
      onClick={() => home !== undefined && router.go({ kind: "page", id: home })}
    >
      <Icon name={sealed ? "sealed" : "shared"} size={18} className="lineGlyph" />
      <span className="lineTitle">
        <SpaceName space={props.space} />
      </span>
      <span className="lineSub">{detail}</span>
    </button>
  );
}

/** A sealed space this browser cannot open yet: its name is sealed with its pages. */
function LockedSpaceLine(): ReactElement {
  return (
    <div className="line glyphed">
      <Icon name="sealed" size={18} className="lineGlyph" />
      <span className="lineTitle">Sealed space</span>
      <span className="lineSub">Opens once this browser is added</span>
    </div>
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
    <button
      className="line glyphed"
      type="button"
      onClick={() => {
        router.go({ kind: "page", id: props.page });
        shell.inspect("history");
      }}
    >
      <Icon name="refused" size={18} className="lineGlyph refused" />
      <span className="lineTitle">
        Your edit to {named(answer.page) || "Untitled"} wasn't saved
      </span>
      <span className="lineSub">
        Not saved because {reason(refused)}. It's kept in the page's history.
      </span>
    </button>
  );
}

export { TopBar };
