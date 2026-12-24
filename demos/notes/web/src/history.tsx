import type { EmbeddedRowRevision } from "@estifanos-sh/convex-embedded/browser";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { X } from "lucide-react";
import { useEffect, useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { Button } from "@/components/ui/button";

import { numbers } from "../../lib/kinds";
import { body, PAGE } from "../../lib/workspace";
import { dayOf } from "../../lib/when";

import {
  called,
  keptText,
  keptTitle,
  strip,
  unexplained,
  unsavedTitle,
  why,
  type Unsaved,
} from "../../lib/refused";
import { useShell } from "./shell";
import { Banner, Details, Loading, More, when } from "./ui";
import { failures } from "./lib/client";
import { Submission } from "../../lib/submission";
import { useSignal } from "../../lib/hooks";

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

/** One edit of the page the deployment refused: when, why, and the text it kept, to copy. */
function Refused(props: { refusal: Unsaved }): ReactElement {
  const shell = useShell();
  const { refusal } = props;
  const kept = keptText(refusal);
  const code = unexplained(called(refusal));
  return (
    <li className="py-2">
      <p className="font-medium">{unsavedTitle(refusal)}</p>
      <p className="text-muted-foreground">
        {when(refusal.createdAt)}. {why(called(refusal))}
      </p>
      {kept === undefined ? null : (
        <div className="mt-1 flex items-start justify-between gap-2">
          <span className="whitespace-pre-wrap">{kept}</span>
          <Button
            variant="outline"
            size="xs"
            onClick={() => navigator.clipboard.writeText(kept).catch(shell.report)}
          >
            Copy
          </Button>
        </div>
      )}
      {code === undefined ? null : <Details code={code} />}
    </li>
  );
}

/** What the panel says of one revision: a line naming it, and a line on what restoring does. */
function described(revision: EmbeddedRowRevision): { what: string; why: string; verb: string } {
  if (revision.origin === "rejected")
    return {
      what: `Your edit from ${when(revision.createdAt)} wasn't saved`,
      why: `Not saved. ${why(revision)} Restoring writes it again.`,
      verb: "Restore this edit",
    };
  if (revision.origin === "replaced")
    return {
      what: `Your edit from ${when(revision.createdAt)}, as you typed it`,
      why: "Saved, but not as you typed it, since the page had changed. Restoring writes what you typed.",
      verb: "Restore this edit",
    };
  if (revision.deleted)
    return {
      what: `Deleted ${when(revision.createdAt)}`,
      why: "Restoring brings the page back.",
      verb: "Restore this version",
    };
  const title = keptTitle(revision);
  return {
    what: `Version saved ${when(revision.createdAt)}`,
    why: `Titled ${title === undefined ? "Untitled" : `“${title}”`}. Restoring puts back the title and every block as they were.`,
    verb: "Restore this version",
  };
}

/**
 * A page's history as a strip along time under the page: each saved version and each write of it
 * the deployment refused, kept as a revision rather than lost (Principle 5). Choosing one says what
 * it is; restoring writes its values back as an ordinary replicated mutation, so every device
 * converges on it. Under the strip is every edit of the page and its blocks that wasn't saved,
 * dismissed or not, one of a block since deleted among them (`rev:refused`). No API names the device that wrote a revision, so its tick carries no colour.
 */
/** How many revisions a page of the history reads. */

export function History(props: {
  page: Id<"pages">;
  sealed: boolean;
  /** Whether this device writes in the page's space (`spaceEditable`): it saves and restores. */
  editable: boolean;
  now: number;
  onClose: () => void;
}): ReactElement {
  const listed = usePaginatedQuery(api.rev.list, { id: props.page }, { initialNumItems: PAGE });
  const refused = usePaginatedQuery(
    api.rev.refused,
    { place: props.page },
    { initialNumItems: PAGE },
  );
  const loading = listed.status === "LoadingFirstPage" || refused.status === "LoadingFirstPage";
  const [chosen, setChosen] = useState<string | null>(null);
  const save = useMutation(api.rev.create);
  const restore = useMutation(api.rev.restore);
  const [submission] = useState(() => new Submission((error) => failures.decode(error)));
  const attempt = useSignal(submission.state);
  const keep = async (): Promise<void> => {
    const saved = save({ id: props.page });
    if (await submission.run(saved)) setChosen((await saved).revId);
  };
  const bring = async (revId: string): Promise<void> => {
    if (await submission.run(restore({ id: props.page, revId }))) setChosen(null);
  };
  const revisions = strip(listed.results);
  // Only an exhausted list is the whole history: a first page holding only the active revision
  // may still have earlier ones behind it.
  const empty = listed.status === "Exhausted" && revisions.length === 0;
  const selected = revisions.find((revision) => revision.revId === chosen) ?? null;
  const { now, onClose } = props;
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
                : empty
                  ? "Save a version to come back to. An edit that can't be saved is kept here too."
                  : revisions.length === 0
                    ? "Earlier versions are kept further back."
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
      ) : empty ? null : (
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
                onClick={() =>
                  setChosen(selected?.revId === revision.revId ? null : revision.revId)
                }
              />
            ))}
          </div>
          <div className="tickLabels">
            {listed.status === "Exhausted" ? (
              <span>{dayOf(first, now)}</span>
            ) : (
              <button
                type="button"
                className="underline"
                disabled={listed.status !== "CanLoadMore"}
                aria-busy={listed.status === "LoadingMore"}
                onClick={() => listed.loadMore(PAGE)}
              >
                Earlier
              </button>
            )}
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
      {loading || refused.results.length === 0 ? null : (
        <ul className="kept" aria-label="Edits that weren’t saved">
          {refused.results.map((refusal) => (
            <Refused key={refusal.revId} refusal={refusal} />
          ))}
          <More status={refused.status} onMore={() => refused.loadMore(PAGE)} />
        </ul>
      )}
      {attempt.kind === "failed" ? <Banner failure={attempt.failure} /> : null}
      {props.editable ? (
        <div className="scrubActions">
          <Button
            variant="secondary"
            disabled={attempt.kind === "asked"}
            onClick={() => void keep()}
          >
            Save a version
          </Button>
          {selected === null || shown === null ? null : (
            <Button disabled={attempt.kind === "asked"} onClick={() => void bring(selected.revId)}>
              {shown.verb}
            </Button>
          )}
        </div>
      ) : null}
    </section>
  );
}
