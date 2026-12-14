import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { client, menus, navigator, failures } from "./client";
import type { Choice } from "./menus";
import { detail } from "../../lib/failure";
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

/**
 * Asks for a new space's name and makes it, shared or private; on a device its account has not
 * added yet, opens the way in instead (`spaceChoices`).
 */
export function createSpace(lock: Lock): void {
  if (lock.kind === "locked") navigator.push({ kind: "unlock" });
  else menus.show("New space", spaceChoices(lock, "Shared space", "Sealed space"));
}

/** What a button that makes a space says: the way in on a device not added yet. */
export function spaceLabel(lock: Lock): string {
  return lock.kind === "locked" ? "Add this device" : "New space";
}

/**
 * A menu's new-space choices. Every space, shared or sealed, names its keyring, which only a device
 * holding its account's key roots (docs/spec/sync/keys.yaml, Rooted; docs/spec/fields/sealed.yaml,
 * Call), so a device not added yet is offered the way in instead, and one whose keys still load
 * none.
 */
function spaceChoices(lock: Lock, shared: string, sealed: string): Choice[] {
  switch (lock.kind) {
    case "unloaded":
      return [];
    case "locked":
      return [
        {
          label: "Add this device to make a space",
          glyph: "sealed",
          run: () => navigator.push({ kind: "unlock" }),
        },
      ];
    case "unlocked":
      return [
        { label: shared, glyph: "shared", run: () => askName("shared") },
        { label: sealed, glyph: "sealed", run: () => askName("private") },
      ];
  }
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
          detail(failures.decode(error)),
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
      ...spaceChoices(lock, "New shared space", "New sealed space"),
      {
        label: "Scan to join",
        glyph: "scanCode" as const,
        run: () => navigator.push({ kind: "scan" }),
      },
    ],
    spoken(state),
  );
}
