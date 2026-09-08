import { describe, expect, test } from "vitest";

import { actorOf, nativeEngine } from "../../src/component/crdt/native";
import { encodeGroup } from "../../src/kernel/author";
import type { AuthoredOperation } from "../../src/kernel/operation";
import { bytesHash } from "../../src/lib/hash";

/**
 * The reserved seed actor, spelled here rather than imported.
 *
 * A test that took the constant from the module under test would agree with it however it changed;
 * these bytes are the ones `crates/storage/src/crdt/kernel.rs` writes.
 */
const SEED_ACTOR = Uint8Array.of(0x73, 0x65, 0x65, 0x64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1);
const PEER = "aabbccddeeff00112233445566778899";
const OTHER = "99887766554433221100ffeeddccbbaa";

const encoder = new TextEncoder();

const fromHex = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../g)!, (pair) => Number.parseInt(pair, 16));

const groupId = (actor: Uint8Array, counter: bigint): Uint8Array => {
  const out = new Uint8Array(24);
  out.set(actor);
  new DataView(out.buffer).setBigUint64(16, counter, false);
  return out;
};

/** One canonical `CGRP/v1` frame, authored the way the client authors one. */
const frame = (
  actor: Uint8Array,
  counter: bigint,
  operations: readonly AuthoredOperation[],
  epoch = 0n,
): Uint8Array =>
  encodeGroup({ groupId: groupId(actor, counter), epoch, authorContextRoot: new Uint8Array(32) }, [
    ...operations,
  ]);

const scalarId = (
  actor: Uint8Array,
  counter: bigint,
  ordinal: number,
  offset: number,
): Uint8Array => {
  const out = new Uint8Array(27);
  out.set(groupId(actor, counter));
  out[24] = ordinal;
  out[25] = (offset >> 8) & 0xff;
  out[26] = offset & 0xff;
  return out;
};

const request = (
  kind: "text" | "count" | "set" | "loro",
  peerId: string,
  intent: unknown,
): ArrayBuffer =>
  encoder.encode(JSON.stringify({ kind, peerId, peers: [peerId], intent })).buffer as ArrayBuffer;

const buffer = (bytes: Uint8Array): ArrayBuffer =>
  bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;

const textInsert = (after: Uint8Array | null, text: string): AuthoredOperation => ({
  type: "textInsert",
  address: null,
  after,
  text: encoder.encode(text),
});

describe("native CRDT actor derivation", () => {
  test("takes a peer that already spells an actor and hashes one that does not", async () => {
    expect(await actorOf(PEER)).toEqual(fromHex(PEER));
    // `SHA256("convex-embedded/peer/v1\0" || "42")` truncated to sixteen bytes, computed
    // independently of this implementation; the client derives the same actor for the same peer.
    expect(await actorOf("42")).toEqual(fromHex("1ec6521ee190e692707b5dc601710247"));
  });
});

describe("native CRDT verification", () => {
  const splice = (index: number, remove: number, insert: string) => ({
    op: "splice",
    index,
    delete: remove,
    insert,
  });

  test("admits the group a text splice authorises against an empty field", async () => {
    const engine = nativeEngine();
    const candidate = frame(fromHex(PEER), 0n, [textInsert(null, "hi")]);
    expect(await engine.verify(request("text", PEER, splice(0, 0, "hi")), buffer(candidate))).toBe(
      true,
    );
  });

  test("refuses the same edit under a counter the field has not reached", async () => {
    const engine = nativeEngine();
    const candidate = frame(fromHex(PEER), 1n, [textInsert(null, "hi")]);
    expect(await engine.verify(request("text", PEER, splice(0, 0, "hi")), buffer(candidate))).toBe(
      false,
    );
  });

  test("refuses a group whose author the declared peer does not derive", async () => {
    const engine = nativeEngine();
    const candidate = frame(fromHex(OTHER), 0n, [textInsert(null, "hi")]);
    expect(await engine.verify(request("text", PEER, splice(0, 0, "hi")), buffer(candidate))).toBe(
      false,
    );
  });

  test("refuses a group carrying text the intent never asked for", async () => {
    const engine = nativeEngine();
    const candidate = frame(fromHex(PEER), 0n, [textInsert(null, "hi there")]);
    expect(await engine.verify(request("text", PEER, splice(0, 0, "hi")), buffer(candidate))).toBe(
      false,
    );
  });

  test("refuses bytes that are not a canonical frame", async () => {
    const engine = nativeEngine();
    const candidate = frame(fromHex(PEER), 0n, [textInsert(null, "hi")]);
    expect(
      await engine.verify(
        request("text", PEER, splice(0, 0, "hi")),
        buffer(candidate.slice(0, 40)),
      ),
    ).toBe(false);
  });

  test("resolves a splice index against the causal base the field already holds", async () => {
    const engine = nativeEngine();
    const actor = fromHex(PEER);
    const first = frame(actor, 0n, [textInsert(null, "hi")]);
    engine.import(buffer(first));

    // "hi" is two scalars under the first group's one operation, so deleting index one names that
    // operation's second scalar and the insertion anchors on its first.
    const second = frame(actor, 1n, [
      { type: "textRetract", address: null, scalarIds: [scalarId(actor, 0n, 0, 1)] },
      textInsert(scalarId(actor, 0n, 0, 0), "ey"),
    ]);
    expect(await engine.verify(request("text", PEER, splice(1, 1, "ey")), buffer(second))).toBe(
      true,
    );

    // The same edit anchored on the wrong scalar is a different edit, whatever it spells.
    const misanchored = frame(actor, 1n, [
      { type: "textRetract", address: null, scalarIds: [scalarId(actor, 0n, 0, 1)] },
      textInsert(scalarId(actor, 0n, 0, 1), "ey"),
    ]);
    expect(
      await engine.verify(request("text", PEER, splice(1, 1, "ey")), buffer(misanchored)),
    ).toBe(false);
  });

  test("refuses a splice that runs past the end of the field", async () => {
    const engine = nativeEngine();
    const actor = fromHex(PEER);
    engine.import(buffer(frame(actor, 0n, [textInsert(null, "hi")])));
    const candidate = frame(actor, 1n, [textInsert(null, "x")]);
    expect(await engine.verify(request("text", PEER, splice(9, 0, "x")), buffer(candidate))).toBe(
      false,
    );
  });

  test("refuses a group whose identity the field already holds", async () => {
    const engine = nativeEngine();
    const actor = fromHex(PEER);
    const first = frame(actor, 0n, [textInsert(null, "hi")]);
    engine.import(buffer(first));
    expect(await engine.verify(request("text", PEER, splice(0, 0, "hi")), buffer(first))).toBe(
      false,
    );
  });

  test("admits a count delta and refuses one the intent did not name", async () => {
    const engine = nativeEngine();
    const actor = fromHex(PEER);
    const add = (delta: bigint) =>
      frame(actor, 0n, [{ type: "countAdd", address: null, delta } satisfies AuthoredOperation]);
    expect(
      await engine.verify(request("count", PEER, { op: "add", delta: 5 }), buffer(add(5n))),
    ).toBe(true);
    expect(
      await engine.verify(request("count", PEER, { op: "add", delta: 5 }), buffer(add(6n))),
    ).toBe(false);
  });

  test("admits a set member spelled as either the integer or the float that denotes it", async () => {
    const engine = nativeEngine();
    const actor = fromHex(PEER);
    const exact = frame(actor, 0n, [
      { type: "setAdd", address: null, value: { kind: "bigint", value: 7n } },
    ]);
    const asFloat = frame(actor, 0n, [
      { type: "setAdd", address: null, value: { kind: "number", bits: 0x401c_0000_0000_0000n } },
    ]);
    const intent = request("set", PEER, { op: "add", value: 7 });
    // Convex carries every JSON number as a float64, so the intent no longer says which spelling
    // the client's own parser chose. Both denote seven and both are admitted; nothing else is.
    expect(await engine.verify(intent, buffer(exact))).toBe(true);
    expect(await engine.verify(intent, buffer(asFloat))).toBe(true);
    const wrong = frame(actor, 0n, [
      { type: "setAdd", address: null, value: { kind: "bigint", value: 8n } },
    ]);
    expect(await engine.verify(intent, buffer(wrong))).toBe(false);
  });

  test("admits a seeded initialization only against an empty causal base", async () => {
    const engine = nativeEngine();
    const seed = frame(SEED_ACTOR, 0n, [textInsert(null, "abc")]);
    const intent = request("text", "73656564000000000000000000000001", {
      op: "initialize",
      value: "abc",
    });
    expect(await engine.verify(intent, buffer(seed))).toBe(true);

    engine.import(buffer(frame(fromHex(PEER), 0n, [textInsert(null, "hi")])));
    expect(await engine.verify(intent, buffer(seed))).toBe(false);
  });

  test("stands a seeded operation on the seed group the client authored under it", async () => {
    const engine = nativeEngine();
    const actor = fromHex(PEER);
    // The client authors the seed under the reserved actor first, so the operation that follows
    // resolves its index against the seeded text.
    const candidate = frame(actor, 0n, [
      { type: "textRetract", address: null, scalarIds: [scalarId(SEED_ACTOR, 0n, 0, 0)] },
    ]);
    const intent = request("text", PEER, { ...splice(0, 1, ""), seed: "abc" });
    expect(await engine.verify(intent, buffer(candidate))).toBe(true);
  });

  test("admits a structural apply on its declared digest and its author", async () => {
    const engine = nativeEngine();
    const actor = fromHex(PEER);
    const candidate = frame(actor, 4n, [
      { type: "mapAssign", address: null, key: encoder.encode("a"), value: { kind: "null" } },
    ]);
    const updateHash = await bytesHash(buffer(candidate));
    expect(
      await engine.verify(request("loro", PEER, { op: "apply", updateHash }), buffer(candidate)),
    ).toBe(true);
    expect(
      await engine.verify(
        request("loro", PEER, { op: "apply", updateHash: "0".repeat(64) }),
        buffer(candidate),
      ),
    ).toBe(false);
    expect(
      await engine.verify(request("loro", OTHER, { op: "apply", updateHash }), buffer(candidate)),
    ).toBe(false);
  });

  test("refuses a structural apply authored by the reserved seed actor", async () => {
    const engine = nativeEngine();
    const candidate = frame(SEED_ACTOR, 0n, [
      { type: "mapAssign", address: null, key: encoder.encode("a"), value: { kind: "null" } },
    ]);
    const updateHash = await bytesHash(buffer(candidate));
    const seedPeer = "73656564000000000000000000000001";
    expect(
      await engine.verify(
        request("loro", seedPeer, { op: "apply", updateHash }),
        buffer(candidate),
      ),
    ).toBe(false);
  });

  test("refuses an intent the field's kind cannot author, rather than raising", async () => {
    const engine = nativeEngine();
    const actor = fromHex(PEER);
    const candidate = frame(actor, 0n, [textInsert(null, "hi")]);
    // A splice against a structural field, an initialization whose seed the kind cannot carry, and
    // an edit that authors nothing are all answers rather than faults: the caller asked whether
    // these bytes are the ones the application authorised.
    expect(await engine.verify(request("loro", PEER, splice(0, 0, "hi")), buffer(candidate))).toBe(
      false,
    );
    expect(
      await engine.verify(
        request("loro", PEER, { op: "initialize", value: "not an object" }),
        buffer(candidate),
      ),
    ).toBe(false);
    expect(await engine.verify(request("text", PEER, splice(0, 0, "")), buffer(candidate))).toBe(
      false,
    );
    expect(await engine.verify(encoder.encode("{").buffer as ArrayBuffer, buffer(candidate))).toBe(
      false,
    );
  });

  test("refuses a group authored into another epoch", async () => {
    const engine = nativeEngine();
    const candidate = frame(fromHex(PEER), 0n, [textInsert(null, "hi")], 3n);
    expect(await engine.verify(request("text", PEER, splice(0, 0, "hi")), buffer(candidate))).toBe(
      false,
    );
  });
});

describe("native CRDT materialization", () => {
  const actor = fromHex(PEER);

  test("reads an empty field as its kind's empty value", async () => {
    const engine = nativeEngine();
    expect(await engine.materialize("text")).toBe("");
    expect(await engine.materialize("count")).toBe(0);
    expect(await engine.materialize("set")).toEqual([]);
    expect(await engine.materialize("loro")).toEqual({});
  });

  test("merges the text a field's groups add up to", async () => {
    const engine = nativeEngine();
    engine.import(buffer(frame(actor, 0n, [textInsert(null, "hi")])));
    engine.import(
      buffer(
        frame(actor, 1n, [
          { type: "textRetract", address: null, scalarIds: [scalarId(actor, 0n, 0, 1)] },
          textInsert(scalarId(actor, 0n, 0, 0), "ey"),
        ]),
      ),
    );
    expect(await engine.materialize("text")).toBe("hey");
  });

  test("sums a count exactly and reads a set and a map", async () => {
    const counts = nativeEngine();
    counts.import(buffer(frame(actor, 0n, [{ type: "countAdd", address: null, delta: 5n }])));
    counts.import(buffer(frame(actor, 1n, [{ type: "countAdd", address: null, delta: -2n }])));
    expect(await counts.materialize("count")).toBe(3);

    const sets = nativeEngine();
    sets.import(
      buffer(
        frame(actor, 0n, [
          { type: "setAdd", address: null, value: { kind: "string", value: "b" } },
          { type: "setAdd", address: null, value: { kind: "string", value: "a" } },
        ]),
      ),
    );
    expect(await sets.materialize("set")).toEqual(["a", "b"]);

    const maps = nativeEngine();
    maps.import(
      buffer(
        frame(actor, 0n, [
          {
            type: "mapAssign",
            address: null,
            key: encoder.encode("k"),
            value: { kind: "string", value: "v" },
          },
        ]),
      ),
    );
    expect(await maps.materialize("loro")).toEqual({ k: "v" });
  });

  test("is idempotent under a group delivered twice", async () => {
    const engine = nativeEngine();
    const only = buffer(frame(actor, 0n, [{ type: "countAdd", address: null, delta: 4n }]));
    engine.import(only);
    engine.import(only);
    expect(await engine.materialize("count")).toBe(4);
  });
});

describe("native CRDT checkpoints", () => {
  const actor = fromHex(PEER);

  test("carries the field's groups verbatim and reads back as the same field", async () => {
    const engine = nativeEngine();
    engine.import(buffer(frame(actor, 0n, [textInsert(null, "hi")])));
    engine.import(buffer(frame(actor, 1n, [textInsert(scalarId(actor, 0n, 0, 1), "!")])));
    const snapshot = engine.snapshot(1024);
    expect(snapshot).not.toBeNull();

    const reopened = nativeEngine();
    reopened.import(buffer(snapshot!));
    expect(await reopened.materialize("text")).toBe("hi!");
    // A checkpoint of the reopened field is the same bytes: it is the groups it folds, not a
    // second encoding that could disagree with them.
    expect(reopened.snapshot(1024)).toEqual(snapshot);
  });

  test("declines a checkpoint that would not fit its budget, and an empty field's", () => {
    const engine = nativeEngine();
    expect(engine.snapshot(1024)).toBeNull();
    engine.import(buffer(frame(actor, 0n, [textInsert(null, "hi")])));
    expect(engine.snapshot(4)).toBeNull();
  });

  test("refuses a checkpoint whose framing runs past its end", () => {
    const engine = nativeEngine();
    const truncated = new Uint8Array(6);
    new DataView(truncated.buffer).setUint32(0, 128, false);
    expect(() => engine.import(buffer(truncated))).toThrow(/checkpoint/);
  });
});
