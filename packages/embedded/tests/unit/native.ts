import { describe, expect, test, vi } from "vitest";

import { actorFromId, FieldEngine } from "../../src/component/merge/engine";
import { ContextClock } from "../../src/merge/context";
import { encodeGroup } from "../../src/merge/author";
import { contextRoot, type ClockEntry } from "../../src/merge/clock";
import type { AuthoredOperation } from "../../src/merge/operation";
import { bytesHash } from "../../src/lib/hash";
import { compareBytes, hex } from "../../src/merge/identity";

/**
 * The reserved seed actor, spelled here rather than imported.
 *
 * A test that took the constant from the module under test would agree with it however it changed;
 * these bytes are the ones `crates/storage/src/merge/state.rs` writes.
 */
const SEED_ACTOR = Uint8Array.of(0x73, 0x65, 0x65, 0x64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1);
const ACTOR = "aabbccddeeff00112233445566778899";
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
 * foot of this file pin the derivation against bytes `crates/storage/src/merge/state.rs` wrote.
 */
const authorContextRoot = (epoch: bigint, context: readonly ClockEntry[]): Uint8Array =>
  fromHex(contextRoot(new Uint8Array(32), epoch, context).slice(3));

/**
 * One canonical group frame, authored the way the client authors one.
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
): Promise<Uint8Array> => {
  const leaves = [
    ...(context ?? (counter === 0n ? [] : [{ actor, counter: counter - 1n, height: counter }])),
  ].sort((left, right) => compareBytes(left.actor, right.actor));
  return encodeGroup(
    {
      groupId: groupId(actor, counter),
      epoch,
      authorContextRoot: authorContextRoot(epoch, leaves),
      authorContext: leaves,
    },
    [...operations],
  );
};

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
  actorId: string,
  intent: unknown,
): ArrayBuffer => encoder.encode(JSON.stringify({ kind, actorId, intent })).buffer as ArrayBuffer;

const buffer = (bytes: Uint8Array): ArrayBuffer =>
  bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;

const checkpoint = (...frames: readonly Uint8Array[]): Uint8Array => {
  const bytes = frames.reduce((total, frame) => total + frame.byteLength + 4, 0);
  const result = new Uint8Array(bytes);
  const view = new DataView(result.buffer);
  let at = 0;
  for (const frame of frames) {
    view.setUint32(at, frame.byteLength, false);
    result.set(frame, at + 4);
    at += frame.byteLength + 4;
  }
  return result;
};

const textInsert = (after: Uint8Array | null, text: string): AuthoredOperation => ({
  type: "textInsert",
  address: null,
  after,
  text: encoder.encode(text),
});

describe("native merge actor identity", () => {
  test("accepts one canonical nonzero actor id", () => {
    expect(actorFromId(ACTOR)).toEqual(fromHex(ACTOR));
  });

  test.each([
    "42",
    "AABBCCDDEEFF00112233445566778899",
    "00000000000000000000000000000000",
    "not-an-actor",
  ])("rejects noncanonical actor id %s", (actorId) => {
    expect(actorFromId(actorId)).toBeNull();
  });
});

describe("native merge verification", () => {
  const splice = (index: number, remove: number, insert: string) => ({
    op: "splice",
    index,
    delete: remove,
    insert,
  });

  test.each([
    [
      "admits the group a text splice authorises against an empty field",
      ACTOR,
      0n,
      "hi",
      "admitted",
    ],
    ["refuses the same edit under a counter the field has not reached", ACTOR, 1n, "hi", "refused"],
    ["refuses a group whose author the declared actor does not derive", OTHER, 0n, "hi", "refused"],
    ["refuses a group carrying text the intent never asked for", ACTOR, 0n, "hi there", "refused"],
  ] as const)("%s", async (_name, actorId, counter, text, verdict) => {
    const engine = new FieldEngine();
    const candidate = await frame(fromHex(actorId), counter, [textInsert(null, text)]);
    expect(await engine.verify(request("text", ACTOR, splice(0, 0, "hi")), buffer(candidate))).toBe(
      verdict,
    );
  });

  test("refuses bytes that are not a canonical frame", async () => {
    const engine = new FieldEngine();
    const candidate = await frame(fromHex(ACTOR), 0n, [textInsert(null, "hi")]);
    expect(
      await engine.verify(
        request("text", ACTOR, splice(0, 0, "hi")),
        buffer(candidate.slice(0, 40)),
      ),
    ).toBe("refused");
  });

  test("refuses a request carrying the removed peerId field", async () => {
    const engine = new FieldEngine();
    const candidate = await frame(fromHex(ACTOR), 0n, [textInsert(null, "hi")]);
    const legacy = encoder.encode(
      JSON.stringify({ kind: "text", peerId: ACTOR, intent: splice(0, 0, "hi") }),
    ).buffer as ArrayBuffer;
    expect(await engine.verify(legacy, buffer(candidate))).toBe("refused");
  });

  test("resolves a splice index against the causal base the field already holds", async () => {
    const engine = new FieldEngine();
    const actor = fromHex(ACTOR);
    const first = await frame(actor, 0n, [textInsert(null, "hi")]);
    engine.import(buffer(first));

    // "hi" is two scalars under the first group's one operation, so deleting index one names that
    // operation's second scalar and the insertion anchors on its first.
    const second = await frame(actor, 1n, [
      { type: "textRetract", address: null, scalarIds: [scalarId(actor, 0n, 0, 1)] },
      textInsert(scalarId(actor, 0n, 0, 0), "ey"),
    ]);
    expect(await engine.verify(request("text", ACTOR, splice(1, 1, "ey")), buffer(second))).toBe(
      "admitted",
    );

    // The same edit anchored on the wrong scalar is a different edit, whatever it spells.
    const misanchored = await frame(actor, 1n, [
      { type: "textRetract", address: null, scalarIds: [scalarId(actor, 0n, 0, 1)] },
      textInsert(scalarId(actor, 0n, 0, 1), "ey"),
    ]);
    expect(
      await engine.verify(request("text", ACTOR, splice(1, 1, "ey")), buffer(misanchored)),
    ).toBe("refused");
  });

  test("refuses a splice that runs past the end of the field", async () => {
    const engine = new FieldEngine();
    const actor = fromHex(ACTOR);
    engine.import(buffer(await frame(actor, 0n, [textInsert(null, "hi")])));
    const candidate = await frame(actor, 1n, [textInsert(null, "x")]);
    expect(await engine.verify(request("text", ACTOR, splice(9, 0, "x")), buffer(candidate))).toBe(
      "refused",
    );
  });

  test("refuses a group whose identity the field already holds", async () => {
    const engine = new FieldEngine();
    const actor = fromHex(ACTOR);
    const first = await frame(actor, 0n, [textInsert(null, "hi")]);
    engine.import(buffer(first));
    expect(await engine.verify(request("text", ACTOR, splice(0, 0, "hi")), buffer(first))).toBe(
      "refused",
    );
  });

  test("admits a count delta and refuses one the intent did not name", async () => {
    const engine = new FieldEngine();
    const actor = fromHex(ACTOR);
    const add = (delta: bigint) =>
      frame(actor, 0n, [{ type: "countAdd", address: null, delta } satisfies AuthoredOperation]);
    expect(
      await engine.verify(request("count", ACTOR, { op: "add", delta: 5 }), buffer(await add(5n))),
    ).toBe("admitted");
    expect(
      await engine.verify(request("count", ACTOR, { op: "add", delta: 5 }), buffer(await add(6n))),
    ).toBe("refused");
  });

  test("admits a set member spelled as either the integer or the float that denotes it", async () => {
    const engine = new FieldEngine();
    const actor = fromHex(ACTOR);
    const exact = await frame(actor, 0n, [
      { type: "setAdd", address: null, value: { kind: "bigint", value: 7n } },
    ]);
    const asFloat = await frame(actor, 0n, [
      { type: "setAdd", address: null, value: { kind: "number", bits: 0x401c_0000_0000_0000n } },
    ]);
    const intent = request("set", ACTOR, { op: "add", value: 7 });
    // Convex carries every JSON number as a float64, so the intent no longer says which spelling
    // the client's own parser chose. Both denote seven and both are admitted; nothing else is.
    expect(await engine.verify(intent, buffer(exact))).toBe("admitted");
    expect(await engine.verify(intent, buffer(asFloat))).toBe("admitted");
    const wrong = await frame(actor, 0n, [
      { type: "setAdd", address: null, value: { kind: "bigint", value: 8n } },
    ]);
    expect(await engine.verify(intent, buffer(wrong))).toBe("refused");
  });

  test("admits a seeded initialization only against an empty causal base", async () => {
    const engine = new FieldEngine();
    const seed = await frame(SEED_ACTOR, 0n, [textInsert(null, "abc")]);
    const intent = request("text", "73656564000000000000000000000001", {
      op: "initialize",
      value: "abc",
    });
    expect(await engine.verify(intent, buffer(seed))).toBe("admitted");

    engine.import(buffer(await frame(fromHex(ACTOR), 0n, [textInsert(null, "hi")])));
    expect(await engine.verify(intent, buffer(seed))).toBe("refused");
  });

  test("stands a seeded operation on the seed group the client authored under it", async () => {
    const engine = new FieldEngine();
    const actor = fromHex(ACTOR);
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
    const intent = request("text", ACTOR, { ...splice(0, 1, ""), seed: "abc" });
    expect(await engine.verify(intent, buffer(candidate))).toBe("admitted");
  });

  test("admits a structural apply on its declared digest and its author", async () => {
    const engine = new FieldEngine();
    const actor = fromHex(ACTOR);
    const candidate = await frame(actor, 0n, [
      { type: "mapAssign", address: null, key: encoder.encode("a"), value: { kind: "null" } },
    ]);
    const updateHash = await bytesHash(buffer(candidate));
    expect(
      await engine.verify(request("doc", ACTOR, { op: "apply", updateHash }), buffer(candidate)),
    ).toBe("admitted");
    expect(
      await engine.verify(
        request("doc", ACTOR, { op: "apply", updateHash: "0".repeat(64) }),
        buffer(candidate),
      ),
    ).toBe("refused");
    expect(
      await engine.verify(request("doc", OTHER, { op: "apply", updateHash }), buffer(candidate)),
    ).toBe("refused");
  });

  /**
   * The pipelined suffix of a held-back push: the group's leaves name its author's own earlier
   * group, which this field has not been given. Refusing it would retire work the author still
   * holds; the verdict is to wait for the prefix, which the deployment spells as a rebase.
   */
  test("defers a structural apply standing on a group this field has not held", async () => {
    const engine = new FieldEngine();
    const actor = fromHex(ACTOR);
    const candidate = await frame(actor, 4n, [
      { type: "mapAssign", address: null, key: encoder.encode("a"), value: { kind: "null" } },
    ]);
    const updateHash = await bytesHash(buffer(candidate));
    expect(
      await engine.verify(request("doc", ACTOR, { op: "apply", updateHash }), buffer(candidate)),
    ).toBe("deferred");
  });

  test("admits an opaque apply for each declared non-document root", async () => {
    const cases: Array<["text" | "count" | "set", AuthoredOperation]> = [
      ["text", textInsert(null, "native root")],
      ["count", { type: "countAdd", address: null, delta: 3n }],
      ["set", { type: "setAdd", address: null, value: { kind: "string", value: "native" } }],
    ];
    for (const [kind, operation] of cases) {
      const candidate = await frame(fromHex(ACTOR), 0n, [operation]);
      const updateHash = await bytesHash(buffer(candidate));
      expect(
        await new FieldEngine().verify(
          request(kind, ACTOR, { op: "apply", updateHash }),
          buffer(candidate),
        ),
      ).toBe("admitted");
    }
  });

  test("refuses a structural apply authored by the reserved seed actor", async () => {
    const engine = new FieldEngine();
    const candidate = await frame(SEED_ACTOR, 0n, [
      { type: "mapAssign", address: null, key: encoder.encode("a"), value: { kind: "null" } },
    ]);
    const updateHash = await bytesHash(buffer(candidate));
    const seedActor = "73656564000000000000000000000001";
    expect(
      await engine.verify(
        request("doc", seedActor, { op: "apply", updateHash }),
        buffer(candidate),
      ),
    ).toBe("refused");
  });

  test("refuses a structural doc apply whose root is text without changing the field", async () => {
    const engine = new FieldEngine();
    const candidate = await frame(fromHex(ACTOR), 0n, [textInsert(null, "wrong root")]);
    const updateHash = await bytesHash(buffer(candidate));

    expect(
      await engine.verify(request("doc", ACTOR, { op: "apply", updateHash }), buffer(candidate)),
    ).toBe("refused");
    expect(engine.snapshot(1024)).toBeNull();
  });

  test("refuses a forged structural container collision without changing the field", async () => {
    const engine = new FieldEngine();
    const actor = fromHex(ACTOR);
    const first = await frame(actor, 0n, [
      { type: "mapAssign", address: null, key: encoder.encode("a"), value: { kind: "null" } },
    ]);
    const collision = await frame(actor, 0n, [
      { type: "mapAssign", address: null, key: encoder.encode("b"), value: { kind: "null" } },
    ]);
    const forged = checkpoint(first, collision);
    const updateHash = await bytesHash(buffer(forged));

    expect(
      await engine.verify(request("doc", ACTOR, { op: "apply", updateHash }), buffer(forged)),
    ).toBe("refused");
    expect(engine.snapshot(1024)).toBeNull();

    const replay = checkpoint(first, first);
    const replayHash = await bytesHash(buffer(replay));
    expect(
      await engine.verify(
        request("doc", ACTOR, { op: "apply", updateHash: replayHash }),
        buffer(replay),
      ),
    ).toBe("admitted");
    expect(engine.snapshot(1024)).toBeNull();
  });

  test("refuses an intent the field's kind cannot author, rather than raising", async () => {
    const engine = new FieldEngine();
    const actor = fromHex(ACTOR);
    const candidate = await frame(actor, 0n, [textInsert(null, "hi")]);
    // A splice against a structural field, an initialization whose seed the kind cannot carry, and
    // an edit that authors nothing are all answers rather than faults: the caller asked whether
    // these bytes are the ones the application authorised.
    expect(await engine.verify(request("doc", ACTOR, splice(0, 0, "hi")), buffer(candidate))).toBe(
      "refused",
    );
    expect(
      await engine.verify(
        request("doc", ACTOR, { op: "initialize", value: "not an object" }),
        buffer(candidate),
      ),
    ).toBe("refused");
    expect(await engine.verify(request("text", ACTOR, splice(0, 0, "")), buffer(candidate))).toBe(
      "refused",
    );
    expect(await engine.verify(encoder.encode("{").buffer as ArrayBuffer, buffer(candidate))).toBe(
      "refused",
    );
  });

  test("refuses a group authored into another epoch", async () => {
    const engine = new FieldEngine();
    const candidate = await frame(fromHex(ACTOR), 0n, [textInsert(null, "hi")], 3n);
    expect(await engine.verify(request("text", ACTOR, splice(0, 0, "hi")), buffer(candidate))).toBe(
      "refused",
    );
  });
});

describe("native merge materialization", () => {
  const actor = fromHex(ACTOR);

  test("reads an empty field as its kind's empty value", async () => {
    const engine = new FieldEngine();
    expect(await engine.materialize("text")).toBe("");
    expect(await engine.materialize("count")).toBe(0);
    expect(await engine.materialize("set")).toEqual([]);
    expect(await engine.materialize("doc")).toEqual({});
  });

  test("merges the text a field's groups add up to", async () => {
    const engine = new FieldEngine();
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

  /**
   * Two authors writing concurrently each stand on a clock the other replica never passes through
   * in its own delivery order. The context travels as leaves, so a group standing on `{B0}` alone
   * still resolves — and is placed at its true height — on a replica that applied `A0` first.
   */
  test("places a group whose author context this delivery order never reached", async () => {
    const engine = new FieldEngine();
    const alpha = fromHex("ffffffffffffffffffffffffffffffff");
    const beta = fromHex("00000000000000000000000000000009");
    engine.import(buffer(await frame(alpha, 0n, [textInsert(null, "a")])));
    engine.import(buffer(await frame(beta, 0n, [textInsert(null, "bc")])));
    engine.import(
      buffer(
        await frame(beta, 1n, [textInsert(scalarId(beta, 0n, 0, 0), "X")], 0n, [
          { actor: beta, counter: 0n, height: 1n },
        ]),
      ),
    );
    expect(await engine.materialize("text")).toBe("abXc");
  });

  test.each(["00000000000000000000000000000009", "ffffffffffffffffffffffffffffffff"])(
    "places a first remote edit at its authored position for actor %s",
    async (actorId) => {
      const engine = new FieldEngine();
      const editActor = fromHex(actorId);
      engine.import(buffer(await frame(SEED_ACTOR, 0n, [textInsert(null, "abc")])));
      engine.import(
        buffer(
          await frame(editActor, 0n, [textInsert(scalarId(SEED_ACTOR, 0n, 0, 0), "X")], 0n, [
            { actor: SEED_ACTOR, counter: 0n, height: 1n },
          ]),
        ),
      );
      expect(await engine.materialize("text")).toBe("aXbc");
    },
  );

  test("advances the causal clock once per newly imported group", async () => {
    const frames = await Promise.all(
      Array.from({ length: 128 }, (_, index) =>
        frame(actor, BigInt(index), [
          textInsert(index === 0 ? null : scalarId(actor, BigInt(index - 1), 0, 0), "x"),
        ]),
      ),
    );
    const advance = vi.spyOn(ContextClock.prototype, "advance");
    try {
      const checkpointEngine = new FieldEngine();
      checkpointEngine.import(buffer(checkpoint(...frames)));
      expect(advance).toHaveBeenCalledTimes(frames.length);

      advance.mockClear();
      const directEngine = new FieldEngine();
      for (const group of frames) directEngine.import(buffer(group));
      expect(advance).toHaveBeenCalledTimes(frames.length);
      expect(directEngine.materialize("text")).toBe("x".repeat(frames.length));
    } finally {
      advance.mockRestore();
    }
  });

  test("sums a count exactly and reads a set and a map", async () => {
    const counts = new FieldEngine();
    counts.import(buffer(await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 5n }])));
    counts.import(
      buffer(await frame(actor, 1n, [{ type: "countAdd", address: null, delta: -2n }])),
    );
    expect(await counts.materialize("count")).toBe(3);

    const sets = new FieldEngine();
    sets.import(
      buffer(
        await frame(actor, 0n, [
          { type: "setAdd", address: null, value: { kind: "string", value: "b" } },
          { type: "setAdd", address: null, value: { kind: "string", value: "a" } },
        ]),
      ),
    );
    expect(await sets.materialize("set")).toEqual(["a", "b"]);

    const maps = new FieldEngine();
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
    const engine = new FieldEngine();
    const only = buffer(await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 4n }]));
    engine.import(only);
    engine.import(only);
    expect(await engine.materialize("count")).toBe(4);
  });

  test("rejects a direct identity collision while keeping an identical replay", async () => {
    const engine = new FieldEngine();
    const original = buffer(
      await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 4n }]),
    );
    const collision = buffer(
      await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 8n }]),
    );
    engine.import(original);

    expect(() => engine.import(collision)).toThrow(/different bytes/);
    engine.import(original);
    expect(await engine.materialize("count")).toBe(4);
  });
});

describe("native merge checkpoints", () => {
  const actor = fromHex(ACTOR);

  test("carries the field's groups verbatim and reads back as the same field", async () => {
    const engine = new FieldEngine();
    engine.import(buffer(await frame(actor, 0n, [textInsert(null, "hi")])));
    engine.import(buffer(await frame(actor, 1n, [textInsert(scalarId(actor, 0n, 0, 1), "!")])));
    const snapshot = engine.snapshot(1024);
    expect(snapshot).not.toBeNull();

    const reopened = new FieldEngine();
    reopened.import(buffer(snapshot!));
    expect(await reopened.materialize("text")).toBe("hi!");
    // A checkpoint of the reopened field is the same bytes: it is the groups it folds, not a
    // second encoding that could disagree with them.
    expect(reopened.snapshot(1024)).toEqual(snapshot);
  });

  test("declines a checkpoint that would not fit its budget, and an empty field's", async () => {
    const engine = new FieldEngine();
    expect(engine.snapshot(1024)).toBeNull();
    engine.import(buffer(await frame(actor, 0n, [textInsert(null, "hi")])));
    expect(engine.snapshot(4)).toBeNull();
  });

  test("refuses a checkpoint whose framing runs past its end", () => {
    const engine = new FieldEngine();
    const truncated = new Uint8Array(6);
    new DataView(truncated.buffer).setUint32(0, 128, false);
    expect(() => engine.import(buffer(truncated))).toThrow(/checkpoint/);
  });

  test("rejects a checkpoint with a foreign wire epoch without retaining its prefix", async () => {
    const engine = new FieldEngine();
    const base = await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 1n }]);
    const next = await frame(actor, 1n, [{ type: "countAdd", address: null, delta: 2n }]);
    const foreign = await frame(
      fromHex(OTHER),
      0n,
      [{ type: "countAdd", address: null, delta: 4n }],
      1n,
    );
    engine.import(buffer(base));
    const before = engine.snapshot(1024);

    expect(() => engine.import(buffer(checkpoint(next, foreign)))).toThrow(/epoch/);
    expect(engine.snapshot(1024)).toEqual(before);
    expect(engine.materialize("count")).toBe(1);
  });

  test("rejects a checkpoint collision without retaining its prefix", async () => {
    const engine = new FieldEngine();
    const base = await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 1n }]);
    const next = await frame(actor, 1n, [{ type: "countAdd", address: null, delta: 2n }]);
    const collision = await frame(actor, 1n, [{ type: "countAdd", address: null, delta: 4n }]);
    engine.import(buffer(base));
    const before = engine.snapshot(1024);

    expect(() => engine.import(buffer(checkpoint(next, collision)))).toThrow(/different bytes/);
    expect(engine.snapshot(1024)).toEqual(before);
    expect(engine.materialize("count")).toBe(1);
  });

  test("keeps byte-identical checkpoint replay idempotent", async () => {
    const engine = new FieldEngine();
    const group = await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 4n }]);

    engine.import(buffer(checkpoint(group, group)));
    expect(engine.materialize("count")).toBe(4);
    expect(engine.snapshot(1024)).toEqual(checkpoint(group));
  });
});

// Recorded from MergeField::author in crates/storage/src/merge/state.rs; regenerating these
// through the TypeScript encoder would lose the independent compatibility check.
const CLIENT_FIRST =
  "0000004e0000000000000000000000000000000900000000000000000000000000000000fce744fc9b41217aaad9e290aaec98e08e8e8364a9a19316a6c9bcc2b9d8d81d00010a00000462617365";
const CLIENT_SECOND =
  "0000006e0000000000000000000000000000000900000000000000010000000000000000efc4ff6b8c6ec5c28a30e83f4d63b8f863d79ffafdde3253f02a1d7d26b3dc2900010a0000042d74776f0000000000000000000000000000000900000000000000000000000000000001";

/** The 32 root bytes sit after the 9-byte prelude, the 24-byte group id, and the 8-byte epoch. */
const CONTEXT_ROOT_AT = 4 + 24 + 8;

const withUnknownContextRoot = (bytes: Uint8Array): Uint8Array => {
  const out = bytes.slice();
  out.fill(0xff, CONTEXT_ROOT_AT, CONTEXT_ROOT_AT + 32);
  return out;
};

describe("native merge author-context admission", () => {
  const CLIENT_ACTOR = "00000000000000000000000000000009";
  const splice = (index: number, remove: number, insert: string) => ({
    op: "splice",
    index,
    delete: remove,
    insert,
  });

  test("the first edit stands on the empty clock and the next on the first", () => {
    const first = fromHex(CLIENT_FIRST).subarray(CONTEXT_ROOT_AT, CONTEXT_ROOT_AT + 32);
    const second = fromHex(CLIENT_SECOND).subarray(CONTEXT_ROOT_AT, CONTEXT_ROOT_AT + 32);
    expect(hex(first)).toBe(contextRoot(new Uint8Array(32), 0n, []).slice(3));
    expect(hex(second)).toBe(
      contextRoot(new Uint8Array(32), 0n, [
        { actor: fromHex(CLIENT_ACTOR), counter: 0n, height: 1n },
      ]).slice(3),
    );
  });

  test("admits the first edit a real client authors into an empty field", async () => {
    const engine = new FieldEngine();
    expect(
      await engine.verify(
        request("text", CLIENT_ACTOR, splice(0, 0, "base")),
        buffer(fromHex(CLIENT_FIRST)),
      ),
    ).toBe("admitted");
  });

  test("admits the second edit a real client authors against the field it already holds", async () => {
    const engine = new FieldEngine();
    engine.import(buffer(fromHex(CLIENT_FIRST)));
    expect(
      await engine.verify(
        request("text", CLIENT_ACTOR, splice(0, 0, "-two")),
        buffer(fromHex(CLIENT_SECOND)),
      ),
    ).toBe("admitted");
  });

  /**
   * The same two frames with an unrecognized root isolate what refuses them: everything else about
   * these bytes — actor, counter, epoch, operations — is what the intent authorises, so a run where
   * only the altered pair is admitted has found the author-context check and nothing else.
   */
  test("refuses a group whose author-context root this field has never held", async () => {
    const engine = new FieldEngine();
    expect(
      await engine.verify(
        request("text", CLIENT_ACTOR, splice(0, 0, "base")),
        buffer(withUnknownContextRoot(fromHex(CLIENT_FIRST))),
      ),
    ).toBe("refused");

    engine.import(buffer(fromHex(CLIENT_FIRST)));
    expect(
      await engine.verify(
        request("text", CLIENT_ACTOR, splice(0, 0, "-two")),
        buffer(withUnknownContextRoot(fromHex(CLIENT_SECOND))),
      ),
    ).toBe("refused");
  });

  /**
   * A root the field will reach later is not a root its author can have seen. Admitting one would
   * let a client claim a causal context it never held, which is the whole of what this gate stops.
   */
  test("refuses a root drawn from a state the field has not reached yet", async () => {
    const engine = new FieldEngine();
    const ahead = fromHex(CLIENT_FIRST).slice();
    ahead.set(
      fromHex(CLIENT_SECOND).subarray(CONTEXT_ROOT_AT, CONTEXT_ROOT_AT + 32),
      CONTEXT_ROOT_AT,
    );
    expect(
      await engine.verify(request("text", CLIENT_ACTOR, splice(0, 0, "base")), buffer(ahead)),
    ).toBe("refused");
  });
});

describe("native merge nested containers", () => {
  const actor = fromHex(ACTOR);

  const operationId = (counter: bigint, ordinal: number): Uint8Array => {
    const out = new Uint8Array(25);
    out.set(groupId(actor, counter));
    out[24] = ordinal;
    return out;
  };

  /**
   * The same bytes `crates/storage/src/merge/project.rs` reads through the Rust field.
   *
   * Spelled here rather than only encoded, because the two readers agreeing is the point: the
   * component reaches this value through `src/merge`, the runtime lane reaches it through the
   * Rust engine, and a fixture only one of them drives would miss the divergence class this
   * projection exists to close.
   */
  const NESTED_DOC_FRAME =
    "00000113aabbccddeeff0011223344556677889900000000000000000000000000000000fce744fc9b41217aaad9e290aaec98e08e8e8364a9a19316a6c9bcc2b9d8d81d00080003000500010500046d65746109010372656607aabbccddeeff00112233445566778899000000000000000000050004626f647907aabbccddeeff001122334455667788990000000000000000010501aabbccddeeff0011223344556677889900000000000000000005776f726473080207aabbccddeeff001122334455667788990000000000000000020301780a01aabbccddeeff00112233445566778899000000000000000001000568656c6c6f0201aabbccddeeff001122334455667788990000000000000000020107";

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
    expect(hex(await nested())).toBe(NESTED_DOC_FRAME);

    const engine = new FieldEngine();
    engine.import(buffer(await nested()));
    expect(engine.materialize("doc")).toEqual({
      body: "hello",
      meta: { ref: { words: [7, "x"] } },
    });
  });
});
