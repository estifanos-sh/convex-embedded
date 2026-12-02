import { useMutation, usePaginatedQuery } from "convex/react";
import { useState, type FormEvent, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import { principal } from "~convex/lib/access";

import { Icon } from "./icon";
import { ago, Avatar, Banner, decodeFailure, Empty, Loading, when, type Failure } from "./ui";

/**
 * A page's comments, oldest first, and a composer. A private space's comment is sealed: its text
 * reaches only the space's members' devices. Reactions are a counter every device adds to.
 */
export function Comments(props: {
  page: Id<"pages">;
  space: Id<"spaces">;
  sealed: boolean;
  me: string;
  now: number;
  onClose: () => void;
}): ReactElement {
  const { results, status, loadMore } = usePaginatedQuery(
    api.comments.list,
    { page: props.page },
    { initialNumItems: 32 },
  );
  const create = useMutation(api.comments.create);
  const react = useMutation(api.comments.react);
  const drop = useMutation(api.comments.remove);
  const [draft, setDraft] = useState("");
  const [failure, setFailure] = useState<Failure | null>(null);
  const report = (error: unknown): void => setFailure(decodeFailure(error));
  const send = (event: FormEvent): void => {
    event.preventDefault();
    const text = draft.trim();
    if (text === "") return;
    setFailure(null);
    setDraft("");
    create(
      props.sealed
        ? { space: props.space, page: props.page, body: "", sealed: text }
        : { space: props.space, page: props.page, body: text },
    ).catch((error: unknown) => {
      setDraft(text);
      report(error);
    });
  };
  return (
    <aside className="inspector" aria-label="Comments">
      <header className="inspectorHeader">
        <h2>Comments</h2>
        <button
          className="iconButton"
          type="button"
          aria-label="Close comments"
          onClick={props.onClose}
        >
          <Icon name="close" size={18} />
        </button>
      </header>
      <div className="inspectorScroll">
        {status === "LoadingFirstPage" ? (
          <Loading />
        ) : results.length === 0 ? (
          <Empty
            icon="comment"
            title="No comments yet"
            body="Start the conversation about this page."
          />
        ) : (
          <ul className="comments">
            {results.map((comment) => (
              <li key={comment._id} className="comment">
                <Avatar name={comment.name} size={28} />
                <div className="commentBody">
                  <p className="commentMeta">
                    <strong>{comment.name}</strong>
                    <time title={when(comment._creationTime)}>
                      {ago(comment._creationTime, props.now)}
                    </time>
                  </p>
                  <p className="commentText">{comment.sealed ?? comment.body}</p>
                  <div className="commentActions">
                    <button
                      className="chip"
                      type="button"
                      aria-label="React"
                      onClick={() => react({ id: comment._id, delta: 1 }).catch(report)}
                    >
                      <Icon name="reaction" size={16} />
                      {comment.reactions > 0 ? comment.reactions : null}
                    </button>
                    {comment.author === principal(props.me) ? (
                      <button
                        className="button quiet small"
                        type="button"
                        onClick={() => drop({ id: comment._id }).catch(report)}
                      >
                        Delete
                      </button>
                    ) : null}
                  </div>
                </div>
              </li>
            ))}
            {status === "CanLoadMore" ? (
              <li>
                <button className="button quiet small" type="button" onClick={() => loadMore(32)}>
                  Show more
                </button>
              </li>
            ) : null}
          </ul>
        )}
      </div>
      {failure === null ? null : <Banner failure={failure} />}
      <form className="composer" onSubmit={send}>
        <textarea
          className="input"
          aria-label="Comment"
          placeholder="Add a comment"
          rows={2}
          value={draft}
          onChange={(event) => setDraft(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) send(event);
          }}
        />
        <button className="button primary small" type="submit" disabled={draft.trim() === ""}>
          Comment
        </button>
      </form>
    </aside>
  );
}
