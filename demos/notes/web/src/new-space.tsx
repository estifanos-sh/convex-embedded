import { Dialog } from "@base-ui/react/dialog";
import { useState, type FormEvent, type ReactElement } from "react";

import { api } from "~convex/_generated/api";

import { Icon } from "./icon";
import { useLock } from "./keys";
import { client, router } from "./lib/client";
import { Banner, decodeFailure, type Attempt } from "./ui";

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
  const [attempt, setAttempt] = useState<Attempt>({ kind: "idle" });
  const keyed = useLock().kind === "unlocked";
  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setAttempt({ kind: "running" });
    try {
      await create(kind, name);
      setName("");
      setAttempt({ kind: "idle" });
      props.onOpenChange(false);
    } catch (error) {
      setAttempt({ kind: "failed", failure: decodeFailure(error) });
    }
  };
  const change = (open: boolean): void => {
    if (!open && attempt.kind === "failed") setAttempt({ kind: "idle" });
    props.onOpenChange(open);
  };
  return (
    <Dialog.Root open={props.open} onOpenChange={change}>
      <Dialog.Portal>
        <Dialog.Backdrop className="backdrop" />
        <Dialog.Popup className="sheet newSpace">
          <header className="sheetHead">
            <Dialog.Title className="sheetTitle">New space</Dialog.Title>
            <Dialog.Close className="plainButton">Cancel</Dialog.Close>
          </header>
          <form onSubmit={(event) => void submit(event)}>
            <input
              className="input"
              aria-label="Space name"
              placeholder="Name"
              autoFocus
              value={name}
              onChange={(event) => setName(event.currentTarget.value)}
            />
            <div className="group choices" role="radiogroup" aria-label="Kind of space">
              <button
                type="button"
                role="radio"
                aria-checked={kind === "shared"}
                className="row two"
                onClick={() => setKind("shared")}
              >
                <span className="rowText">
                  <span className="rowName">Shared</span>
                  <span className="rowSub">Invite people by name. Search reads its text.</span>
                </span>
                <Icon name="check" size={20} className="chosen" />
              </button>
              <button
                type="button"
                role="radio"
                aria-checked={kind === "private"}
                className="row two"
                onClick={() => setKind("private")}
              >
                <span className="rowText">
                  <span className="rowName">Private</span>
                  <span className="rowSub">
                    Sealed on your devices. Only members' devices can read it.
                  </span>
                </span>
                <Icon name="check" size={20} className="chosen" />
              </button>
            </div>
            {attempt.kind === "failed" ? <Banner failure={attempt.failure} /> : null}
            <button
              className="button primary block"
              type="submit"
              disabled={attempt.kind === "running" || !keyed}
            >
              {attempt.kind === "running" ? <span className="spinner" /> : null}
              Create space
            </button>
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
  const [attempt, setAttempt] = useState<Attempt>({ kind: "idle" });
  const keyed = useLock().kind === "unlocked";
  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setAttempt({ kind: "running" });
    try {
      await create("shared", name);
    } catch (error) {
      setAttempt({ kind: "failed", failure: decodeFailure(error) });
    }
  };
  return (
    <div className="firstSpace">
      <h2 className="firstSpaceTitle">Make your first space</h2>
      <p className="lede">A space holds your pages and the people you share them with.</p>
      <form className="firstSpaceForm" onSubmit={(event) => void submit(event)}>
        <input
          className="input"
          aria-label="Space name"
          placeholder="Name your space"
          autoFocus
          value={name}
          onChange={(event) => setName(event.currentTarget.value)}
        />
        <button
          className="button primary"
          type="submit"
          disabled={attempt.kind === "running" || name.trim() === "" || !keyed}
        >
          {attempt.kind === "running" ? <span className="spinner" /> : null}
          Create space
        </button>
      </form>
      {attempt.kind === "failed" ? <Banner failure={attempt.failure} /> : null}
      <button className="plainButton" type="button" onClick={props.onMore}>
        Make a private space instead
      </button>
    </div>
  );
}
