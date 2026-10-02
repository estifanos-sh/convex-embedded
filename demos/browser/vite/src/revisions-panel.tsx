import { Fragment, useEffect, type ReactElement } from "react";
import { ArrowLeft, Ban, GitFork, Loader2, RotateCcw, Save, X } from "lucide-react";

import type { EmbeddedRevision } from "@estifanos-sh/convex-embedded/browser";

import type { DocumentSummary } from "~convex/documents";
import type { RevisionSection } from "./lib/revisions";

const timeFormatter = new Intl.DateTimeFormat(undefined, {
  day: "numeric",
  hour: "numeric",
  minute: "2-digit",
  month: "short",
  second: "2-digit",
});

const ORIGINS: Record<EmbeddedRevision["origin"], string> = {
  conflict: "Conflict",
  delete: "Deleted row",
  displaced: "Displaced version",
  rejected: "Rejected write",
  savepoint: "Savepoint",
};

/**
 * A document's revisions: the writes the deployment refused — a `conflict` lost the race for a
 * field another device changed first, a `rejected` one the application's handler refused on
 * replay — and the savepoints the app took. Restoring one writes its values back as an ordinary
 * replicated mutation, so every device converges on it.
 */
export function RevisionsPanel(props: {
  busy: boolean;
  document: DocumentSummary;
  error: string | null;
  preview: EmbeddedRevision | null;
  sections: readonly RevisionSection[];
  onClose: () => void;
  onCreateSavepoint: () => void;
  onRestore: () => void;
  onSelect: (revId: string | null) => void;
}): ReactElement {
  const { preview } = props;
  const canRestore = preview !== null && preview.status === "retained";

  useEffect(() => {
    const closeOnEscape = (event: KeyboardEvent): void => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      props.onClose();
    };
    document.addEventListener("keydown", closeOnEscape, true);
    return () => document.removeEventListener("keydown", closeOnEscape, true);
  }, [props.onClose]);

  return (
    <div
      className="historyModal"
      role="dialog"
      aria-modal="true"
      aria-label="Revisions"
      onPointerDown={(event) => {
        if (!(event.target instanceof Element)) return;
        if (!event.target.closest(".historyModalShell")) props.onClose();
      }}
    >
      <div className="historyModalBackdrop" aria-hidden="true" onClick={props.onClose} />
      <div
        className="historyModalShell panel"
        data-mobile-view={preview === null ? "list" : "preview"}
      >
        <div className="historyPreview">
          <div className="panelHeader">
            <button
              className="iconButton mobileHistoryPreviewBack"
              type="button"
              aria-label="Back to revisions"
              onClick={() => props.onSelect(null)}
            >
              <ArrowLeft size={18} />
            </button>
            <div className="historyPreviewTitle">
              <h2>{props.document.title || "Untitled"}</h2>
              <p>
                {preview
                  ? `${ORIGINS[preview.origin]} from ${formatTime(preview.createdAt)}`
                  : "Live document"}
              </p>
            </div>
            {canRestore ? (
              <button
                className="iconButton mobileHistoryRestore"
                type="button"
                disabled={props.busy}
                aria-label="Restore revision"
                onClick={props.onRestore}
              >
                <RotateCcw size={17} />
              </button>
            ) : null}
          </div>
          <div className="historyPreviewBody">
            <RevisionFields preview={preview} />
          </div>
        </div>

        <aside className="historySidebar">
          <div className="panelHeader">
            <div>
              <h2>Revisions</h2>
              <p>
                {count(props.sections)} {count(props.sections) === 1 ? "revision" : "revisions"}
              </p>
            </div>
            <button
              className="iconButton"
              type="button"
              aria-label="Close revisions"
              onClick={props.onClose}
            >
              <X size={16} />
            </button>
          </div>

          <div className="historyToolbar">
            <button
              className="primaryCommand"
              type="button"
              disabled={props.busy}
              onClick={props.onCreateSavepoint}
            >
              {props.busy ? <Loader2 className="animate-spin" size={15} /> : <Save size={15} />}
              Create savepoint
            </button>
          </div>

          <div className="historyRows">
            {props.error ? <div className="historyError">{props.error}</div> : null}
            {props.sections.map((section) => (
              <Fragment key={section.kind}>
                <p className="historyGroupLabel">{section.title}</p>
                {section.entries.map((entry) => (
                  <button
                    key={entry.revId}
                    type="button"
                    className={["historyRow", preview?.revId === entry.revId ? "active" : ""].join(
                      " ",
                    )}
                    data-origin={entry.origin}
                    onClick={() => props.onSelect(entry.revId)}
                  >
                    {entry.origin === "conflict" ? (
                      <GitFork size={15} />
                    ) : entry.origin === "rejected" ? (
                      <Ban size={15} />
                    ) : (
                      <Save size={15} />
                    )}
                    <span>
                      <strong>{ORIGINS[entry.origin]}</strong>
                      <small>{formatTime(entry.createdAt)}</small>
                    </span>
                  </button>
                ))}
              </Fragment>
            ))}
            {props.sections.length === 0 ? <p className="historyEmpty">No revisions yet.</p> : null}
          </div>

          <div className="historyActions">
            {canRestore ? (
              <button
                className="primaryCommand"
                type="button"
                disabled={props.busy}
                onClick={props.onRestore}
              >
                <RotateCcw size={15} />
                Restore revision
              </button>
            ) : (
              <p>Select a revision to see what it holds or restore it.</p>
            )}
          </div>
        </aside>
      </div>
    </div>
  );
}

/** The plain values a revision holds that the panel can show. */
const FIELDS = ["title", "status", "reviewer", "updatedAt"] as const;

function RevisionFields(props: { preview: EmbeddedRevision | null }): ReactElement {
  const { preview } = props;
  if (preview === null) {
    return (
      <article className="mx-auto max-w-3xl px-8 py-12 md:px-12">
        <p className="text-[0.95rem] leading-7 text-content-tertiary">
          A write the deployment refused is kept here as a revision instead of being lost: a
          conflict when another device changed the same field first, a rejected write when the app
          refused it. Restore one to write its values back, or take a savepoint to come back to.
        </p>
      </article>
    );
  }
  const value: Record<string, unknown> = isRecord(preview.value) ? preview.value : {};
  const rows = FIELDS.flatMap((field) =>
    value[field] === undefined ? [] : [{ field, shown: shown(field, value[field]) }],
  );
  return (
    <article className="mx-auto max-w-3xl px-8 py-12 md:px-12">
      <h2 className="mb-6 font-display text-2xl font-bold leading-tight text-content-primary">
        {preview.deleted ? "A deletion" : "What this revision holds"}
      </h2>
      <dl
        className="revisionFields mb-8 grid grid-cols-[8rem_1fr] gap-y-2 text-[0.95rem] leading-7"
        data-rev={preview.revId}
      >
        {rows.map((row) => (
          <Fragment key={row.field}>
            <dt className="text-content-tertiary">{row.field}</dt>
            <dd className="truncate text-content-secondary" data-field={row.field}>
              {row.shown}
            </dd>
          </Fragment>
        ))}
      </dl>
    </article>
  );
}

function shown(field: string, value: unknown): string {
  if (field === "updatedAt" && typeof value === "number") return formatTime(value);
  return typeof value === "string" ? value || "—" : JSON.stringify(value);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function count(sections: readonly RevisionSection[]): number {
  return sections.reduce((total, section) => total + section.entries.length, 0);
}

function formatTime(value: number): string {
  return timeFormatter.format(value);
}
