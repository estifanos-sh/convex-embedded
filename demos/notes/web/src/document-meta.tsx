import { memo, useState, type ReactElement } from "react";
import { Heart, Tag, X } from "lucide-react";
import { useMutation, useQuery } from "convex/react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

const STATUSES = ["draft", "review", "published"] as const;

/**
 * A document's likes, tags and review status. Likes and tags are collaborative values written as
 * plain ones, so every device's likes add up and tags merge; the status is a plain field changed
 * only by a signed-in reviewer.
 */
export const DocumentMeta = memo(function DocumentMeta(props: {
  documentId: Id<"documents">;
  signedIn: boolean;
  reportError: (error: unknown) => void;
}): ReactElement {
  const { documentId, reportError } = props;
  const held = useQuery(api.meta.get, { id: documentId }) ?? null;
  const current = useQuery(api.review.get, { id: documentId }) ?? null;
  const updateLikes = useMutation(api.meta.updateLikes);
  const updateTags = useMutation(api.meta.updateTags);
  const updateReview = useMutation(api.review.update);
  const [tagDraft, setTagDraft] = useState("");
  const likes = held?.likes ?? null;
  const tags = [...(held?.tags ?? [])].sort();

  const run = (write: Promise<unknown>): void => void write.catch(reportError);
  const addTag = (): void => {
    const tag = tagDraft.trim();
    if (tag === "") return;
    setTagDraft("");
    run(updateTags({ id: documentId, tag, present: true }));
  };

  return (
    <div className="documentMeta" aria-label="Document details">
      <button
        className="metaLikes"
        type="button"
        aria-label="Like document"
        disabled={likes === null}
        onClick={() => run(updateLikes({ id: documentId, delta: 1 }))}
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
              onClick={() => run(updateTags({ id: documentId, tag, present: false }))}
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
            if (status !== undefined) run(updateReview({ id: documentId, status }));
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
});
