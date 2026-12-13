import { usePaginatedQuery, useQuery } from "convex/react";
import { FileText, Plus, ShieldCheck, Users } from "lucide-react";
import { memo, useEffect, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { title, type Page } from "../../lib/workspace";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

import { client, router } from "./lib/client";
import { Line } from "./line";
import { useShell } from "./shell";
import { SpaceName } from "./space-name";
import { Loading, Region } from "./ui";

/** How many of a space's pages one page of `pages:list` loads. */
const PAGE = 64;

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
  const pages = usePaginatedQuery(
    api.pages.list,
    { space: props.space },
    { initialNumItems: PAGE },
  );
  const { status, loadMore } = pages;
  useEffect(() => {
    if (status === "CanLoadMore") loadMore(PAGE);
  }, [status, loadMore]);
  if (answer === undefined)
    return (
      <aside className="w-75 shrink-0 border-r max-[1099px]:hidden" aria-label="Pages">
        <Loading />
      </aside>
    );
  const sealed = answer.space.kind === "private";
  const editable = answer.member.role !== "viewer";
  const rows = pages.results;
  const detail = [
    sealed ? "Sealed" : "Shared",
    ...(editable ? [] : ["View only"]),
    ...(status === "Exhausted" && rows.length > 0
      ? [rows.length === 1 ? "1 page" : `${rows.length} pages`]
      : []),
  ].join(" · ");
  const add = (): void => {
    write(props.space, sealed).catch(shell.report);
  };
  const now = Date.now();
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
            <span className="truncate text-[0.8125rem] font-semibold">
              <SpaceName space={answer} />
            </span>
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
      <div className="flex min-h-0 flex-1 flex-col overflow-auto px-2 pb-6">
        {status === "LoadingFirstPage" ? (
          <Loading />
        ) : rows.length === 0 ? (
          <p className="px-2 py-2 text-xs text-muted-foreground">
            {editable
              ? "No pages yet. New page starts one, and everyone in the space sees it."
              : "No pages yet."}
          </p>
        ) : (
          rows.map((page) => (
            <Region key={page._id} fallback={() => null}>
              <PageLine page={page} open={page._id === props.open} now={now} />
            </Region>
          ))
        )}
      </div>
    </aside>
  );
});

/**
 * Write: a new Untitled page at the top of `space`, opened. A sealed space's title is sealed, so
 * it starts as an empty sealed one.
 */
export async function write(space: Id<"spaces">, sealed: boolean): Promise<void> {
  const page = await client.mutation(api.pages.create, {
    space,
    parent: null,
    after: null,
    title: "",
    ...(sealed ? { sealed: "" } : {}),
  });
  router.go({ kind: "page", id: page });
}

/** One page in the list: its name, who edited it last ("Edited by Kim"), and when, on the right. */
export function PageLine(props: { page: Page; open: boolean; now: number }): ReactElement {
  const { page } = props;
  const last = useQuery(api.pages.edited, { id: page._id });
  return (
    <Line
      title={
        <>
          <span className="mr-1.5 inline-flex w-4 justify-center align-[-2px]">
            {page.icon === undefined ? (
              <FileText className="size-4 text-muted-foreground" />
            ) : (
              page.icon
            )}
          </span>
          {title(page) || "Untitled"}
        </>
      }
      sub={
        last === undefined || last === null
          ? "Edited"
          : last.by === null
            ? "Edited by you"
            : `Edited by ${last.by}`
      }
      at={{ at: last?.at ?? page.updatedAt, now: props.now }}
      current={props.open}
      onOpen={() => router.go({ kind: "page", id: page._id })}
    />
  );
}
