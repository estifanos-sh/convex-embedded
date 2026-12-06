import { AlertDialog } from "@base-ui/react/alert-dialog";
import { useMutation, usePaginatedQuery } from "convex/react";
import { useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";

import { title, type Page, type Space } from "../../lib/workspace";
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
    <div className="grouped">
      <h1 className="largeTitle">Trash</h1>
      <p className="lede">Pages stay in Trash for 30 days, then are deleted for good.</p>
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
          <AlertDialog.Popup className="sheet confirm">
            <AlertDialog.Title className="sheetTitle">
              Delete “{purging === null ? "" : title(purging) || "Untitled"}” for good?
            </AlertDialog.Title>
            <AlertDialog.Description className="sheetLede">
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
        <Empty title="Trash is empty" body="A page you move to Trash waits here for 30 days." />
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
      <header className="groupHeader">
        <h2>
          <SpaceName space={props.space} />
        </h2>
      </header>
      <ul className="group">
        {trashed.results.map((page) => (
          <li key={page._id} className="row">
            <button
              className="rowText link"
              type="button"
              onClick={() => router.go({ kind: "page", id: page._id })}
            >
              <span className="rowName">
                {page.icon === undefined ? null : <span className="emoji">{page.icon} </span>}
                {title(page) || "Untitled"}
              </span>
              {page.trashedAt === undefined ? null : (
                <time className="rowSub" title={when(page.trashedAt)}>
                  Moved to Trash {ago(page.trashedAt, props.now)}
                </time>
              )}
            </button>
            <button
              className="button quiet small"
              type="button"
              onClick={() => restore({ id: page._id }).catch(shell.report)}
            >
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
