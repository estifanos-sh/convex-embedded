import type { EmbeddedRevision } from "@estifanos-sh/convex-embedded/browser";
import { useMutation, useQuery } from "convex/react";
import { useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { Icon } from "./icon";
import { ago, Banner, decodeFailure, Empty, Loading, when, type Failure } from "./ui";

/** Why the deployment refused a write, as one line. */
const REASONS: Record<NonNullable<EmbeddedRevision["code"]>, string> = {
  EMBEDDED_REJECTED: "the page's handler refused it when the deployment ran it",
  EMBEDDED_INADMISSIBLE: "it crossed a Convex limit",
  EMBEDDED_REPLAY_RECLAIMED: "it waited past the deployment's retention",
};

/** A refused revision's reason: the handler's own code where it threw one, else the refusal's. */
export function reason(revision: EmbeddedRevision): string {
  const data: unknown = revision.data;
  if (typeof data === "object" && data !== null && "code" in data && data.code === "LOCKED")
    return "the page was locked";
  return revision.code === undefined ? "the deployment refused it" : REASONS[revision.code];
}

/**
 * A page's history: a timeline of its savepoints and of every write of it the deployment refused,
 * each kept as a revision rather than lost (Principle 5). Selecting one previews it; restoring
 * writes its values back as an ordinary replicated mutation, so every device converges on it.
 */
export function History(props: {
  page: Id<"pages">;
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
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const run = async (write: () => Promise<unknown>): Promise<void> => {
    setBusy(true);
    setFailure(null);
    try {
      await write();
    } catch (error) {
      setFailure(decodeFailure(error));
    } finally {
      setBusy(false);
    }
  };
  const revisions = (listed?.page ?? [])
    .filter((revision) => revision.status === "retained")
    .sort((left, right) => right.createdAt - left.createdAt);
  const { selected } = props;
  return (
    <aside className="inspector" aria-label="History">
      <header className="inspectorHeader">
        <h2>History</h2>
        <button
          className="button small"
          type="button"
          disabled={busy}
          onClick={() => void run(async () => props.onSelect(await save({ id: props.page })))}
        >
          <Icon name="new" size={16} />
          Savepoint
        </button>
        <button
          className="iconButton"
          type="button"
          aria-label="Close history"
          onClick={props.onClose}
        >
          <Icon name="close" size={18} />
        </button>
      </header>
      {failure === null ? null : <Banner failure={failure} />}
      {listed === undefined ? (
        <Loading />
      ) : revisions.length === 0 ? (
        <Empty
          icon="history"
          title="No history yet"
          body="Take a savepoint to come back to. A write the deployment refuses is kept here too."
        />
      ) : (
        <ol className="timeline">
          {revisions.map((revision) => {
            const refused = revision.origin === "rejected";
            return (
              <li key={revision.revId}>
                <button
                  className="timelineRow"
                  type="button"
                  aria-pressed={selected?.revId === revision.revId}
                  onClick={() =>
                    props.onSelect(selected?.revId === revision.revId ? null : revision)
                  }
                >
                  <span className="timelineDot" data-refused={refused ? "" : undefined} />
                  <span className="timelineBody">
                    <span className="timelineTop">
                      <span className="badge" data-tone={refused ? "refused" : undefined}>
                        {refused
                          ? "Refused"
                          : revision.origin === "savepoint"
                            ? "Savepoint"
                            : "Earlier"}
                      </span>
                      <time title={when(revision.createdAt)}>
                        {ago(revision.createdAt, props.now)}
                      </time>
                    </span>
                    {refused ? (
                      <span className="footnote">Refused because {reason(revision)}.</span>
                    ) : null}
                  </span>
                </button>
                {selected?.revId === revision.revId ? (
                  <div className="timelineDetail">
                    <Preview revision={revision} />
                    <button
                      className="button primary small"
                      type="button"
                      disabled={busy}
                      onClick={() =>
                        void run(async () => {
                          await restore({ id: props.page, revId: revision.revId });
                          props.onSelect(null);
                          props.onRestored();
                        })
                      }
                    >
                      <Icon name="restore" size={16} />
                      Restore
                    </button>
                  </div>
                ) : null}
              </li>
            );
          })}
        </ol>
      )}
    </aside>
  );
}

/** What a revision holds of its page: its title and how many blocks its body ordered. */
function Preview(props: { revision: EmbeddedRevision }): ReactElement {
  const value: unknown = props.revision.value;
  if (props.revision.deleted) return <p className="footnote">The page as it was deleted.</p>;
  if (typeof value !== "object" || value === null)
    return <p className="footnote">No values kept.</p>;
  const named = "title" in value && typeof value.title === "string" ? value.title : "";
  const body = "body" in value && Array.isArray(value.body) ? value.body.length : undefined;
  return (
    <dl className="facts">
      <dt>Title</dt>
      <dd>{named === "" ? "Untitled" : named}</dd>
      {body === undefined ? null : (
        <>
          <dt>Blocks</dt>
          <dd>{body}</dd>
        </>
      )}
    </dl>
  );
}
