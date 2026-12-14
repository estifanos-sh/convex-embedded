import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { client, menus, navigator } from "./client";
import type { Choice } from "./menus";
import { decodeFailure, detail } from "./failure";
import { explain, spoken, type Stance } from "./stance";

import type { Lock } from "../../lib/devices";
import { spaceName, title, type Page, type Space } from "../../lib/workspace";

/** A page's name as every list shows it: {@link title}, locked where this device cannot open it. */
export function named(page: Pick<Page, "title">): string {
  return title(page) || "Untitled";
}

/** A space's name as every list shows it, locked where this device cannot open it; `undefined` while the space loads. */
export function spaceTitle(space: Space | undefined): string | undefined {
  return space === undefined ? undefined : spaceName(space) || "Untitled space";
}

/** Opens a new page in `space` under `parent`, a private space's name sealed by the call. */
export async function createPage(
  space: Space,
  parent: Id<"pages"> | null,
  wide: boolean,
): Promise<void> {
  const id = await client.mutation(api.pages.create, {
    space: space.space._id,
    parent,
    after: null,
    title: "",
  });
  navigator.open(space.space._id, id, wide);
}

/** Asks for a new space's name and makes it, shared or private. */
export function createSpace(lock: Lock): void {
  menus.show("New space", [
    { label: "Shared space", run: () => askName("shared") },
    sealing(lock, { label: "Sealed space", run: () => askName("private") }),
  ]);
}

/**
 * A menu's sealed-space choice, `choice` itself on a device its account added. One not added yet
 * holds no key of its account to root the space's keyring with (docs/spec/sync/keys.yaml, Rooted),
 * so it is offered the way in instead.
 */
function sealing(lock: Lock, choice: Choice): Choice {
  return lock.kind === "locked"
    ? {
        ...choice,
        label: "Add this device to seal a space",
        run: () => navigator.push({ kind: "unlock" }),
      }
    : choice;
}

function askName(kind: "shared" | "private"): void {
  menus.ask({
    title: kind === "private" ? "New sealed space" : "New space",
    message:
      kind === "private"
        ? "Its pages are sealed: only its members’ own devices can read them."
        : "Everyone you invite reads and edits it with you.",
    placeholder: "Name",
    action: "Create",
    answer: (name) => {
      const shown = name.trim() || "Untitled space";
      void (async () => {
        const space = await client.mutation(api.spaces.create, { kind, name: shown });
        navigator.push({ kind: "space", space });
      })().catch((error: unknown) =>
        menus.confirm(
          "The space wasn’t created",
          detail(decodeFailure(error)),
          "OK",
          () => undefined,
        ),
      );
    },
  });
}

/**
 * The account's menu: its name and where its writes stand, then Settings, Trash, a new space of
 * either kind in one step, joining one, and once sync stopped, why.
 */
export function openMenu(name: string, state: Stance, lock: Lock): void {
  menus.show(
    name,
    [
      ...(state.kind === "stopped"
        ? [{ label: "Why sync stopped", run: () => explain(state) }]
        : []),
      { label: "Settings", glyph: "settings", run: () => navigator.push({ kind: "settings" }) },
      { label: "Trash", glyph: "trash", run: () => navigator.push({ kind: "trash" }) },
      { label: "New shared space", glyph: "shared", run: () => askName("shared") },
      sealing(lock, { label: "New sealed space", glyph: "sealed", run: () => askName("private") }),
      {
        label: "Scan to join",
        glyph: "scanCode" as const,
        run: () => navigator.push({ kind: "scan" }),
      },
    ],
    spoken(state),
  );
}
