/**
 * The demo's carry-forward across the rebind a replicated insert forces, held to both of its rules:
 * nothing typed into the retiring session may be dropped, and nothing may be spliced into a
 * document it was not typed into.
 *
 * @remarks
 * The failure this pins had the shape of a safety check. Treating "the replacement already carries
 * the retiring session's peer" as proof that the two are the same field reads as identity but is a
 * statement about durability: the peer is the retiring session's own, so the replacement can only
 * hold it once some of those operations landed. When none had — the row trading its provisional id
 * for a durable one mid-sentence, which is exactly what this function exists for — every character
 * was discarded, with no throw, no status, and no `discarded` handover.
 */
import { LoroDoc } from "loro-crdt";
import type { CollaborativeDocument } from "../../src/crdt/doc";
import { describe, expect, test } from "vitest";

import {
  carrySessionEdits,
  rememberSessionRow,
  type CarrySessionDeps,
} from "../../../../demos/browser/vite/src/lib/session";

// Loro stands in as a sample document while convex-crdt's own document is built. Embedded's
// runtime no longer names it: `CollaborativeDocument` is the whole contract src depends on.
const sampleDoc = () => new LoroDoc() as unknown as CollaborativeDocument & LoroDoc;

const provisional = "documents|0000000000000000000000000000000a";
const durableRow = "documents|0000000000000000000000000000000b";
const otherRow = "documents|0000000000000000000000000000000c";

describe("carrying a retiring Loro session", () => {
  test("carries every operation when the row traded its id before anything landed", async () => {
    const retiring = session(provisional, "typed before the push landed");
    const replacement = session(durableRow);
    const carry = recorder({ live: [] });

    await carrySessionEdits(retiring, replacement, durableRow, carry.deps);

    expect(replacement.toJSON()).toEqual({ body: "typed before the push landed" });
    expect(carry.applied.map((call) => call.rowId)).toEqual([durableRow]);
  });

  test("carries what the replacement is missing when part of the session landed", async () => {
    const retiring = session(provisional, "half");
    const replacement = session(durableRow);
    replacement.import(retiring.export({ mode: "snapshot" }));
    retiring.getText("body").insert(4, " and half again");
    retiring.commit();
    const carry = recorder({ live: [] });

    await carrySessionEdits(retiring, replacement, durableRow, carry.deps);

    expect(replacement.toJSON()).toEqual({ body: "half and half again" });
    expect(carry.applied).toHaveLength(1);
  });

  test("offers nothing when the replacement already holds the whole session", async () => {
    const retiring = session(provisional, "already durable");
    const replacement = session(durableRow);
    replacement.import(retiring.export({ mode: "snapshot" }));
    const carry = recorder({ live: [] });

    await carrySessionEdits(retiring, replacement, durableRow, carry.deps);

    expect(carry.applied).toEqual([]);
  });

  test("refuses to splice a session into a document the reader merely moved to", async () => {
    const retiring = session(provisional, "belongs to the first document");
    const elsewhere = session(otherRow, "belongs to the second document");
    // The document the reader moved to is still there: this is a navigation, not a rebind.
    const carry = recorder({ live: [provisional, otherRow] });

    await carrySessionEdits(retiring, elsewhere, otherRow, carry.deps);

    expect(elsewhere.toJSON()).toEqual({ body: "belongs to the second document" });
    expect(carry.applied).toEqual([]);
  });

  test("refuses to splice a session into an untouched document that still exists", async () => {
    // Two empty histories are identical, so only the retiring row still being readable separates a
    // move to a fresh document from the rebind of a row whose provisional id was retired.
    const retiring = session(provisional, "typed into the first document");
    const untouched = session(otherRow);
    const carry = recorder({ live: [provisional, otherRow] });

    await carrySessionEdits(retiring, untouched, otherRow, carry.deps);

    expect(untouched.toJSON()).toEqual({});
    expect(carry.applied).toEqual([]);
  });

  test("carries into a reopened handle for the same row without consulting the store", async () => {
    const retiring = session(durableRow, "typed before the reopen");
    const reopened = session(durableRow);
    const carry = recorder({ live: [durableRow] });

    await carrySessionEdits(retiring, reopened, durableRow, carry.deps);

    expect(reopened.toJSON()).toEqual({ body: "typed before the reopen" });
    expect(carry.probed).toEqual([]);
  });

  test("treats an update the store already holds as durable rather than as a refusal", async () => {
    const retiring = session(provisional, "still draining");
    const replacement = session(durableRow);
    const carry = recorder({
      live: [],
      refuse: new Error("update must carry at least one authored operation"),
    });

    await expect(
      carrySessionEdits(retiring, replacement, durableRow, carry.deps),
    ).resolves.toBeUndefined();
  });

  test("reports any other refusal to the caller", async () => {
    const retiring = session(provisional, "refused");
    const replacement = session(durableRow);
    const carry = recorder({ live: [], refuse: new Error("not authorized to edit this document") });

    await expect(carrySessionEdits(retiring, replacement, durableRow, carry.deps)).rejects.toThrow(
      "not authorized",
    );
  });
});

function session(rowId: string, text?: string): LoroDoc {
  const doc = sampleDoc();
  rememberSessionRow(doc, rowId);
  if (text !== undefined) {
    doc.getText("body").insert(0, text);
    doc.commit();
  }
  return doc;
}

function recorder(script: { live: string[]; refuse?: Error }): {
  applied: Array<{ rowId: string; update: Uint8Array }>;
  probed: string[];
  deps: CarrySessionDeps;
} {
  const applied: Array<{ rowId: string; update: Uint8Array }> = [];
  const probed: string[] = [];
  return {
    applied,
    probed,
    deps: {
      apply: async (rowId, update) => {
        applied.push({ rowId, update });
        if (script.refuse) throw script.refuse;
      },
      isLive: async (rowId) => {
        probed.push(rowId);
        return script.live.includes(rowId);
      },
    },
  };
}
