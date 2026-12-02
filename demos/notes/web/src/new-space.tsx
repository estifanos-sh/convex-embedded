import { Dialog } from "@base-ui/react/dialog";
import { useState, type FormEvent, type ReactElement } from "react";

import { api } from "~convex/_generated/api";

import { Icon } from "./icon";
import { client, router } from "./lib/client";
import { Banner, decodeFailure, type Failure } from "./ui";

type Kind = "shared" | "private";

/**
 * A new space. A private space's name is sealed, so it is created untitled and its home page's
 * title sealed after: the deployment never holds the name.
 */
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
    const title = name.trim();
    setBusy(true);
    setFailure(null);
    try {
      const made = await client.mutation(api.spaces.create, {
        kind,
        title: kind === "private" ? "" : title,
      });
      if (kind === "private" && title !== "")
        await client.mutation(api.pages.sealTitle, {
          space: made.space,
          id: made.home,
          sealed: title,
        });
      setName("");
      props.onOpenChange(false);
      router.go({ kind: "page", id: made.home });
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
