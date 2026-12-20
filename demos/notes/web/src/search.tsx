import { FileText } from "lucide-react";
import { type PaginationStatus, usePaginatedQuery } from "convex/react";
import { useDeferredValue, useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";

import {
  opened,
  results,
  SPACES,
  spaceTitle,
  pageTitle,
  type Result,
  type Space,
} from "../../lib/workspace";
import {
  Command,
  CommandDialog,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import { Named } from "./page";
import { router } from "./lib/client";
import { unheld } from "../../lib/failure";
import { Banner, Empty, Loading, Region } from "./ui";

/** How many matches of each kind one space answers at first. */
const FIRST = 8;

/**
 * Search over every space: a shared space's titles and block text by its search indexes, a
 * sealed space's titles opened on this device, since its sealed text matches nothing on the
 * deployment (docs/spec/fields/sealed.yaml, Unindexed).
 */
export function SearchPalette(props: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}): ReactElement {
  const [query, setQuery] = useState("");
  const deferred = useDeferredValue(query.trim());
  return (
    <CommandDialog
      title="Search"
      description="Search titles and text in every space"
      open={props.open}
      onOpenChange={(open) => {
        props.onOpenChange(open);
        if (!open) setQuery("");
      }}
    >
      <Command shouldFilter={false}>
        <CommandInput
          autoFocus
          placeholder="Search pages and text"
          value={query}
          onValueChange={setQuery}
        />
        <CommandList className="group/results max-h-[min(28rem,60dvh)]">
          {deferred === "" ? (
            <p className="px-3 py-6 text-center text-sm text-muted-foreground">
              Search titles and text in every space.
            </p>
          ) : (
            <Spaces query={deferred} close={() => props.onOpenChange(false)} />
          )}
        </CommandList>
      </Command>
    </CommandDialog>
  );
}

/**
 * Every space's matches, in the spaces' order as their pages land. "No results" stands only where
 * nothing else does: no group with a match, no search still loading and none that can read
 * further, so an empty page with more behind it never reads as none.
 */
function Spaces(props: { query: string; close: () => void }): ReactElement {
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: SPACES });
  if (spaces.status === "LoadingFirstPage") return <Loading />;
  return (
    <>
      {spaces.results.map((space) => (
        <Region
          key={space.space._id}
          fallback={(failure) => (unheld(failure) ? null : <Banner failure={failure} />)}
        >
          {space.space.kind === "private" ? (
            <Private space={space} query={props.query} close={props.close} />
          ) : (
            <Shared space={space} query={props.query} close={props.close} />
          )}
        </Region>
      ))}
      <Further
        status={spaces.status}
        label="Search more spaces"
        onSelect={() => spaces.loadMore(SPACES)}
      />
      <div className="group-has-[[cmdk-group],[role=status],[data-more]]/results:hidden">
        <Empty
          title={`Nothing matches “${props.query}”`}
          body="Sealed spaces match titles only: their text is sealed, so only your devices read it."
        />
      </div>
    </>
  );
}

/** What stands after a paginated list: its next page loading, or the row that reads it. */
function Further(props: {
  status: PaginationStatus;
  label: string;
  onSelect: () => void;
}): ReactElement | null {
  if (props.status === "LoadingMore") return <Loading />;
  if (props.status !== "CanLoadMore") return null;
  return (
    <CommandItem
      data-more=""
      value={props.label}
      className="mx-1 text-muted-foreground"
      onSelect={props.onSelect}
    >
      {props.label}
    </CommandItem>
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
      further={{
        status,
        onMore: () => {
          if (titles.status === "CanLoadMore") titles.loadMore(FIRST);
          if (hits.status === "CanLoadMore") hits.loadMore(FIRST);
        },
      }}
      close={props.close}
    />
  );
}

function Private(props: { space: Space; query: string; close: () => void }): ReactElement | null {
  const pages = usePaginatedQuery(
    api.pages.list,
    { space: props.space.space._id },
    { initialNumItems: FIRST },
  );
  if (pages.status === "LoadingFirstPage") return <Loading />;
  return (
    <Group
      space={props.space}
      results={opened(pages.results, props.query)}
      further={{ status: pages.status, onMore: () => pages.loadMore(FIRST) }}
      close={props.close}
    />
  );
}

function Group(props: {
  space: Space;
  results: Result[];
  /** A search the deployment pages: how far it has read, and reading on. */
  further?: { status: PaginationStatus; onMore: () => void };
  close: () => void;
}): ReactElement | null {
  const further = props.further;
  if (props.results.length === 0 && (further === undefined || further.status === "Exhausted"))
    return null;
  const id = props.space.space._id;
  const go = (page: Result): void => {
    router.go({ kind: "page", id: page.kind === "page" ? page.page._id : page.hit.page });
    props.close();
  };
  return (
    <CommandGroup heading={spaceTitle(props.space)}>
      {props.results.map((result) =>
        result.kind === "page" ? (
          <CommandItem
            key={result.page._id}
            value={`${id}:${result.page._id}`}
            onSelect={() => go(result)}
          >
            {result.page.icon === undefined ? (
              <FileText className="text-muted-foreground" />
            ) : (
              <span className="w-4 text-center">{result.page.icon}</span>
            )}
            <span className="truncate">{pageTitle(result.page)}</span>
          </CommandItem>
        ) : (
          <CommandItem
            key={result.hit._id}
            value={`${id}:${result.hit._id}`}
            onSelect={() => go(result)}
          >
            <span className="flex min-w-0 flex-col gap-0.5">
              <span className="truncate">
                <Named id={result.hit.page} />
              </span>
              <span className="line-clamp-2 text-muted-foreground">
                {result.snippet.text.slice(0, result.snippet.from)}
                <mark className="bg-transparent font-medium text-foreground">
                  {result.snippet.text.slice(result.snippet.from, result.snippet.to)}
                </mark>
                {result.snippet.text.slice(result.snippet.to)}
              </span>
            </span>
          </CommandItem>
        ),
      )}
      {further === undefined ? null : (
        <Further status={further.status} label="More results" onSelect={further.onMore} />
      )}
    </CommandGroup>
  );
}
