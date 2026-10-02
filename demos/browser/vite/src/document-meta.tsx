import { useMemo, useState, type ReactElement } from "react";
import { Heart, Tag, X } from "lucide-react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import { client } from "./lib/client";
import { useEmbeddedWatch } from "./lib/use-watch";

const STATUSES = ["draft", "review", "published"] as const;

/**
 * A document's likes, tags and review status. Likes and tags are collaborative values written as
 * plain ones, so every device's likes add up and tags merge; the status is a plain field changed
 * only by a signed-in reviewer.
 */
export function DocumentMeta(props: {
  documentId: Id<"documents">;
  signedIn: boolean;
  reportError: (error: unknown) => void;
}): ReactElement {
  const { documentId, reportError } = props;
  const metaWatch = useMemo(() => client.watch(api.meta.get, { id: documentId }), [documentId]);
  const reviewWatch = useMemo(() => client.watch(api.review.get, { id: documentId }), [documentId]);
  const meta = useEmbeddedWatch(metaWatch);
  const review = useEmbeddedWatch(reviewWatch);
  const [tagDraft, setTagDraft] = useState("");
  const held = meta.query === "ready" ? meta.value : null;
  const likes = held?.likes ?? null;
  const tags = held?.tags ?? [];
  const current = review.query === "ready" ? review.value : null;

  const run = (write: Promise<unknown>): void => void write.catch(reportError);
  const addTag = (): void => {
    const tag = tagDraft.trim();
    if (tag === "") return;
    setTagDraft("");
    run(client.mutation(api.meta.updateTags, { id: documentId, tag, present: true }));
  };

  return (
    <div className="documentMeta" aria-label="Document details">
      <button
        className="metaLikes"
        type="button"
        aria-label="Like document"
        disabled={likes === null}
        onClick={() => run(client.mutation(api.meta.updateLikes, { id: documentId, delta: 1 }))}
      >
        <Heart size={14} />
        <span data-likes={likes ?? ""}>{likes ?? "–"}</span>
      </button>

      <ul className="metaTags" aria-label="Tags">
        {tags.map((tag) => (
          <li key={tag} className="metaTag" data-tag={tag}>
            <Tag size={11} />
            {tag}
            <button
              type="button"
              aria-label={`Remove tag ${tag}`}
              onClick={() =>
                run(client.mutation(api.meta.updateTags, { id: documentId, tag, present: false }))
              }
            >
              <X size={11} />
            </button>
          </li>
        ))}
        <li>
          <input
            className="metaTagInput"
            aria-label="Add tag"
            disabled={held === null}
            placeholder="Add tag"
            maxLength={32}
            value={tagDraft}
            onChange={(event) => setTagDraft(event.currentTarget.value)}
            onKeyDown={(event) => {
              if (event.key !== "Enter") return;
              event.preventDefault();
              addTag();
            }}
          />
        </li>
      </ul>

      <label className="metaStatus" title={props.signedIn ? undefined : "Sign in to review"}>
        <span>Status</span>
        <select
          aria-label="Review status"
          disabled={!props.signedIn || current === null || current.status === "published"}
          value={current?.status ?? "draft"}
          onChange={(event) => {
            const status = STATUSES.find((value) => value === event.currentTarget.value);
            if (status !== undefined)
              run(client.mutation(api.review.update, { id: documentId, status }));
          }}
        >
          {STATUSES.map((status) => (
            <option key={status} value={status}>
              {status}
            </option>
          ))}
        </select>
        {current?.reviewer ? (
          <small className="metaReviewer" data-reviewer={current.reviewer}>
            by {current.reviewer}
          </small>
        ) : null}
      </label>
    </div>
  );
}
