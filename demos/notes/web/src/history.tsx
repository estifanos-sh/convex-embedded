import type { EmbeddedRevision } from "@estifanos-sh/convex-embedded/browser";
import { useMutation, useQuery } from "convex/react";
import { X } from "lucide-react";
import { useEffect, useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { Button } from "@/components/ui/button";

import { body, LOCKED } from "../../lib/workspace";

import { type Attempt } from "../../lib/failure";
import { Banner, Loading, when } from "./ui";
import { failures } from "./lib/client";

/** Why the deployment refused a write, as one line. */
const REASONS: Record<NonNullable<EmbeddedRevision["code"]>, string> = {
  EMBEDDED_REJECTED: "the server checked it again when it arrived and turned it down",
  EMBEDDED_INADMISSIBLE: "it was larger than one save can hold",
  EMBEDDED_REPLAY_RECLAIMED: "it waited offline longer than the server keeps its place",
};

/** A refused revision's reason: the handler's own code where it threw one, else the refusal's. */
export function reason(revision: EmbeddedRevision): string {
  const data: unknown = revision.data;
  const code = typeof data === "object" && data !== null && "code" in data ? data.code : undefined;
  if (code === "LOCKED") return "the page was locked before it arrived";
  if (code === "FORBIDDEN")
    return "your role in the space stopped allowing edits before it arrived";
  return revision.code === undefined ? "the server turned it down" : REASONS[revision.code];
}

/**
 * What a savepoint kept of the page's body, to read before restoring it. A sealed page's kept
 * blocks open only in the page itself (docs/spec/fields/sealed.yaml, Bound), so they read locked.
 */
function Kept(props: { page: Id<"pages">; revId: string }): ReactElement {
  const kept = useQuery(api.rev.blocks, { id: props.page, revId: props.revId });
  if (kept === undefined) return <Loading />;
  const counts: number[] = [];
  return (
    <div className="kept" aria-label="What this version holds">
      {kept.map(({ block, depth, type, ...held }) => {
        const { content, props: shape } = body(held);
        counts.length = depth + 1;
        const number = type === "numberedListItem" ? (counts[depth] ?? 0) + 1 : 0;
        counts[depth] = number;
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
      why: `Not saved because ${reason(revision)}. Restoring writes it again.`,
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
export function History(props: {
  page: Id<"pages">;
  sealed: boolean;
  now: number;
  selected: EmbeddedRevision | null;
  onSelect: (revision: EmbeddedRevision | null) => void;
  onRestored: () => void;
  onClose: () => void;
}): ReactElement {
  const listed = useQuery(api.rev.list, {
    id: props.page,
    paginationOpts: { cursor: null, numItems: 64 },
  });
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
  const revisions = (listed?.page ?? [])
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
              (listed === undefined
                ? ""
                : revisions.length === 0
                  ? "Save a version to come back to. An edit that can't be saved is kept here too."
                  : "Choose a mark on the line to see what it holds.")}
          </p>
        </div>
        <Button variant="ghost" size="icon-sm" aria-label="Close history" onClick={onClose}>
          <X />
        </Button>
      </header>
      {listed === undefined ? (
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
                props.onRestored();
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
