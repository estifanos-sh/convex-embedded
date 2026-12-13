import { useMutation, usePaginatedQuery } from "convex/react";
import { ThumbsUp, X } from "lucide-react";
import { useEffect, useState, type FormEvent, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { Button } from "@/components/ui/button";

import { readable } from "../../lib/workspace";
import { Person } from "./mark";
import { ago, Banner, decodeFailure, Empty, Loading, when, type Failure } from "./ui";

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
  const { onClose } = props;
  useEffect(() => {
    const close = (event: KeyboardEvent): void => {
      if (event.key === "Escape" && !event.defaultPrevented) onClose();
    };
    document.addEventListener("keydown", close);
    return () => document.removeEventListener("keydown", close);
  }, [onClose]);
  return (
    <>
      {/* On a narrow window the comments are a sheet over the page; a tap above it closes it. */}
      <div className="sheetScrim" aria-hidden onClick={onClose} />
      <aside className="inspector" aria-label="Comments">
        <header className="inspectorHeader">
          <h2>Comments</h2>
          <Button variant="ghost" size="icon-sm" aria-label="Close comments" onClick={onClose}>
            <X />
          </Button>
        </header>
        <div className="inspectorScroll">
          {status === "LoadingFirstPage" ? (
            <Loading />
          ) : results.length === 0 ? (
            <Empty
              title="No comments yet"
              body="A comment here is seen by everyone in the space."
            />
          ) : (
            <ul className="comments">
              {results.map((comment) => (
                <li key={comment._id} className="comment">
                  <Person user={comment.author} name={comment.name} size={28} />
                  <div className="commentBody">
                    <p className="commentMeta">
                      <strong>{comment.name}</strong>
                      <time title={when(comment._creationTime)}>
                        {ago(comment._creationTime, props.now)}
                      </time>
                    </p>
                    <p className="commentText">{readable(comment.body, comment.sealed)}</p>
                    <div className="commentActions">
                      <button
                        className="chip"
                        type="button"
                        aria-label="React"
                        onClick={() => react({ id: comment._id, delta: 1 }).catch(report)}
                      >
                        <ThumbsUp className="size-4" />
                        {comment.reactions > 0 ? comment.reactions : null}
                      </button>
                      {comment.author === props.me ? (
                        <Button
                          variant="ghost"
                          size="sm"
                          onClick={() => drop({ id: comment._id }).catch(report)}
                        >
                          Delete
                        </Button>
                      ) : null}
                    </div>
                  </div>
                </li>
              ))}
              {status === "CanLoadMore" ? (
                <li>
                  <Button variant="ghost" size="sm" onClick={() => loadMore(32)}>
                    Show more
                  </Button>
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
          <Button type="submit" size="sm" disabled={draft.trim() === ""}>
            Comment
          </Button>
        </form>
      </aside>
    </>
  );
}
