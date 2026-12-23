import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { ThumbsUp, X } from "lucide-react";
import { useEffect, useState, type FormEvent, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import { draft as drafted, save } from "~local/comments";

import { Button } from "@/components/ui/button";

import { PAGE, readable } from "../../lib/workspace";
import { Person } from "./mark";
import { type Failure } from "../../lib/failure";
import { Banner, Empty, Loading, More, when } from "./ui";
import { ago } from "../../lib/when";
import { failures } from "./lib/client";
import { useLock } from "../../lib/hooks";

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
  const comments = usePaginatedQuery(
    api.comments.list,
    { page: props.page },
    { initialNumItems: PAGE },
  );
  const react = useMutation(api.comments.react);
  const drop = useMutation(api.comments.remove);
  const kept = useQuery(drafted, { page: props.page });
  // A locked device seals to no audience, so it writes no comment there; a reaction and a delete
  // seal nothing (docs/spec/sync/keys.yaml, Approved, Trusted; docs/spec/fields/sealed.yaml,
  // Rooted).
  const locked = useLock().kind === "locked";
  const [failure, setFailure] = useState<Failure | null>(null);
  const report = (error: unknown): void => setFailure(failures.decode(error));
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
          {comments.status === "LoadingFirstPage" ? (
            <Loading />
          ) : comments.results.length === 0 && comments.status === "Exhausted" ? (
            <Empty
              title="No comments yet"
              body="A comment here is seen by everyone in the space."
            />
          ) : (
            <ul className="comments">
              {comments.results.map((comment) => (
                <li key={comment._id} className="comment">
                  <Person user={comment.author} name={comment.name} size={28} />
                  <div className="commentBody">
                    <p className="commentMeta">
                      <strong>{comment.name}</strong>
                      <time title={when(comment._creationTime)}>
                        {ago(comment._creationTime, props.now)}
                      </time>
                    </p>
                    <p className="commentText">{readable(comment.body)}</p>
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
            </ul>
          )}
          <More status={comments.status} onMore={() => comments.loadMore(PAGE)} />
        </div>
        {failure === null ? null : <Banner failure={failure} />}
        {kept === undefined || locked ? null : (
          <Composer
            key={props.page}
            page={props.page}
            space={props.space}
            kept={kept}
            onSending={() => setFailure(null)}
            onFailure={report}
          />
        )}
      </aside>
    </>
  );
}

/**
 * The box a comment is typed in, opened with this device's unsent draft of the page and keeping
 * each change as it (`local/comments`), so a reload or relaunch shows what was typed, offline too.
 */
function Composer(props: {
  page: Id<"pages">;
  space: Id<"spaces">;
  kept: string;
  onSending: () => void;
  onFailure: (error: unknown) => void;
}): ReactElement {
  const create = useMutation(api.comments.create);
  const keep = useMutation(save);
  const [draft, setDraft] = useState(props.kept);
  const edit = (body: string): void => {
    setDraft(body);
    keep({ page: props.page, body }).catch(props.onFailure);
  };
  const send = (event: FormEvent): void => {
    event.preventDefault();
    const text = draft.trim();
    if (text === "") return;
    props.onSending();
    edit("");
    create({ space: props.space, page: props.page, body: text }).catch((error: unknown) => {
      edit(text);
      props.onFailure(error);
    });
  };
  return (
    <form className="composer" onSubmit={send}>
      <textarea
        className="input"
        aria-label="Comment"
        placeholder="Add a comment"
        rows={2}
        value={draft}
        onChange={(event) => edit(event.currentTarget.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) send(event);
        }}
      />
      <Button type="submit" size="sm" disabled={draft.trim() === ""}>
        Comment
      </Button>
    </form>
  );
}
