import { Dialog } from "@base-ui/react/dialog";
import { useState, type FormEvent, type ReactElement } from "react";

import { api } from "~convex/_generated/api";

import { Icon } from "./icon";
import { client, router } from "./lib/client";
import { Banner, decodeFailure, type Failure } from "./ui";

type Kind = "shared" | "private";

/**
 * Creates a space and opens its home. A private space's name is sealed, so it is created untitled
 * and its home page's title sealed after: the deployment never holds the name.
 */
async function create(kind: Kind, name: string): Promise<void> {
  const title = name.trim();
  const made = await client.mutation(api.spaces.create, {
    kind,
    title: kind === "private" ? "" : title,
  });
  if (kind === "private" && title !== "")
    await client.mutation(api.pages.sealTitle, { space: made.space, id: made.home, sealed: title });
  router.go({ kind: "page", id: made.home });
}

/** The new-space dialog, shared or private. */
export function NewSpace(props: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}): ReactElement {
  const [kind, setKind] = useState<Kind>("shared");
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setBusy(true);
    setFailure(null);
    try {
      await create(kind, name);
      setName("");
      props.onOpenChange(false);
    } catch (error) {
      setFailure(decodeFailure(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog.Root open={props.open} onOpenChange={props.onOpenChange}>
      <Dialog.Portal>
        <Dialog.Backdrop className="backdrop" />
        <Dialog.Popup className="dialog newSpace">
          <header className="dialogHeader">
            <Dialog.Title className="dialogTitle">New space</Dialog.Title>
            <Dialog.Close className="iconButton" aria-label="Close">
              <Icon name="close" size={18} />
            </Dialog.Close>
          </header>
          <form onSubmit={(event) => void submit(event)}>
            <div className="choices" role="radiogroup" aria-label="Kind of space">
              <button
                type="button"
                role="radio"
                aria-checked={kind === "shared"}
                className="choice"
                onClick={() => setKind("shared")}
              >
                <Icon name="shared" size={24} />
                <strong>Shared</strong>
                <small>Invite people. The deployment can search it.</small>
              </button>
              <button
                type="button"
                role="radio"
                aria-checked={kind === "private"}
                className="choice"
                onClick={() => setKind("private")}
              >
                <Icon name="locked" size={24} className="sealedGlyph" />
                <strong>Private</strong>
                <small>End-to-end encrypted. Only members' devices can read it.</small>
              </button>
            </div>
            <input
              className="input"
              aria-label="Space name"
              placeholder="Name"
              autoFocus
              value={name}
              onChange={(event) => setName(event.currentTarget.value)}
            />
            {failure === null ? null : <Banner failure={failure} />}
            <div className="actions end">
              <Dialog.Close className="button" type="button">
                Cancel
              </Dialog.Close>
              <button className="button primary" type="submit" disabled={busy}>
                {busy ? <span className="spinner" /> : null}
                Create
              </button>
            </div>
          </form>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/**
 * The workspace before its first space: one field that names it and creates it shared, and the
 * dialog for a private one.
 */
export function FirstSpace(props: { onMore: () => void }): ReactElement {
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setBusy(true);
    setFailure(null);
    try {
      await create("shared", name);
    } catch (error) {
      setFailure(decodeFailure(error));
      setBusy(false);
    }
  };
  return (
    <div className="firstSpace">
      <Icon name="space" size={32} className="emptyIcon" />
      <h1 className="firstSpaceTitle">Create your first space</h1>
      <p className="emptyBody">A space holds your pages and the people you share them with.</p>
      <form className="firstSpaceForm" onSubmit={(event) => void submit(event)}>
        <input
          className="input"
          aria-label="Space name"
          placeholder="Name your space"
          autoFocus
          value={name}
          onChange={(event) => setName(event.currentTarget.value)}
        />
        <button className="button primary" type="submit" disabled={busy || name.trim() === ""}>
          {busy ? <span className="spinner" /> : null}
          Create
        </button>
      </form>
      {failure === null ? null : <Banner failure={failure} />}
      <button className="button quiet small" type="button" onClick={props.onMore}>
        <Icon name="locked" size={16} />
        Make a private space instead
      </button>
    </div>
  );
}
