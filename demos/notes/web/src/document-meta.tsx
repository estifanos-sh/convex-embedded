import { memo, useState, type ReactElement } from "react";
import { Tag, X } from "lucide-react";
import { useMutation, useQuery } from "convex/react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

/**
 * A page's tags and lock. Tags are a collaborative set written as plain values, so tags added on
 * every device merge; a locked page refuses every block write.
 */
export const DocumentMeta = memo(function DocumentMeta(props: {
  documentId: Id<"pages">;
  reportError: (error: unknown) => void;
}): ReactElement {
  const { documentId, reportError } = props;
  const held = useQuery(api.pages.get, { id: documentId })?.meta ?? null;
  const updateTags = useMutation(api.pages.tag);
  const updateLock = useMutation(api.pages.lock);
  const [tagDraft, setTagDraft] = useState("");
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

      <label className="metaStatus">
        <span>Status</span>
        <select
          aria-label="Lock"
          disabled={held === null}
          value={held?.locked === true ? "locked" : "editable"}
          onChange={(event) =>
            run(updateLock({ id: documentId, locked: event.currentTarget.value === "locked" }))
          }
        >
          <option value="editable">editable</option>
          <option value="locked">locked</option>
        </select>
      </label>
    </div>
  );
});
