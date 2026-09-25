import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { FieldEngine } from "../../src/component/merge/engine";
import { Frame, ROOT } from "../../src/merge/frame";
import { hex, unhex } from "../../src/merge/identity";
import type { ContainerKind } from "../../src/merge/model";
import { Refusal } from "../../src/merge/refusal";
import { State, type Slot } from "../../src/merge/state";
import { delivery, settings } from "../testkit/merge/history";
import { nativeModule } from "../testkit/native";

/**
 * Any drawn doc history, delivered in a drawn order: every slot the device lists (a cell, a map
 * key, an element's or a node's placements) has as its `current` contribution the operation the
 * component's engine judges a requirement on that slot against, a map key's contributions are
 * `retracted` exactly when a retraction the component holds covers them, and a node's placement
 * is `discarded` exactly when the component's tree layout discards it for the node.
 */

type Listings = (kind: string, frames: string[]) => string;

interface Listing {
  readonly container: string;
  readonly key: string | null;
  readonly scalar: string | null;
  readonly entries: readonly { readonly operationId: string; readonly disposition: string }[];
  readonly maximal: readonly string[];
}

const listings = (): Listings => {
  const hook = (nativeModule() as unknown as { testkitMergeList?: Listings }).testkitMergeList;
  if (hook === undefined) throw new Error("build the native artifact with testkit");
  return hook;
};

/** The component's selector for a device slot of a container of `kind`. */
const selector = (kind: ContainerKind | undefined, key: string | null): Slot | undefined => {
  if (key === null) return kind === "cell" ? { kind: "cell" } : undefined;
  switch (kind) {
    case "map":
      return { kind: "map", key };
    case "sequence":
      return { kind: "element", element: key };
    case "tree":
      return { kind: "node", node: key };
    default:
      return undefined;
  }
};

type Author = (kind: string, steps: string) => (string | null)[];

const byte = () => gs.integers({ minValue: 0, maxValue: 255 });

/**
 * A doc whose first group publishes one cell, map, sequence or tree under a root key, and whose
 * later groups edit inside the latest container their author has seen, delivered in a drawn
 * order: free draws reach a nested container's conflicts too rarely.
 */
const nested = (tc: hegel.TestCase): { kind: "doc"; frames: Uint8Array[] } => {
  const author = (nativeModule() as unknown as { testkitMergeAuthor?: Author }).testkitMergeAuthor;
  if (author === undefined) throw new Error("build the native artifact with testkit");
  // 160 publishes a tree, 161 a cell, 164 a map and 165 a sequence.
  const container = tc.draw(gs.sampledFrom([160, 161, 164, 165]));
  const edits = tc.draw(
    gs.arrays(
      gs.tuples(
        byte(),
        byte(),
        gs.arrays(gs.tuples(byte(), byte(), byte(), byte()), { minSize: 1, maxSize: 3 }),
      ),
      { minSize: 1, maxSize: 10 },
    ),
  );
  const steps = [
    [0, 0, [[0, 0, 0, 0, container]]],
    ...edits.map(([who, peer, each]) => [
      who,
      peer,
      each.map(([action, a, b, value]) => [1, action % 224, a, b, value % 160]),
    ]),
  ];
  const authored = author("doc", JSON.stringify(steps)).flatMap((frame) =>
    frame === null ? [] : [unhex(frame)],
  );
  const keys = tc.draw(
    gs.arrays(gs.integers({ minValue: 0, maxValue: 2 ** 31 }), {
      minSize: authored.length,
      maxSize: authored.length,
    }),
  );
  return {
    kind: "doc",
    frames: authored
      .map((frame, index) => ({ frame, index, key: keys[index] ?? 0 }))
      .sort((left, right) => left.key - right.key || left.index - right.index)
      .map(({ frame }) => frame),
  };
};

const ids = (listing: Listing, disposition: string): string[] =>
  listing.entries
    .filter((entry) => entry.disposition === disposition)
    .map((entry) => entry.operationId)
    .toSorted();

test("device listings agree with the component's holders, coverage and discards", () => {
  const list = listings();
  let compared = 0;
  let retracted = 0;
  let placed = 0;
  hegel.test((tc) => {
    const { kind, frames } = tc.draw(gs.booleans()) ? delivery(tc) : nested(tc);
    if (kind !== "doc") return;
    const engine = new FieldEngine(0n);
    const decoded = frames.map((frame) => Frame.decode(frame));
    for (const frame of frames) {
      try {
        engine.import(frame.slice().buffer, kind);
      } catch (error) {
        if (!(error instanceof Refusal)) throw error;
        return;
      }
    }
    if (decoded.some(({ group }) => engine.held(group.id)?.withheld !== false)) return;
    compared += 1;
    // The groups as the component holds them, each depending on the groups its context names.
    const groups = decoded.map(({ group, context }) => ({
      ...group,
      dependencyGroupIds: context.groupIds,
    }));
    const state = new State({ epoch: "0", containers: [{ id: ROOT, kind: "map" }], groups });
    const delivered = groups.map(({ id }) => id);
    const kinds = new Map<string, ContainerKind>([[ROOT, "map"]]);
    for (const operation of groups.flatMap((group) => group.operations)) {
      if (operation.type === "containerCreate") kinds.set(operation.id, operation.kind);
    }
    const covered = new Set([...state.coverage.values()].flatMap((each) => [...each]));
    const discarded = new Set(state.discarded(delivered).map((each) => each.operationId));
    for (const listing of JSON.parse(list(kind, frames.map(hex))) as Listing[]) {
      if (listing.scalar !== null) continue;
      const containerKind = kinds.get(listing.container);
      const slot = selector(containerKind, listing.key);
      if (slot === undefined) throw new Error(`the device lists ${JSON.stringify(listing)}`);
      const current = listing.entries.flatMap((entry) =>
        entry.disposition === "current" ? [entry.operationId] : [],
      );
      // A node whose every placement the cycle law refused renders at the root on both engines,
      // at no placement of its own; the component judges no requirement on it.
      if (
        containerKind === "tree" &&
        listing.entries.every((entry) => entry.disposition === "discarded")
      ) {
        continue;
      }
      const holders = state.holders(delivered, listing.container, slot);
      expect(holders, JSON.stringify({ listing, holders })).toEqual(current);
      if (containerKind === "map") {
        const coveredHere = listing.entries
          .map((entry) => entry.operationId)
          .filter((id) => covered.has(id))
          .toSorted();
        if (coveredHere.length > 0) retracted += 1;
        expect(
          ids(listing, "retracted"),
          JSON.stringify({ listing, covered: [...covered] }),
        ).toEqual(coveredHere);
      }
      if (containerKind === "tree") {
        placed += 1;
        const discardedHere = listing.entries
          .map((entry) => entry.operationId)
          .filter((id) => discarded.has(id))
          .filter((id) => !ids(listing, "retracted").includes(id))
          .toSorted();
        expect({ listing, discarded: ids(listing, "discarded") }).toEqual({
          listing,
          discarded: discardedHere,
        });
      }
    }
  }, settings(200));
  expect(
    Math.min(compared, retracted, placed),
    JSON.stringify({ compared, retracted, placed }),
  ).toBeGreaterThan(0);
}, 600_000);
