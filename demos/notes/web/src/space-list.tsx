import { usePaginatedQuery, useQuery } from "convex/react";
import { Plus, ShieldCheck, Users } from "lucide-react";
import { memo, useMemo, useRef, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import {
  PAGE,
  spaceDetail,
  spaceEditable,
  spaceTitle,
  pageTitle,
  type Edit,
  type Page,
} from "../../lib/workspace";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

import { client, clock, router } from "./lib/client";
import { useSignal } from "./lib/signal";
import { useLock } from "./keys";
import { Line } from "./line";
import { Rows } from "./rows";
import { useShell } from "./shell";
import { Loading, More } from "./ui";

/** How many pages of a space's list a screen asks for at a time. */

/**
 * The middle pane at desktop width, as Linear's list beside an open issue: the open page's space,
 * whether it is sealed or shared, and its pages, the last edited first, each with who edited it.
 */
export const SpaceList = memo(function SpaceList(props: {
  space: Id<"spaces">;
  open: Id<"pages">;
}): ReactElement {
  const shell = useShell();
  const answer = useQuery(api.spaces.get, { id: props.space });
  const pages = usePages(props.space);
  const lock = useLock();
  const scroller = useRef<HTMLDivElement>(null);
  if (answer === undefined)
    return (
      <aside className="w-75 shrink-0 border-r max-[1099px]:hidden" aria-label="Pages">
        <Loading />
      </aside>
    );
  const sealed = answer.space.kind === "private";
  const editable = spaceEditable(answer, lock);
  const detail = spaceDetail(answer);
  const add = (): void => {
    write(props.space).catch(shell.report);
  };
  const Glyph = sealed ? ShieldCheck : Users;
  return (
    <aside
      className="flex h-full w-75 shrink-0 flex-col border-r max-[1099px]:hidden"
      aria-label="Pages"
    >
      <header className="flex h-12 shrink-0 items-center gap-1 px-2">
        <Button
          variant="ghost"
          className="h-10 min-w-0 flex-1 justify-start gap-2 px-2"
          onClick={() => router.go({ kind: "space", id: props.space })}
        >
          <Glyph className="text-muted-foreground" />
          <span className="grid min-w-0 text-left">
            <span className="truncate text-[0.8125rem] font-semibold">{spaceTitle(answer)}</span>
            <span className="truncate text-xs font-normal text-muted-foreground">{detail}</span>
          </span>
        </Button>
        {editable ? (
          <Tooltip>
            <TooltipTrigger
              render={<Button variant="ghost" size="icon-sm" aria-label="New page" />}
              onClick={add}
            >
              <Plus />
            </TooltipTrigger>
            <TooltipContent>New page</TooltipContent>
          </Tooltip>
        ) : null}
      </header>
      <div
        ref={scroller}
        className="flex min-h-0 flex-1 flex-col overflow-auto px-2 pb-6"
        data-loaded={pages.results.length}
      >
        {pages.status === "LoadingFirstPage" ? (
          <Loading />
        ) : pages.results.length === 0 && pages.status === "Exhausted" ? (
          <p className="px-2 py-2 text-xs text-muted-foreground">
            {editable
              ? "No pages yet. New page starts one, and everyone in the space sees it."
              : "No pages yet."}
          </p>
        ) : (
          <>
            <Rows
              items={pages.results}
              scroller={scroller}
              id={(page) => page._id}
              row={(page) => (
                <PageLine
                  page={page}
                  edit={pages.edits.get(page._id)}
                  open={page._id === props.open}
                />
              )}
            />
            <More status={pages.status} onMore={() => pages.loadMore(PAGE)} />
          </>
        )}
      </div>
    </aside>
  );
});

/**
 * Write: a new Untitled page at the top of `space`, opened. A sealed space's title is sealed, so
 * it starts as an empty sealed one.
 */
export async function write(space: Id<"spaces">): Promise<void> {
  const page = await client.mutation(api.pages.create, {
    space,
    parent: null,
    after: null,
    title: "",
  });
  router.go({ kind: "page", id: page });
}

/**
 * A space's pages, the last edited first (`pages:list`), and each one's last edit (`pages:edits`),
 * a page of each at a time: the list runs over the store offline, the edits are the deployment's.
 */
export function usePages(space: Id<"spaces">) {
  const pages = usePaginatedQuery(api.pages.list, { space }, { initialNumItems: PAGE });
  const edits = usePaginatedQuery(api.pages.edits, { space }, { initialNumItems: PAGE });
  const byPage = useMemo(
    () => new Map(edits.results.map((edit) => [edit.page, edit])),
    [edits.results],
  );
  return {
    status: pages.status,
    results: pages.results,
    edits: byPage,
    loadMore: (count: number): void => {
      pages.loadMore(count);
      edits.loadMore(count);
    },
  };
}

/**
 * One page in the list: its name, who edited it last ("Edited by Kim"), and when, on the right,
 * as `pages:edits` answers them, and no edit at all until it has. A title keystroke answers the
 * list anew with only its own row changed, so only that line renders.
 */
export const PageLine = memo(function PageLine(props: {
  page: Page;
  edit: Edit | undefined;
  open: boolean;
}): ReactElement {
  const { page, edit } = props;
  const now = useSignal(clock.now);
  return (
    <Line
      title={
        <>
          {page.icon === undefined ? (
            <span className="page-glyph" aria-hidden />
          ) : (
            <span className="mr-1.5 inline-flex w-4 justify-center align-[-2px]">{page.icon}</span>
          )}
          {pageTitle(page)}
        </>
      }
      sub={
        edit === undefined ? undefined : edit.by === null ? "Edited by you" : `Edited by ${edit.by}`
      }
      at={edit === undefined ? undefined : { at: edit.at, now }}
      current={props.open}
      onOpen={() => router.go({ kind: "page", id: page._id })}
    />
  );
});
