import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useEffect, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { title, type Page } from "../../lib/workspace";
import { Icon } from "./icon";
import { router } from "./lib/client";
import { useShell } from "./shell";
import { brief, Loading, Region, when } from "./ui";

/** How many of a space's pages one page of `pages:list` loads. */
const PAGE = 64;

/**
 * The middle pane at desktop width, as Linear's list beside an open issue: the open page's space,
 * whether it is sealed or shared, and its pages, the last edited first, each with who edited it.
 */
export function SpaceList(props: { space: Id<"spaces">; open: Id<"pages"> }): ReactElement {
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
  const create = useMutation(api.pages.create);
  if (answer === undefined)
    return (
      <aside className="listPane" aria-label="Pages">
        <Loading />
      </aside>
    );
  const home = answer.space.home;
  const sealed = answer.space.kind === "private";
  const editable = answer.member.role !== "viewer";
  const rows = pages.results.filter((page) => page._id !== home);
  const detail = [
    sealed ? "Sealed" : "Shared",
    ...(editable ? [] : ["View only"]),
    ...(status === "Exhausted" && rows.length > 0
      ? [rows.length === 1 ? "1 page" : `${rows.length} pages`]
      : []),
  ].join(" · ");
  const add = (): void => {
    create({
      space: props.space,
      parent: null,
      after: null,
      title: "",
      ...(sealed ? { sealed: "" } : {}),
    }).then((page) => router.go({ kind: "page", id: page }), shell.report);
  };
  const now = Date.now();
  return (
    <aside className="listPane" aria-label="Pages">
      <header className="listHead">
        <button
          className="listSpace"
          type="button"
          disabled={home === undefined}
          aria-current={home === props.open ? "page" : undefined}
          onClick={() => home !== undefined && router.go({ kind: "page", id: home })}
        >
          <Icon name={sealed ? "sealed" : "shared"} size={18} className="rowGlyph" />
          <span className="listSpaceText">
            <span className="listSpaceName">
              {home === undefined ? null : <HomeTitle id={home} />}
            </span>
            <span className="listSpaceDetail">{detail}</span>
          </span>
        </button>
        {editable ? (
          <button
            className="iconButton small"
            type="button"
            aria-label="New page"
            title="New page"
            onClick={add}
          >
            <Icon name="new" size={18} />
          </button>
        ) : null}
      </header>
      <div className="listScroll">
        {status === "LoadingFirstPage" ? (
          <Loading />
        ) : rows.length === 0 ? (
          <p className="listEmpty">
            {editable
              ? "No pages yet. New page starts one, and everyone in the space sees it."
              : "No pages yet."}
          </p>
        ) : (
          rows.map((page) => (
            <PageLine key={page._id} page={page} open={page._id === props.open} now={now} />
          ))
        )}
      </div>
    </aside>
  );
}

function HomeTitle(props: { id: Id<"pages"> }): ReactElement | null {
  const answer = useQuery(api.pages.get, { id: props.id });
  if (answer === undefined) return null;
  return <>{answer === null ? "Untitled space" : title(answer.page) || "Untitled space"}</>;
}

/** One page in the list: its name, who edited it last ("Edited by Ada"), and when, on the right. */
function PageLine(props: { page: Page; open: boolean; now: number }): ReactElement {
  const { page } = props;
  return (
    <button
      className="line"
      type="button"
      aria-current={props.open ? "page" : undefined}
      onClick={() => router.go({ kind: "page", id: page._id })}
    >
      <span className="lineTitle">
        {page.icon === undefined ? null : (
          <span className="emoji" aria-hidden="true">
            {page.icon}
          </span>
        )}
        {title(page) || "Untitled"}
      </span>
      <Region fallback={() => null}>
        <Edited id={page._id} at={page.updatedAt} now={props.now} />
      </Region>
    </button>
  );
}

/** Who wrote the page last and when, as `pages:edited` answers; the row's own write until it does. */
function Edited(props: { id: Id<"pages">; at: number; now: number }): ReactElement {
  const last = useQuery(api.pages.edited, { id: props.id });
  const at = last?.at ?? props.at;
  return (
    <>
      <span className="lineSub">
        {last === undefined || last === null
          ? "Edited"
          : last.by === null
            ? "Edited by you"
            : `Edited by ${last.by}`}
      </span>
      <time className="lineTime" dateTime={new Date(at).toISOString()} title={when(at)}>
        {brief(at, props.now)}
      </time>
    </>
  );
}
