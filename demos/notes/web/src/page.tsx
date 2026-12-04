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
import { visit } from "~local/recent";

import { ancestors, title as named, type Page } from "../../lib/workspace";
import type { Title } from "../../lib/title";
import { Signal } from "../../lib/signal";
import { Comments } from "./comments";
// Imported, not `lazy`: under TanStack Redact 0.2.1 a lazy memo component re-rendered by its
// parent in the same flush as its own update drops that update.
import EditorPane, { type EditorPaneHandle } from "./editor-pane";
import { History, reason } from "./history";
import { Icon } from "./icon";
import { Locked, useLock } from "./keys";
import type { EditorStatus, Stroke, UploadNotice } from "./lib/body";
import { held, router, session, titles } from "./lib/client";
import { FirstSpace } from "./new-space";
import { Pill } from "./pill";
import { useShell } from "./shell";
import { Banner, Empty, Loading, pending, Region, SealedRow, when, type Failure } from "./ui";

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
        pending(failure) && lock.kind === "locked" ? (
          <div className="canvas">
            <TopBar crumbs={[]} />
            <Locked />
          </div>
        ) : (
          <div className="canvas">
            <TopBar crumbs={[]} />
            <div className="column">
              {pending(failure) ? (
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
          icon="page"
          title="This page is gone"
          body="It was deleted, or you no longer have access."
        >
          <button className="button" type="button" onClick={() => router.go({ kind: "home" })}>
            Back to your workspace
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
  const revert = useMutation(api.rev.restore);
  return (
    <div className="pageArea">
      <div className="canvas">
        <TopBar crumbs={crumbs}>
          <PageActions page={page} meta={meta} space={page.space} sealed={sealed} />
        </TopBar>
        <div className="canvasScroll">
          {viewing === null ? null : (
            <div className="viewing" role="status">
              <Icon name="history" size={18} />
              <span className="viewingText">
                Viewing {viewing.origin === "rejected" ? "a refused edit" : "a savepoint"} from{" "}
                {when(viewing.createdAt)}
              </span>
              <button className="button quiet small" type="button" onClick={() => setViewing(null)}>
                Back to now
              </button>
              <button
                className="button primary small"
                type="button"
                onClick={() =>
                  revert({ id, revId: viewing.revId }).then(() => {
                    setViewing(null);
                    setReopen((at) => at + 1);
                  }, shell.report)
                }
              >
                <Icon name="restore" size={16} />
                Restore
              </button>
            </div>
          )}
          {trashed ? (
            <div className="viewing" data-tone="refused" role="status">
              <Icon name="trash" size={18} />
              <span className="viewingText">This page is in the trash.</span>
              <button
                className="button quiet small"
                type="button"
                onClick={() => restore({ id }).catch(shell.report)}
              >
                Restore
              </button>
            </div>
          ) : null}
          <article className="column">
            <PageIcon page={page} />
            {space === undefined ? null : (
              <TitleField
                id={id}
                title={titles.get(id, page.space, sealed, named(page))}
                onEnter={() => editor.current?.focus()}
                onKey={(stroke) => editor.current?.hold(stroke) === true}
              />
            )}
            <Properties page={id} meta={meta} sealed={sealed} />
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
      ) : shell.inspector === "comments" ? (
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
  const error = useSyncExternalStore(
    props.status.subscribe,
    () => props.status.get()?.error ?? null,
  );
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
        text: `Your edit to ${title || "Untitled"} was refused: ${reason(revision)}. It is kept in History.`,
        action: { label: "View", run: () => shell.inspect("history") },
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

/** The bar over the canvas: the sidebar's toggle when it is closed, the breadcrumb, the actions. */
function TopBar(props: {
  crumbs: { space: { sealed: boolean } | null; pages: Crumb[] } | readonly [];
  children?: ReactElement;
}): ReactElement {
  const shell = useShell();
  const crumbs = "pages" in props.crumbs ? props.crumbs : null;
  return (
    <header className="topBar">
      {shell.sidebar && !shell.compact ? null : (
        <button
          className="iconButton"
          type="button"
          aria-label="Open sidebar"
          title="Open sidebar (⌘\)"
          onClick={shell.toggleSidebar}
        >
          <Icon name="sidebar" size={18} />
        </button>
      )}
      <nav className="crumbs" aria-label="Breadcrumb">
        {crumbs?.space?.sealed === true ? (
          <Icon name="locked" size={16} className="sealedGlyph" label="Private space" />
        ) : null}
        {crumbs?.pages.map((crumb, at) => (
          <span key={crumb.id} className="crumb">
            {at === 0 ? null : <span className="crumbSeparator">›</span>}
            <button type="button" onClick={() => router.go({ kind: "page", id: crumb.id })}>
              {crumb.icon === undefined ? null : <span className="emoji">{crumb.icon}</span>}
              {crumb.title === "" && at < crumbs.pages.length - 1 ? (
                <CrumbTitle id={crumb.id} />
              ) : (
                crumb.title || "Untitled"
              )}
            </button>
          </span>
        ))}
      </nav>
      <div className="topActions">
        {shell.compact ? <Pill /> : null}
        {props.children}
      </div>
    </header>
  );
}

function CrumbTitle(props: { id: Id<"pages"> }): ReactElement {
  return (
    <Region fallback={() => <>…</>}>
      <Named id={props.id} />
    </Region>
  );
}

function Named(props: { id: Id<"pages"> }): ReactElement {
  const answer = useQuery(api.pages.get, { id: props.id });
  return <>{answer === undefined || answer === null ? "…" : named(answer.page) || "Untitled"}</>;
}

/** Share, Favorite, History, Comments, and the page's menu. */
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
      <button className="button quiet small" type="button" onClick={() => shell.share(props.space)}>
        {props.sealed ? <Icon name="locked" size={16} className="sealedGlyph" /> : null}
        Share
      </button>
      {shell.compact ? null : (
        <>
          <button
            className="iconButton"
            type="button"
            aria-label={favorite ? "Remove from favorites" : "Add to favorites"}
            aria-pressed={favorite}
            onClick={() => pin({ page: page._id }).catch(shell.report)}
          >
            <Icon
              name={favorite ? "favorited" : "favorite"}
              size={18}
              className={favorite ? "accent" : undefined}
            />
          </button>
          <button
            className="iconButton"
            type="button"
            aria-label="Comments"
            aria-pressed={shell.inspector === "comments"}
            onClick={() => shell.inspect(shell.inspector === "comments" ? null : "comments")}
          >
            <Icon name="comment" size={18} />
          </button>
          <button
            className="iconButton"
            type="button"
            aria-label="History"
            aria-pressed={shell.inspector === "history"}
            onClick={() => shell.inspect(shell.inspector === "history" ? null : "history")}
          >
            <Icon name="history" size={18} />
          </button>
        </>
      )}
      <Menu.Root>
        <Menu.Trigger className="iconButton" aria-label="Page actions">
          <Icon name="more" size={18} />
        </Menu.Trigger>
        <Menu.Portal>
          <Menu.Positioner className="positioner" side="bottom" align="end" sideOffset={4}>
            <Menu.Popup className="popup menu">
              {shell.compact ? (
                <>
                  <Menu.Item
                    className="menuItem"
                    onClick={() => pin({ page: page._id }).catch(shell.report)}
                  >
                    <Icon name={favorite ? "favorited" : "favorite"} size={18} />
                    {favorite ? "Remove from favorites" : "Add to favorites"}
                  </Menu.Item>
                  <Menu.Item className="menuItem" onClick={() => shell.inspect("comments")}>
                    <Icon name="comment" size={18} />
                    Comments
                  </Menu.Item>
                  <Menu.Item className="menuItem" onClick={() => shell.inspect("history")}>
                    <Icon name="history" size={18} />
                    History
                  </Menu.Item>
                  <Menu.Separator className="menuSeparator" />
                </>
              ) : null}
              <Menu.Item
                className="menuItem"
                onClick={() => lock({ id: page._id, locked: !locked }).catch(shell.report)}
              >
                <Icon name="locked" size={18} />
                {locked ? "Unlock page" : "Lock page"}
              </Menu.Item>
              <Menu.Item
                className="menuItem danger"
                onClick={() =>
                  trash({ id: page._id }).then(() => router.go({ kind: "home" }), shell.report)
                }
              >
                <Icon name="trash" size={18} />
                Move to trash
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
        {props.page.icon ?? (
          <>
            <Icon name="new" size={16} />
            Add icon
          </>
        )}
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

/** Tags as chips and the lock badge. Tags merge across devices; a locked page refuses edits. */
function Properties(props: { page: Id<"pages">; meta: Meta; sealed: boolean }): ReactElement {
  const shell = useShell();
  const tag = useMutation(api.pages.tag);
  const [draft, setDraft] = useState<string | null>(null);
  const tags = [...(props.meta?.tags ?? [])].sort();
  return (
    <div className="properties">
      {props.sealed ? (
        <span className="badge" data-tone="sealed">
          <Icon name="locked" size={16} />
          Private
        </span>
      ) : null}
      {props.meta?.locked === true ? (
        <span className="badge">
          <Icon name="locked" size={16} />
          Locked
        </span>
      ) : null}
      {tags.map((name) => (
        <span key={name} className="chip tagChip">
          {name}
          <button
            type="button"
            aria-label={`Remove tag ${name}`}
            onClick={() => tag({ id: props.page, tag: name, present: false }).catch(shell.report)}
          >
            <Icon name="close" size={16} />
          </button>
        </span>
      ))}
      {draft === null ? (
        <button
          className="chip ghost"
          type="button"
          disabled={props.meta === null}
          onClick={() => setDraft("")}
        >
          <Icon name="new" size={16} />
          Tag
        </button>
      ) : (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            const name = draft.trim();
            setDraft(null);
            if (name !== "") tag({ id: props.page, tag: name, present: true }).catch(shell.report);
          }}
        >
          <input
            className="chip input tagInput"
            aria-label="New tag"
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

/** The canvas when no page is open: the locked device's way in, or a quiet start. */
export function Home(): ReactElement {
  const lock = useLock();
  return (
    <div className="canvas">
      <TopBar crumbs={[]} />
      {lock.kind === "locked" ? (
        <Locked />
      ) : (
        <Region>
          <Start />
        </Region>
      )}
    </div>
  );
}

/** The canvas with no page open: the first space to create, or a page to pick. */
function Start(): ReactElement {
  const shell = useShell();
  const { results, status, loadMore } = usePaginatedQuery(
    api.spaces.list,
    {},
    { initialNumItems: 32 },
  );
  useEffect(() => {
    if (status === "CanLoadMore") loadMore(32);
  }, [status, loadMore]);
  if (status === "LoadingFirstPage") return <Loading />;
  if (results.length === 0)
    return status === "Exhausted" ? <FirstSpace onMore={shell.newSpace} /> : <Loading />;
  return <Empty icon="page" title="Pick a page" body="Open a page from the sidebar." />;
}

export { TopBar };
