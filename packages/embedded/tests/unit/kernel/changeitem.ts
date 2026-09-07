import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  CHANGE_TYPES,
  CONTAINER_KINDS,
  encodeChangeItem,
  OWNER_DEPTH_MAX,
  type ChangeItem,
  type IdentityResolver,
} from "../../../src/kernel/changeitem.js";
import { concat, fromHex, hex } from "../../../src/kernel/identity.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/binding/behavior.json", import.meta.url),
    "utf8",
  ),
) as {
  change: {
    limits: { ownerDepth: number };
    itemEncoding: {
      actors: Record<string, string>;
      vectors: { name: string; item: ChangeItem; bytesHex: string; byteLength: number }[];
    };
  };
};

const { actors, vectors } = corpus.change.itemEncoding;

const u64 = (value: bigint): Uint8Array => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value, false);
  return bytes;
};

const u16 = (value: number): Uint8Array => {
  const bytes = new Uint8Array(2);
  new DataView(bytes.buffer).setUint16(0, value, false);
  return bytes;
};

const actor = (name: string): Uint8Array => {
  const found = actors[name];
  if (found === undefined) throw new Error(`unknown corpus actor ${name}`);
  return fromHex(found);
};

/**
 * The corpus spells identities readably; production spells them as an actor and a counter.
 *
 * Every id here derives from that same pair, which is why one resolver serves all of them: a group
 * is the pair, an operation adds its ordinal, and a scalar adds its offset into that operation's
 * run. The widths differ and the grammar says which is expected at each position.
 */
const ids: IdentityResolver = {
  group: (id) => {
    const [name, counter] = id.split(":");
    return concat(actor(name!), u64(BigInt(counter!)));
  },
  operation: (id) => {
    const [name, counter, ordinal] = id.split(":");
    return concat(actor(name!), u64(BigInt(counter!)), Uint8Array.of(Number(ordinal!)));
  },
  scalar: (id) => {
    const [operation, offset] = id.split("/");
    const [name, counter, ordinal] = operation!.split(":");
    return concat(
      actor(name!),
      u64(BigInt(counter!)),
      Uint8Array.of(Number(ordinal!)),
      u16(Number(offset!)),
    );
  },
};

describe("canonical change-item bytes", () => {
  for (const vector of vectors) {
    it(`encodes ${vector.name}`, () => {
      const bytes = encodeChangeItem(vector.item, ids);
      expect(hex(bytes)).toBe(vector.bytesHex);
      // The declared length is what the overflow meter counts, so it is asserted rather than
      // derived from the bytes it is meant to check.
      expect(bytes.length).toBe(vector.byteLength);
    });
  }

  it("covers every change type", () => {
    const covered = new Set(vectors.map((vector) => vector.item.type));
    expect([...covered].sort()).toEqual([...CHANGE_TYPES].sort());
  });

  it("tags types and kinds by their declaration order", () => {
    // The tag is the position in the union's declaration, so reordering either list is a wire
    // change rather than a refactor.
    expect(CHANGE_TYPES[0]).toBe("reset");
    expect(CONTAINER_KINDS[0]).toBe("register");
    for (const vector of vectors) {
      expect(fromHex(vector.bytesHex)[0]).toBe(CHANGE_TYPES.indexOf(vector.item.type));
    }
  });
});

describe("what the change-item codec bounds", () => {
  const base = vectors.find((vector) => vector.name === "reset-baseline")!;

  it("admits an owner path at the depth bound and refuses one past it", () => {
    const deep = vectors.reduce((widest, vector) =>
      vector.item.owners.length > widest.item.owners.length ? vector : widest,
    );
    expect(deep.item.owners.length).toBe(corpus.change.limits.ownerDepth + 1);
    // The root sits one beyond the dynamic depth bound, so 65 entries is the largest legal path.
    expect(() => encodeChangeItem(deep.item, ids)).not.toThrow();
    const past = {
      ...deep.item,
      owners: [...deep.item.owners, deep.item.owners[1]!],
    } as ChangeItem;
    expect(() => encodeChangeItem(past, ids)).toThrow(/ownerDepth/u);
    expect(OWNER_DEPTH_MAX).toBe(corpus.change.limits.ownerDepth);
  });

  it("refuses a type or kind it does not know", () => {
    expect(() =>
      encodeChangeItem({ ...base.item, type: "future" } as unknown as ChangeItem, ids),
    ).toThrow(/unknownType/u);
    expect(() =>
      encodeChangeItem(
        { ...base.item, container: { kind: "future", ref: null } } as unknown as ChangeItem,
        ids,
      ),
    ).toThrow(/unknownKind/u);
  });

  it("counts a text run's scalars, not its UTF-8 bytes or its code units", () => {
    const text = vectors.find((vector) => vector.name === "text-astral-runs")!;
    const run = (text.item as unknown as { values: { text: string; scalarIds: string[] }[] })
      .values[0]!;
    expect(run.scalarIds.length).toBe([...run.text].length);
    // Three numbers that are all different, which is the whole reason the ids travel with the run.
    expect(run.text.length).not.toBe(run.scalarIds.length);
    expect(new TextEncoder().encode(run.text).length).not.toBe(run.scalarIds.length);
  });

  it("spells a materialized count as an exact sum, not as an authored delta", () => {
    const count = vectors.find((vector) => vector.name === "count-negative-wide")!;
    const total = BigInt((count.item as unknown as { value: string }).value);
    // Wider than the fixed 32-byte authored-delta descriptor could hold as a running sum.
    expect(total).toBe(-(2n ** 128n));
    expect(hex(encodeChangeItem(count.item, ids))).toBe(count.bytesHex);
  });

  it("carries a float by its exact bits", () => {
    const register = vectors.find((vector) => vector.name === "register-astral-value")!;
    // A decimal rendering would round-trip differently on a different platform, and these bytes are
    // compared across replicas.
    expect(register.bytesHex).toContain("3ff8000000000000");
  });
});
