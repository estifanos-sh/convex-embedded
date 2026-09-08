import { describe, expect, test } from "vitest";

import { actorOf, nativeEngine } from "../../src/component/crdt/native";
import { encodeGroup } from "../../src/kernel/author";
import { contextRoot, type ClockEntry } from "../../src/kernel/clock";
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

/**
 * The author-context root a client standing on `context` commits to.
 *
 * Derived through the production `contextRoot`, never read back from the component: the client
 * authors this value and the component checks it, so a fixture that took it from the verifier
 * would agree with the verifier however wrong both were. `CLIENT_FIRST` / `CLIENT_SECOND` at the
 * foot of this file pin the derivation against bytes `crates/storage/src/crdt/kernel.rs` wrote.
 */
const authorContextRoot = async (
  epoch: bigint,
  context: readonly ClockEntry[],
): Promise<Uint8Array> => fromHex((await contextRoot(new Uint8Array(32), epoch, context)).slice(4));

/**
 * One canonical `CGRP/v1` frame, authored the way the client authors one.
 *
 * By default the frame stands where a client writing its own actor's history stands: its first
 * group against the empty clock, and each later one against its own predecessor. A test whose
 * author saw another actor's group says so with `context`.
 */
const frame = async (
  actor: Uint8Array,
  counter: bigint,
  operations: readonly AuthoredOperation[],
  epoch = 0n,
  context?: readonly ClockEntry[],
): Promise<Uint8Array> =>
  encodeGroup(
    {
      groupId: groupId(actor, counter),
      epoch,
      authorContextRoot: await authorContextRoot(
        epoch,
        context ?? (counter === 0n ? [] : [{ actor, counter: counter - 1n, height: counter }]),
      ),
    },
    [...operations],
  );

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
  kind: "text" | "count" | "set" | "doc",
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
    const candidate = await frame(fromHex(PEER), 0n, [textInsert(null, "hi")]);
    expect(await engine.verify(request("text", PEER, splice(0, 0, "hi")), buffer(candidate))).toBe(
      true,
    );
  });

  test("refuses the same edit under a counter the field has not reached", async () => {
    const engine = nativeEngine();
    const candidate = await frame(fromHex(PEER), 1n, [textInsert(null, "hi")]);
    expect(await engine.verify(request("text", PEER, splice(0, 0, "hi")), buffer(candidate))).toBe(
      false,
    );
  });

  test("refuses a group whose author the declared peer does not derive", async () => {
    const engine = nativeEngine();
    const candidate = await frame(fromHex(OTHER), 0n, [textInsert(null, "hi")]);
    expect(await engine.verify(request("text", PEER, splice(0, 0, "hi")), buffer(candidate))).toBe(
      false,
    );
  });

  test("refuses a group carrying text the intent never asked for", async () => {
    const engine = nativeEngine();
    const candidate = await frame(fromHex(PEER), 0n, [textInsert(null, "hi there")]);
    expect(await engine.verify(request("text", PEER, splice(0, 0, "hi")), buffer(candidate))).toBe(
      false,
    );
  });

  test("refuses bytes that are not a canonical frame", async () => {
    const engine = nativeEngine();
    const candidate = await frame(fromHex(PEER), 0n, [textInsert(null, "hi")]);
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
    const first = await frame(actor, 0n, [textInsert(null, "hi")]);
    engine.import(buffer(first));

    // "hi" is two scalars under the first group's one operation, so deleting index one names that
    // operation's second scalar and the insertion anchors on its first.
    const second = await frame(actor, 1n, [
      { type: "textRetract", address: null, scalarIds: [scalarId(actor, 0n, 0, 1)] },
      textInsert(scalarId(actor, 0n, 0, 0), "ey"),
    ]);
    expect(await engine.verify(request("text", PEER, splice(1, 1, "ey")), buffer(second))).toBe(
      true,
    );

    // The same edit anchored on the wrong scalar is a different edit, whatever it spells.
    const misanchored = await frame(actor, 1n, [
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
    engine.import(buffer(await frame(actor, 0n, [textInsert(null, "hi")])));
    const candidate = await frame(actor, 1n, [textInsert(null, "x")]);
    expect(await engine.verify(request("text", PEER, splice(9, 0, "x")), buffer(candidate))).toBe(
      false,
    );
  });

  test("refuses a group whose identity the field already holds", async () => {
    const engine = nativeEngine();
    const actor = fromHex(PEER);
    const first = await frame(actor, 0n, [textInsert(null, "hi")]);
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
      await engine.verify(request("count", PEER, { op: "add", delta: 5 }), buffer(await add(5n))),
    ).toBe(true);
    expect(
      await engine.verify(request("count", PEER, { op: "add", delta: 5 }), buffer(await add(6n))),
    ).toBe(false);
  });

  test("admits a set member spelled as either the integer or the float that denotes it", async () => {
    const engine = nativeEngine();
    const actor = fromHex(PEER);
    const exact = await frame(actor, 0n, [
      { type: "setAdd", address: null, value: { kind: "bigint", value: 7n } },
    ]);
    const asFloat = await frame(actor, 0n, [
      { type: "setAdd", address: null, value: { kind: "number", bits: 0x401c_0000_0000_0000n } },
    ]);
    const intent = request("set", PEER, { op: "add", value: 7 });
    // Convex carries every JSON number as a float64, so the intent no longer says which spelling
    // the client's own parser chose. Both denote seven and both are admitted; nothing else is.
    expect(await engine.verify(intent, buffer(exact))).toBe(true);
    expect(await engine.verify(intent, buffer(asFloat))).toBe(true);
    const wrong = await frame(actor, 0n, [
      { type: "setAdd", address: null, value: { kind: "bigint", value: 8n } },
    ]);
    expect(await engine.verify(intent, buffer(wrong))).toBe(false);
  });

  test("admits a seeded initialization only against an empty causal base", async () => {
    const engine = nativeEngine();
    const seed = await frame(SEED_ACTOR, 0n, [textInsert(null, "abc")]);
    const intent = request("text", "73656564000000000000000000000001", {
      op: "initialize",
      value: "abc",
    });
    expect(await engine.verify(intent, buffer(seed))).toBe(true);

    engine.import(buffer(await frame(fromHex(PEER), 0n, [textInsert(null, "hi")])));
    expect(await engine.verify(intent, buffer(seed))).toBe(false);
  });

  test("stands a seeded operation on the seed group the client authored under it", async () => {
    const engine = nativeEngine();
    const actor = fromHex(PEER);
    // The client authors the seed under the reserved actor first, so the operation that follows
    // resolves its index against the seeded text — and stands on the seed causally too, which is
    // the context its author-context root has to name.
    const candidate = await frame(
      actor,
      0n,
      [{ type: "textRetract", address: null, scalarIds: [scalarId(SEED_ACTOR, 0n, 0, 0)] }],
      0n,
      [{ actor: SEED_ACTOR, counter: 0n, height: 1n }],
    );
    const intent = request("text", PEER, { ...splice(0, 1, ""), seed: "abc" });
    expect(await engine.verify(intent, buffer(candidate))).toBe(true);
  });

  test("admits a structural apply on its declared digest and its author", async () => {
    const engine = nativeEngine();
    const actor = fromHex(PEER);
    const candidate = await frame(actor, 4n, [
      { type: "mapAssign", address: null, key: encoder.encode("a"), value: { kind: "null" } },
    ]);
    const updateHash = await bytesHash(buffer(candidate));
    expect(
      await engine.verify(request("doc", PEER, { op: "apply", updateHash }), buffer(candidate)),
    ).toBe(true);
    expect(
      await engine.verify(
        request("doc", PEER, { op: "apply", updateHash: "0".repeat(64) }),
        buffer(candidate),
      ),
    ).toBe(false);
    expect(
      await engine.verify(request("doc", OTHER, { op: "apply", updateHash }), buffer(candidate)),
    ).toBe(false);
  });

  test("refuses a structural apply authored by the reserved seed actor", async () => {
    const engine = nativeEngine();
    const candidate = await frame(SEED_ACTOR, 0n, [
      { type: "mapAssign", address: null, key: encoder.encode("a"), value: { kind: "null" } },
    ]);
    const updateHash = await bytesHash(buffer(candidate));
    const seedPeer = "73656564000000000000000000000001";
    expect(
      await engine.verify(request("doc", seedPeer, { op: "apply", updateHash }), buffer(candidate)),
    ).toBe(false);
  });

  test("refuses an intent the field's kind cannot author, rather than raising", async () => {
    const engine = nativeEngine();
    const actor = fromHex(PEER);
    const candidate = await frame(actor, 0n, [textInsert(null, "hi")]);
    // A splice against a structural field, an initialization whose seed the kind cannot carry, and
    // an edit that authors nothing are all answers rather than faults: the caller asked whether
    // these bytes are the ones the application authorised.
    expect(await engine.verify(request("doc", PEER, splice(0, 0, "hi")), buffer(candidate))).toBe(
      false,
    );
    expect(
      await engine.verify(
        request("doc", PEER, { op: "initialize", value: "not an object" }),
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
    const candidate = await frame(fromHex(PEER), 0n, [textInsert(null, "hi")], 3n);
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
    expect(await engine.materialize("doc")).toEqual({});
  });

  test("merges the text a field's groups add up to", async () => {
    const engine = nativeEngine();
    engine.import(buffer(await frame(actor, 0n, [textInsert(null, "hi")])));
    engine.import(
      buffer(
        await frame(actor, 1n, [
          { type: "textRetract", address: null, scalarIds: [scalarId(actor, 0n, 0, 1)] },
          textInsert(scalarId(actor, 0n, 0, 0), "ey"),
        ]),
      ),
    );
    expect(await engine.materialize("text")).toBe("hey");
  });

  test("sums a count exactly and reads a set and a map", async () => {
    const counts = nativeEngine();
    counts.import(buffer(await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 5n }])));
    counts.import(
      buffer(await frame(actor, 1n, [{ type: "countAdd", address: null, delta: -2n }])),
    );
    expect(await counts.materialize("count")).toBe(3);

    const sets = nativeEngine();
    sets.import(
      buffer(
        await frame(actor, 0n, [
          { type: "setAdd", address: null, value: { kind: "string", value: "b" } },
          { type: "setAdd", address: null, value: { kind: "string", value: "a" } },
        ]),
      ),
    );
    expect(await sets.materialize("set")).toEqual(["a", "b"]);

    const maps = nativeEngine();
    maps.import(
      buffer(
        await frame(actor, 0n, [
          {
            type: "mapAssign",
            address: null,
            key: encoder.encode("k"),
            value: { kind: "string", value: "v" },
          },
        ]),
      ),
    );
    expect(await maps.materialize("doc")).toEqual({ k: "v" });
  });

  test("is idempotent under a group delivered twice", async () => {
    const engine = nativeEngine();
    const only = buffer(await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 4n }]));
    engine.import(only);
    engine.import(only);
    expect(await engine.materialize("count")).toBe(4);
  });
});

describe("native CRDT checkpoints", () => {
  const actor = fromHex(PEER);

  test("carries the field's groups verbatim and reads back as the same field", async () => {
    const engine = nativeEngine();
    engine.import(buffer(await frame(actor, 0n, [textInsert(null, "hi")])));
    engine.import(buffer(await frame(actor, 1n, [textInsert(scalarId(actor, 0n, 0, 1), "!")])));
    const snapshot = engine.snapshot(1024);
    expect(snapshot).not.toBeNull();

    const reopened = nativeEngine();
    reopened.import(buffer(snapshot!));
    expect(await reopened.materialize("text")).toBe("hi!");
    // A checkpoint of the reopened field is the same bytes: it is the groups it folds, not a
    // second encoding that could disagree with them.
    expect(reopened.snapshot(1024)).toEqual(snapshot);
  });

  test("declines a checkpoint that would not fit its budget, and an empty field's", async () => {
    const engine = nativeEngine();
    expect(engine.snapshot(1024)).toBeNull();
    engine.import(buffer(await frame(actor, 0n, [textInsert(null, "hi")])));
    expect(engine.snapshot(4)).toBeNull();
  });

  test("refuses a checkpoint whose framing runs past its end", () => {
    const engine = nativeEngine();
    const truncated = new Uint8Array(6);
    new DataView(truncated.buffer).setUint32(0, 128, false);
    expect(() => engine.import(buffer(truncated))).toThrow(/checkpoint/);
  });
});

/**
 * The author-context root, checked against frames a real client wrote rather than against frames
 * this file builds.
 *
 * `frame` above authors a zero root, which no production client produces: `CrdtField::author`
 * (`crates/storage/src/crdt/kernel.rs`) commits the root its merge engine derives, and that root is
 * a digest even over the empty clock. The two constants below are the exact bytes that kernel wrote
 * for two successive inserts into one field — recorded from it, because a fixture rebuilt from the
 * component's own constants would agree with the component however wrong both were.
 */
const CLIENT_FIRST =
  "4347525001000000530000000000000000000000000000000900000000000000000000000000000000" +
  "e91c4993b775b7164d5dce7f1fbf167e81dc807d747fb3bbcb36b9e0fc034c7500010a00000462617365";
const CLIENT_SECOND =
  "4347525001000000530000000000000000000000000000000900000000000000010000000000000000" +
  "8c566777de67cf048d0fea26482dbc536840b7f43b282eaa5bddd87b2fdd1e1c00010a0000042d74776f";

/** The 32 root bytes sit after the 9-byte prelude, the 24-byte group id, and the 8-byte epoch. */
const CONTEXT_ROOT_AT = 9 + 24 + 8;

const withZeroContextRoot = (bytes: Uint8Array): Uint8Array => {
  const out = bytes.slice();
  out.fill(0, CONTEXT_ROOT_AT, CONTEXT_ROOT_AT + 32);
  return out;
};

describe("native CRDT author-context admission", () => {
  const CLIENT_PEER = "00000000000000000000000000000009";
  const splice = (index: number, remove: number, insert: string) => ({
    op: "splice",
    index,
    delete: remove,
    insert,
  });

  test("the client's own roots are never zero, so a zero check refuses every real group", () => {
    for (const frame of [CLIENT_FIRST, CLIENT_SECOND]) {
      const root = fromHex(frame).subarray(CONTEXT_ROOT_AT, CONTEXT_ROOT_AT + 32);
      expect(root.some((byte) => byte !== 0)).toBe(true);
    }
  });

  test("admits the first edit a real client authors into an empty field", async () => {
    const engine = nativeEngine();
    expect(
      await engine.verify(
        request("text", CLIENT_PEER, splice(0, 0, "base")),
        buffer(fromHex(CLIENT_FIRST)),
      ),
    ).toBe(true);
  });

  test("admits the second edit a real client authors against the field it already holds", async () => {
    const engine = nativeEngine();
    engine.import(buffer(fromHex(CLIENT_FIRST)));
    expect(
      await engine.verify(
        request("text", CLIENT_PEER, splice(0, 0, "-two")),
        buffer(fromHex(CLIENT_SECOND)),
      ),
    ).toBe(true);
  });

  /**
   * The same two frames with their roots zeroed isolate what refuses them: everything else about
   * these bytes — actor, counter, epoch, operations — is what the intent authorises, so a run where
   * only the zeroed pair is admitted has found the author-context check and nothing else.
   */
  test("refuses a group whose author-context root this field has never held", async () => {
    const engine = nativeEngine();
    expect(
      await engine.verify(
        request("text", CLIENT_PEER, splice(0, 0, "base")),
        buffer(withZeroContextRoot(fromHex(CLIENT_FIRST))),
      ),
    ).toBe(false);

    engine.import(buffer(fromHex(CLIENT_FIRST)));
    expect(
      await engine.verify(
        request("text", CLIENT_PEER, splice(0, 0, "-two")),
        buffer(withZeroContextRoot(fromHex(CLIENT_SECOND))),
      ),
    ).toBe(false);
  });

  /**
   * A root the field will reach later is not a root its author can have seen. Admitting one would
   * let a client claim a causal context it never held, which is the whole of what this gate stops.
   */
  test("refuses a root drawn from a state the field has not reached yet", async () => {
    const engine = nativeEngine();
    const ahead = fromHex(CLIENT_FIRST).slice();
    ahead.set(
      fromHex(CLIENT_SECOND).subarray(CONTEXT_ROOT_AT, CONTEXT_ROOT_AT + 32),
      CONTEXT_ROOT_AT,
    );
    expect(
      await engine.verify(request("text", CLIENT_PEER, splice(0, 0, "base")), buffer(ahead)),
    ).toBe(false);
  });
});

describe("native CRDT nested containers", () => {
  const actor = fromHex(PEER);

  const operationId = (counter: bigint, ordinal: number): Uint8Array => {
    const out = new Uint8Array(25);
    out.set(groupId(actor, counter));
    out[24] = ordinal;
    return out;
  };

  const hexOf = (bytes: Uint8Array): string =>
    Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");

  /**
   * The same bytes `crates/storage/src/crdt/project.rs` reads through the Rust field.
   *
   * Spelled here rather than only encoded, because the two readers agreeing is the point: the
   * component reaches this value through `src/kernel`, the runtime lane reaches it through the
   * Rust engine, and a fixture only one of them drives would miss the divergence class this
   * projection exists to close.
   */
  const NESTED_DOC_FRAME =
    "434752500100000118aabbccddeeff00112233445566778899000000000000000000000000000000" +
    "00e91c4993b775b7164d5dce7f1fbf167e81dc807d747fb3bbcb36b9e0fc034c7500080003000500" +
    "010500046d65746109010372656607aabbccddeeff00112233445566778899000000000000000000" +
    "050004626f647907aabbccddeeff001122334455667788990000000000000000010501aabbccddee" +
    "ff0011223344556677889900000000000000000005776f726473080207aabbccddeeff0011223344" +
    "55667788990000000000000000020301780a01aabbccddeeff001122334455667788990000000000" +
    "00000001000568656c6c6f0201aabbccddeeff001122334455667788990000000000000000020107";

  /** A map, a text, and a count, each published exactly once by the group that creates it. */
  const nested = async (): Promise<Uint8Array> => {
    const meta = operationId(0n, 0);
    const body = operationId(0n, 1);
    const words = operationId(0n, 2);
    return frame(actor, 0n, [
      { type: "containerCreate", kind: 3 },
      { type: "containerCreate", kind: 5 },
      { type: "containerCreate", kind: 1 },
      {
        type: "mapAssign",
        address: null,
        key: encoder.encode("meta"),
        value: {
          kind: "object",
          entries: [{ key: "ref", value: { kind: "container", operationId: meta } }],
        },
      },
      {
        type: "mapAssign",
        address: null,
        key: encoder.encode("body"),
        value: { kind: "container", operationId: body },
      },
      {
        type: "mapAssign",
        address: meta,
        key: encoder.encode("words"),
        value: {
          kind: "array",
          items: [
            { kind: "container", operationId: words },
            { kind: "string", value: "x" },
          ],
        },
      },
      { type: "textInsert", address: body, after: null, text: encoder.encode("hello") },
      { type: "countAdd", address: words, delta: 7n },
    ]);
  };

  test("projects a doc field's nested containers as values, as the Rust reader does", async () => {
    // The encoding is asserted first: a drift here would leave the Rust fixture reading a history
    // this reader no longer produces, and the parity claim would quietly stop being tested.
    expect(hexOf(await nested())).toBe(NESTED_DOC_FRAME);

    const engine = nativeEngine();
    engine.import(buffer(await nested()));
    expect(engine.materialize("doc")).toEqual({
      body: "hello",
      meta: { ref: { words: [7, "x"] } },
    });
  });
});
