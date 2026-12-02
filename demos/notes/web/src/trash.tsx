import { AlertDialog } from "@base-ui/react/alert-dialog";
import { useMutation, usePaginatedQuery } from "convex/react";
import { useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";

import { title, type Page, type Space } from "../../lib/workspace";
import { Icon } from "./icon";
import { SpaceName } from "./space-name";
import { router } from "./lib/client";
import { useShell } from "./shell";
import { ago, Banner, Empty, Loading, pending, Region, when } from "./ui";

/** Every space's trashed pages, newest first, each restorable or deleted for good. */
export function Trash(props: { now: number }): ReactElement {
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 32 });
  const [purging, setPurging] = useState<Page | null>(null);
  const shell = useShell();
  const purge = useMutation(api.pages.purge);
  return (
    <div className="column wide">
      <h1 className="screenTitle">Trash</h1>
      <p className="footnote">Pages stay in Trash for 30 days, then are deleted for good.</p>
      {spaces.status === "LoadingFirstPage" ? (
        <Loading />
      ) : (
        <Groups spaces={spaces.results} now={props.now} onPurge={setPurging} />
      )}
      <AlertDialog.Root
        open={purging !== null}
        onOpenChange={(open) => (open ? undefined : setPurging(null))}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="backdrop" />
          <AlertDialog.Popup className="dialog confirm">
            <AlertDialog.Title className="dialogTitle">
              Delete “{purging === null ? "" : title(purging) || "Untitled"}” for good?
            </AlertDialog.Title>
            <AlertDialog.Description className="body">
              It and every page inside it are deleted on every device. This can't be undone.
            </AlertDialog.Description>
            <div className="actions end">
              <AlertDialog.Close className="button">Cancel</AlertDialog.Close>
              <button
                className="button destructive"
                type="button"
                onClick={() => {
                  if (purging !== null) purge({ id: purging._id }).catch(shell.report);
                  setPurging(null);
                }}
              >
                Delete
              </button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </div>
  );
}

/** The empty answer shows only while no group shows a page or loads (`style.css`, `.trashGroups`). */
function Groups(props: {
  spaces: Space[];
  now: number;
  onPurge: (page: Page) => void;
}): ReactElement {
  return (
    <div className="trashGroups">
      {props.spaces.map((space) => (
        <Region
          key={space.space._id}
          fallback={(failure) => (pending(failure) ? null : <Banner failure={failure} />)}
        >
          <Group space={space} now={props.now} onPurge={props.onPurge} />
        </Region>
      ))}
      <div className="trashEmpty">
        <Empty
          icon="trash"
          title="Trash is empty"
          body="Pages you move to Trash stay here for 30 days, then are deleted for good."
        />
      </div>
    </div>
  );
}

function Group(props: {
  space: Space;
  now: number;
  onPurge: (page: Page) => void;
}): ReactElement | null {
  const shell = useShell();
  const trashed = usePaginatedQuery(
    api.pages.trashed,
    { space: props.space.space._id },
    { initialNumItems: 64 },
  );
  const restore = useMutation(api.pages.restore);
  if (trashed.status === "LoadingFirstPage") return <Loading />;
  if (trashed.results.length === 0) return null;
  return (
    <section className="trashGroup">
      <h3 className="sectionLabel">
        {props.space.space.kind === "private" ? (
          <Icon name="locked" size={16} className="sealedGlyph" />
        ) : null}
        <SpaceName space={props.space} />
      </h3>
      <ul className="list">
        {trashed.results.map((page) => (
          <li key={page._id} className="listRow">
            {page.icon === undefined ? (
              <Icon name="page" size={20} className="muted" />
            ) : (
              <span className="emoji">{page.icon}</span>
            )}
            <button
              className="listLabel link"
              type="button"
              onClick={() => router.go({ kind: "page", id: page._id })}
            >
              {title(page) || "Untitled"}
            </button>
            {page.trashedAt === undefined ? null : (
              <time className="muted" title={when(page.trashedAt)}>
                {ago(page.trashedAt, props.now)}
              </time>
            )}
            <button
              className="button quiet small"
              type="button"
              onClick={() => restore({ id: page._id }).catch(shell.report)}
            >
              <Icon name="restore" size={16} />
              Restore
            </button>
            <button
              className="button quiet small danger"
              type="button"
              onClick={() => props.onPurge(page)}
            >
              Delete
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
