import { Dialog } from "@base-ui/react/dialog";
import { usePaginatedQuery, type PaginationStatus } from "convex/react";
import { useDeferredValue, useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";

import { opened, results, title, type Result, type Space } from "../../lib/workspace";
import { Icon } from "./icon";
import { SpaceName } from "./space-name";
import { router } from "./lib/client";
import { Banner, Empty, Loading, pending, Region } from "./ui";

/** How many matches of each kind one space answers at first. */
const FIRST = 8;
/** How many spaces a page of the search reads. */
const SPACES = 32;
/** How many pages of a private space a page of its title search opens. */
const PRIVATE = 256;

/**
 * Search over every space: a shared space's titles and block text by its search indexes, a
 * private space's titles opened on this device, since its sealed text matches nothing on the
 * deployment (docs/spec/fields/sealed.yaml, Unindexed).
 */
export function SearchPalette(props: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}): ReactElement {
  const [query, setQuery] = useState("");
  const deferred = useDeferredValue(query.trim());
  return (
    <Dialog.Root
      open={props.open}
      onOpenChange={(open) => {
        props.onOpenChange(open);
        if (!open) setQuery("");
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="backdrop" />
        <Dialog.Popup className="dialog palette" aria-label="Search">
          <div className="paletteField">
            <Icon name="search" size={20} className="muted" />
            <input
              autoFocus
              aria-label="Search"
              placeholder="Search pages and text"
              value={query}
              onChange={(event) => setQuery(event.currentTarget.value)}
            />
            <kbd>esc</kbd>
          </div>
          <div className="paletteResults">
            {deferred === "" ? (
              <p className="paletteHint">Type to search titles and text in every space.</p>
            ) : (
              <Spaces query={deferred} close={() => props.onOpenChange(false)} />
            )}
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/**
 * Every space's matches, in the spaces' order as their pages land. "No results" stands only where
 * nothing else does: no group with a match, no search still loading and none that can read
 * further (`style.css`, `.paletteEmpty`), so an empty page with more behind it never reads as none.
 */
function Spaces(props: { query: string; close: () => void }): ReactElement {
  const {
    results: spaces,
    status,
    loadMore,
  } = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: SPACES });
  if (status === "LoadingFirstPage") return <Loading />;
  return (
    <>
      {spaces.map((space) => (
        <Region
          key={space.space._id}
          fallback={(failure) => (pending(failure) ? null : <Banner failure={failure} />)}
        >
          {space.space.kind === "private" ? (
            <Private space={space} query={props.query} close={props.close} />
          ) : (
            <Shared space={space} query={props.query} close={props.close} />
          )}
        </Region>
      ))}
      <Further status={status} label="Search more spaces" onClick={() => loadMore(SPACES)} />
      <div className="paletteEmpty">
        <Empty icon="search" title={`No results for “${props.query}”`} />
      </div>
    </>
  );
}

/** What stands after a paginated list: its next page loading, or the control that reads it. */
function Further(props: {
  status: PaginationStatus;
  label: string;
  onClick: () => void;
}): ReactElement | null {
  if (props.status === "LoadingMore") return <Loading />;
  if (props.status !== "CanLoadMore") return null;
  return (
    <button className="paletteRow paletteMore" type="button" onClick={props.onClick}>
      <Icon name="search" size={18} className="muted" />
      <span className="rowTitle">{props.label}</span>
    </button>
  );
}

function Shared(props: { space: Space; query: string; close: () => void }): ReactElement | null {
  const args = { space: props.space.space._id, query: props.query };
  const titles = usePaginatedQuery(api.pages.search, args, { initialNumItems: FIRST });
  const hits = usePaginatedQuery(api.blocks.search, args, { initialNumItems: FIRST });
  if (titles.status === "LoadingFirstPage" || hits.status === "LoadingFirstPage")
    return <Loading />;
  const status =
    titles.status === "LoadingMore" || hits.status === "LoadingMore"
      ? "LoadingMore"
      : titles.status === "CanLoadMore" || hits.status === "CanLoadMore"
        ? "CanLoadMore"
        : "Exhausted";
  return (
    <Group
      space={props.space}
      results={results(titles.results, hits.results, props.query)}
      status={status}
      onMore={() => {
        if (titles.status === "CanLoadMore") titles.loadMore(FIRST);
        if (hits.status === "CanLoadMore") hits.loadMore(FIRST);
      }}
      close={props.close}
    />
  );
}

function Private(props: { space: Space; query: string; close: () => void }): ReactElement | null {
  const pages = usePaginatedQuery(
    api.pages.list,
    { space: props.space.space._id },
    { initialNumItems: PRIVATE },
  );
  if (pages.status === "LoadingFirstPage") return <Loading />;
  return (
    <Group
      space={props.space}
      results={opened(pages.results, props.query)}
      status={pages.status}
      onMore={() => pages.loadMore(PRIVATE)}
      close={props.close}
    />
  );
}

function Group(props: {
  space: Space;
  results: Result[];
  status: PaginationStatus;
  onMore: () => void;
  close: () => void;
}): ReactElement | null {
  if (props.results.length === 0 && props.status === "Exhausted") return null;
  const pages = props.results.filter((result) => result.kind === "page");
  const text = props.results.filter((result) => result.kind === "text");
  const go = (page: Result): void => {
    router.go({ kind: "page", id: page.kind === "page" ? page.page._id : page.hit.page });
    props.close();
  };
  return (
    <section className="paletteGroup">
      <h3 className="sectionLabel">
        {props.space.space.kind === "private" ? (
          <Icon name="locked" size={16} className="sealedGlyph" />
        ) : null}
        <SpaceName space={props.space} />
      </h3>
      {pages.map((result) =>
        result.kind === "page" ? (
          <button
            key={result.page._id}
            className="paletteRow"
            type="button"
            onClick={() => go(result)}
          >
            {result.page.icon === undefined ? (
              <Icon name="page" size={18} className="muted" />
            ) : (
              <span className="emoji">{result.page.icon}</span>
            )}
            <span className="rowTitle">{title(result.page) || "Untitled"}</span>
          </button>
        ) : null,
      )}
      {text.length === 0 ? null : <h4 className="paletteSub">In pages</h4>}
      {text.map((result) =>
        result.kind === "text" ? (
          <button
            key={result.hit._id}
            className="paletteRow"
            type="button"
            onClick={() => go(result)}
          >
            <Icon name="text" size={18} className="muted" />
            <span className="snippet">
              {result.snippet.text.slice(0, result.snippet.from)}
              <mark>{result.snippet.text.slice(result.snippet.from, result.snippet.to)}</mark>
              {result.snippet.text.slice(result.snippet.to)}
            </span>
          </button>
        ) : null,
      )}
      <Further status={props.status} label="More results" onClick={props.onMore} />
    </section>
  );
}
