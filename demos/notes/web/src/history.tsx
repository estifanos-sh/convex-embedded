import type { EmbeddedRevision } from "@estifanos-sh/convex-embedded/browser";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { X } from "lucide-react";
import { useEffect, useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { Button } from "@/components/ui/button";

import { numbers } from "../../lib/kinds";
import { body, LOCKED } from "../../lib/workspace";

import { type Attempt } from "../../lib/failure";
import { unexplained, why } from "../../lib/refused";
import { Banner, Details, Loading, when } from "./ui";
import { failures } from "./lib/client";

/**
 * What a savepoint kept of the page's body, to read before restoring it. A sealed page's kept
 * blocks open only in the page itself (docs/spec/fields/sealed.yaml, Bound), so they read locked.
 */
function Kept(props: { page: Id<"pages">; revId: string }): ReactElement {
  const kept = useQuery(api.rev.blocks, { id: props.page, revId: props.revId });
  if (kept === undefined) return <Loading />;
  const opened = kept.map((block) => ({ ...block, ...body(block) }));
  const shown = numbers(opened);
  return (
    <div className="kept" aria-label="What this version holds">
      {opened.map(({ block, depth, type, content, props: shape }, at) => {
        const number = shown[at] ?? 1;
        const marker =
          type === "bulletListItem"
            ? "•"
            : type === "numberedListItem"
              ? `${number}.`
              : type === "checkListItem"
                ? shape.checked === true
                  ? "☑"
                  : "☐"
                : null;
        return (
          <p key={block} data-type={type} style={{ paddingLeft: `${depth * 20}px` }}>
            {marker === null ? null : <span className="marker">{marker}</span>}
            <span>{content.text}</span>
          </p>
        );
      })}
    </div>
  );
}

const day = new Intl.DateTimeFormat(undefined, { weekday: "long" });
const date = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric" });

/** The strip's end label for `at`: the weekday within the last week, else the date. */
function label(at: number, now: number): string {
  return now - at < 6 * 86_400_000 ? day.format(at) : date.format(at);
}

/** What the panel says of one revision: a line naming it, and a line on what restoring does. */
function described(revision: EmbeddedRevision): { what: string; why: string; verb: string } {
  if (revision.origin === "rejected")
    return {
      what: `Your edit from ${when(revision.createdAt)} wasn't saved`,
      why: `Not saved. ${why(revision)} Restoring writes it again.`,
      verb: "Restore this edit",
    };
  if (revision.deleted)
    return {
      what: `Deleted ${when(revision.createdAt)}`,
      why: "Restoring brings the page back.",
      verb: "Restore this version",
    };
  const value: unknown = revision.value;
  const kept =
    typeof value === "object" && value !== null && "title" in value ? value.title : undefined;
  const title = kept instanceof ArrayBuffer ? LOCKED : typeof kept === "string" ? kept : "";
  return {
    what: `Version saved ${when(revision.createdAt)}`,
    why: `Titled ${title === "" ? "Untitled" : `“${title}”`}. Restoring puts back the title and every block as they were.`,
    verb: "Restore this version",
  };
}

/**
 * A page's history as a strip along time under the page: each saved version and each write of it
 * the deployment refused, kept as a revision rather than lost (Principle 5). Choosing one says what
 * it is; restoring writes its values back as an ordinary replicated mutation, so every device
 * converges on it. No API names the device that wrote a revision, so its tick carries no colour.
 */
/** How many revisions a page of the history reads. */
const PAGE = 64;

export function History(props: {
  page: Id<"pages">;
  sealed: boolean;
  now: number;
  selected: EmbeddedRevision | null;
  onSelect: (revision: EmbeddedRevision | null) => void;
  onClose: () => void;
}): ReactElement {
  const listed = usePaginatedQuery(api.rev.list, { id: props.page }, { initialNumItems: PAGE });
  const loading = listed.status === "LoadingFirstPage";
  const { status, loadMore } = listed;
  useEffect(() => {
    if (status === "CanLoadMore") loadMore(PAGE);
  }, [status, loadMore]);
  const save = useMutation(api.rev.create);
  const restore = useMutation(api.rev.restore);
  const [attempt, setAttempt] = useState<Attempt>({ kind: "idle" });
  const run = async (write: () => Promise<unknown>): Promise<void> => {
    setAttempt({ kind: "asked" });
    try {
      await write();
      setAttempt({ kind: "idle" });
    } catch (error) {
      setAttempt({ kind: "failed", failure: failures.decode(error) });
    }
  };
  const revisions = listed.results
    .filter((revision) => revision.status === "retained")
    .sort((left, right) => left.createdAt - right.createdAt);
  const { selected, now, onClose } = props;
  useEffect(() => {
    const close = (event: KeyboardEvent): void => {
      if (event.key === "Escape" && !event.defaultPrevented) onClose();
    };
    document.addEventListener("keydown", close);
    return () => document.removeEventListener("keydown", close);
  }, [onClose]);
  const first = revisions[0]?.createdAt ?? now;
  const span = Math.max(now - first, 1);
  const shown = selected === null ? null : described(selected);
  return (
    <section className="scrub" aria-label="History">
      <header className="scrubHead">
        <div className="scrubText">
          <p className="scrubWhat">{shown?.what ?? "History"}</p>
          <p className="scrubWhy">
            {shown?.why ??
              (loading
                ? ""
                : revisions.length === 0
                  ? "Save a version to come back to. An edit that can't be saved is kept here too."
                  : "Choose a mark on the line to see what it holds.")}
          </p>
          {selected?.origin === "rejected" && unexplained(selected) !== undefined ? (
            <Details code={unexplained(selected)} />
          ) : null}
        </div>
        <Button variant="ghost" size="icon-sm" aria-label="Close history" onClick={onClose}>
          <X />
        </Button>
      </header>
      {loading ? (
        <Loading />
      ) : revisions.length === 0 ? null : (
        <>
          <div className="ticks" role="group" aria-label="Versions">
            {revisions.map((revision) => (
              <button
                key={revision.revId}
                className="tick"
                type="button"
                data-refused={revision.origin === "rejected" ? "" : undefined}
                aria-pressed={selected?.revId === revision.revId}
                aria-label={described(revision).what}
                title={described(revision).what}
                style={{ left: `${((revision.createdAt - first) / span) * 100}%` }}
                onClick={() => props.onSelect(selected?.revId === revision.revId ? null : revision)}
              />
            ))}
          </div>
          <div className="tickLabels">
            <span>{label(first, now)}</span>
            <span>Now</span>
          </div>
        </>
      )}
      {selected === null ||
      props.sealed ||
      selected.origin === "rejected" ||
      selected.deleted ? null : (
        <Kept page={props.page} revId={selected.revId} />
      )}
      {attempt.kind === "failed" ? <Banner failure={attempt.failure} /> : null}
      <div className="scrubActions">
        <Button
          variant="secondary"
          disabled={attempt.kind === "asked"}
          onClick={() => void run(async () => props.onSelect(await save({ id: props.page })))}
        >
          Save a version
        </Button>
        {selected === null || shown === null ? null : (
          <Button
            disabled={attempt.kind === "asked"}
            onClick={() =>
              void run(async () => {
                await restore({ id: props.page, revId: selected.revId });
                props.onSelect(null);
              })
            }
          >
            {shown.verb}
          </Button>
        )}
      </div>
    </section>
  );
}
