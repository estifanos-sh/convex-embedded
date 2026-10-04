import { describe, expect, test, vi } from "vitest";

import { FieldEngine, type Request } from "../../src/component/merge/engine";
import { knownOf } from "../../src/component/merge/history";
import { Clock, Context } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { ClockTrie, type ContextLeaf as ClockEntry } from "../../src/merge/clock";
import type { AuthoredOperation } from "../../src/merge/operation";
import { SEED_ACTOR, compareBytes, hex, unhex } from "../../src/merge/identity";

/**
 * The reserved seed actor, spelled here rather than imported.
 *
 * A test that took the constant from the module under test would agree with it however it changed;
 * these bytes are the ones `crates/storage/src/merge/state.rs` writes.
 */
const SEED = unhex(SEED_ACTOR);
const ACTOR = "aabbccddeeff00112233445566778899";
const OTHER = "99887766554433221100ffeeddccbbaa";

const encoder = new TextEncoder();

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
  unhex(ClockTrie.of(context).root(new Uint8Array(32), epoch).slice(3));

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
  return new Frame(
    {
      groupId: groupId(actor, counter),
      epoch,
      authorContextRoot: authorContextRoot(epoch, leaves),
      authorContext: leaves,
    },
    [...operations],
  ).bytes;
};

const scalarId = (
  actor: Uint8Array,
  counter: bigint,
  ordinal: number,
  offset: number,
): Uint8Array => {
  const out = new Uint8Array(28);
  out.set(groupId(actor, counter));
  new DataView(out.buffer).setUint16(24, ordinal);
  new DataView(out.buffer).setUint16(26, offset);
  return out;
};

const request = (
  kind: "text" | "count" | "set" | "doc",
  actorId: string,
  intent: Record<string, unknown>,
): Request => ({ kind, actorId, intent });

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

describe("native merge verification", () => {
  test("refuses bytes that are not a canonical frame", async () => {
    const engine = new FieldEngine(0n);
    const seed = await frame(SEED, 0n, [textInsert(null, "abc")]);
    const intent = request("text", "73656564000000000000000000000001", {
      op: "initialize",
      value: "abc",
    });
    expect(await engine.verify(intent, buffer(seed.slice(0, 40)))).toBe("refused");
  });

  test("admits a seeded initialization only against an empty causal base", async () => {
    const engine = new FieldEngine(0n);
    const seed = await frame(SEED, 0n, [textInsert(null, "abc")]);
    const intent = request("text", "73656564000000000000000000000001", {
      op: "initialize",
      value: "abc",
    });
    expect(await engine.verify(intent, buffer(seed))).toBe("admitted");

    engine.import(buffer(await frame(unhex(ACTOR), 0n, [textInsert(null, "hi")])));
    expect(await engine.verify(intent, buffer(seed))).toBe("refused");
  });

  test("admits a structural update on its own laws and holds nothing until it is appended", async () => {
    const engine = new FieldEngine(0n);
    const candidate = Frame.decode(
      await frame(unhex(ACTOR), 0n, [
        { type: "mapAssign", address: null, key: encoder.encode("a"), value: { kind: "null" } },
      ]),
    );
    expect(engine.admit("doc", [candidate])).toEqual({
      placed: [
        {
          groupId: candidate.group.id,
          height: 1n,
          known: knownOf(candidate),
          root: candidate.root,
          context: expect.any(Context),
        },
      ],
    });
    expect(engine.snapshot()).toBeNull();
  });

  /**
   * The pipelined suffix of a held-back push: the group's leaves name its author's own earlier
   * group, which this field has not been given. Refusing it would retire work the author still
   * holds; the verdict is to wait for the prefix, which the deployment spells as a rebase.
   */
  test("defers a structural update standing on a group this field has not held", async () => {
    const candidate = Frame.decode(
      await frame(unhex(ACTOR), 4n, [
        { type: "mapAssign", address: null, key: encoder.encode("a"), value: { kind: "null" } },
      ]),
    );
    expect(new FieldEngine(0n).admit("doc", [candidate])).toEqual({ deferred: true });
  });

  test("admits a structural update for each declared non-document root", async () => {
    const cases: Array<["text" | "count" | "set", AuthoredOperation]> = [
      ["text", textInsert(null, "native root")],
      ["count", { type: "countAdd", address: null, delta: 3n }],
      ["set", { type: "setAdd", address: null, value: { kind: "string", value: "native" } }],
    ];
    for (const [kind, operation] of cases) {
      const candidate = Frame.decode(await frame(unhex(ACTOR), 0n, [operation]));
      expect(new FieldEngine(0n).admit(kind, [candidate])).toHaveProperty("placed");
    }
  });

  test("refuses a structural doc update whose root is text without changing the field", async () => {
    const engine = new FieldEngine(0n);
    const candidate = Frame.decode(await frame(unhex(ACTOR), 0n, [textInsert(null, "wrong root")]));
    expect(engine.admit("doc", [candidate])).toEqual({ refused: "containerKindMismatch" });
    expect(engine.snapshot()).toBeNull();
  });

  test("refuses a forged structural identity collision and admits an identical replay", async () => {
    const engine = new FieldEngine(0n);
    const actor = unhex(ACTOR);
    const first = Frame.decode(
      await frame(actor, 0n, [
        { type: "mapAssign", address: null, key: encoder.encode("a"), value: { kind: "null" } },
      ]),
    );
    const collision = Frame.decode(
      await frame(actor, 0n, [
        { type: "mapAssign", address: null, key: encoder.encode("b"), value: { kind: "null" } },
      ]),
    );
    expect(engine.admit("doc", [first, collision])).toEqual({ refused: "duplicateIdentity" });
    expect(engine.admit("doc", [first, first])).toEqual({
      placed: [
        {
          groupId: first.group.id,
          height: 1n,
          known: knownOf(first),
          root: first.root,
          context: expect.any(Context),
        },
      ],
    });
    expect(engine.snapshot()).toBeNull();
  });

  test("refuses an initialization whose seed the field's kind cannot carry, rather than raising", async () => {
    const engine = new FieldEngine(0n);
    const candidate = await frame(SEED, 0n, [textInsert(null, "hi")]);
    expect(
      await engine.verify(
        request("doc", SEED_ACTOR, { op: "initialize", value: "not an object" }),
        buffer(candidate),
      ),
    ).toBe("refused");
  });

  test("refuses a group authored into another epoch", async () => {
    const candidate = Frame.decode(await frame(unhex(ACTOR), 0n, [textInsert(null, "hi")], 3n));
    expect(new FieldEngine(0n).admit("text", [candidate])).toEqual({ refused: "foreignEpoch" });
  });
});

describe("native merge materialization", () => {
  const actor = unhex(ACTOR);

  test("reads an empty field as its kind's empty value", async () => {
    const engine = new FieldEngine(0n);
    expect(await engine.materialize("text")).toBe("");
    expect(await engine.materialize("count")).toBe(0);
    expect(await engine.materialize("set")).toEqual([]);
    expect(await engine.materialize("doc")).toEqual({});
  });

  test("merges the text a field's groups add up to", async () => {
    const engine = new FieldEngine(0n);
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
    const engine = new FieldEngine(0n);
    const alpha = unhex("ffffffffffffffffffffffffffffffff");
    const beta = unhex("00000000000000000000000000000009");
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
      const engine = new FieldEngine(0n);
      const editActor = unhex(actorId);
      engine.import(buffer(await frame(SEED, 0n, [textInsert(null, "abc")])));
      engine.import(
        buffer(
          await frame(editActor, 0n, [textInsert(scalarId(SEED, 0n, 0, 0), "X")], 0n, [
            { actor: SEED, counter: 0n, height: 1n },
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
    const advance = vi.spyOn(Clock.prototype, "advance");
    try {
      const checkpointEngine = new FieldEngine(0n);
      checkpointEngine.import(buffer(checkpoint(...frames)));
      expect(advance).toHaveBeenCalledTimes(frames.length);

      advance.mockClear();
      const directEngine = new FieldEngine(0n);
      for (const group of frames) directEngine.import(buffer(group));
      expect(advance).toHaveBeenCalledTimes(frames.length);
      expect(directEngine.materialize("text")).toBe("x".repeat(frames.length));
    } finally {
      advance.mockRestore();
    }
  });

  test("sums a count exactly and reads a set and a map", async () => {
    const counts = new FieldEngine(0n);
    counts.import(buffer(await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 5n }])));
    counts.import(
      buffer(await frame(actor, 1n, [{ type: "countAdd", address: null, delta: -2n }])),
    );
    expect(await counts.materialize("count")).toBe(3);

    const sets = new FieldEngine(0n);
    sets.import(
      buffer(
        await frame(actor, 0n, [
          { type: "setAdd", address: null, value: { kind: "string", value: "b" } },
          { type: "setAdd", address: null, value: { kind: "string", value: "a" } },
        ]),
      ),
    );
    expect(await sets.materialize("set")).toEqual(["a", "b"]);

    const maps = new FieldEngine(0n);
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

  test("rejects a direct identity collision while keeping an identical replay", async () => {
    const engine = new FieldEngine(0n);
    const original = buffer(
      await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 4n }]),
    );
    const collision = buffer(
      await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 8n }]),
    );
    engine.import(original);

    expect(() => engine.import(collision)).toThrow(/duplicateIdentity/);
    engine.import(original);
    expect(await engine.materialize("count")).toBe(4);
  });
});

describe("native merge checkpoints", () => {
  const actor = unhex(ACTOR);

  test("carries the field's groups verbatim and reads back as the same field", async () => {
    const engine = new FieldEngine(0n);
    engine.import(buffer(await frame(actor, 0n, [textInsert(null, "hi")])));
    engine.import(buffer(await frame(actor, 1n, [textInsert(scalarId(actor, 0n, 0, 1), "!")])));
    const snapshot = engine.snapshot();
    expect(snapshot).not.toBeNull();

    const reopened = new FieldEngine(0n);
    reopened.import(buffer(snapshot!));
    expect(await reopened.materialize("text")).toBe("hi!");
    // A checkpoint of the reopened field is the same bytes: it is the groups it folds, not a
    // second encoding that could disagree with them.
    expect(reopened.snapshot()).toEqual(snapshot);
  });

  test("refuses a checkpoint whose framing runs past its end", () => {
    const engine = new FieldEngine(0n);
    const truncated = new Uint8Array(6);
    new DataView(truncated.buffer).setUint32(0, 128, false);
    expect(() => engine.import(buffer(truncated))).toThrow(
      expect.objectContaining({ code: "truncated" }),
    );
  });

  test("rejects a checkpoint with a foreign wire epoch without retaining its prefix", async () => {
    const engine = new FieldEngine(0n);
    const base = await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 1n }]);
    const next = await frame(actor, 1n, [{ type: "countAdd", address: null, delta: 2n }]);
    const foreign = await frame(
      unhex(OTHER),
      0n,
      [{ type: "countAdd", address: null, delta: 4n }],
      1n,
    );
    engine.import(buffer(base));
    const before = engine.snapshot();

    expect(() => engine.import(buffer(checkpoint(next, foreign)))).toThrow(/foreignEpoch/);
    expect(engine.snapshot()).toEqual(before);
    expect(engine.materialize("count")).toBe(1);
  });

  test("rejects a checkpoint collision without retaining its prefix", async () => {
    const engine = new FieldEngine(0n);
    const base = await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 1n }]);
    const next = await frame(actor, 1n, [{ type: "countAdd", address: null, delta: 2n }]);
    const collision = await frame(actor, 1n, [{ type: "countAdd", address: null, delta: 4n }]);
    engine.import(buffer(base));
    const before = engine.snapshot();

    expect(() => engine.import(buffer(checkpoint(next, collision)))).toThrow(/duplicateIdentity/);
    expect(engine.snapshot()).toEqual(before);
    expect(engine.materialize("count")).toBe(1);
  });

  test("keeps byte-identical checkpoint replay idempotent", async () => {
    const engine = new FieldEngine(0n);
    const group = await frame(actor, 0n, [{ type: "countAdd", address: null, delta: 4n }]);

    engine.import(buffer(checkpoint(group, group)));
    expect(engine.materialize("count")).toBe(4);
    expect(engine.snapshot()).toEqual(checkpoint(group));
  });
});

// Recorded from MergeField::author in crates/storage/src/merge/state.rs; regenerating these
// through the TypeScript encoder would lose the independent compatibility check.
const CLIENT_FIRST =
  "00000070000000000000000000000000000000090000000000000000000000000000000081f09adef995908b160a9d707f944cc9b185b201fca1404b733ba3e003e0e9ff000000000000000000000000000000000000000000000000000000000000000000010a000004626173650000";
const CLIENT_SECOND =
  "000000880000000000000000000000000000000900000000000000010000000000000000c1640d375bdc6acecfe984b52eabf8afcf9fa372273e4c763409eb746317082f000000000000000000000000000000000000000000000000000000000000000000010a0000042d74776f0100000000000000000000000000000009000000000000000000";

/** The 32 root bytes sit after the 9-byte prelude, the 24-byte group id, and the 8-byte epoch. */
const CONTEXT_ROOT_AT = 4 + 24 + 8;

const withUnknownContextRoot = (bytes: Uint8Array): Uint8Array => {
  const out = bytes.slice();
  out.fill(0xff, CONTEXT_ROOT_AT, CONTEXT_ROOT_AT + 32);
  return out;
};

describe("native merge author-context admission", () => {
  const CLIENT_ACTOR = "00000000000000000000000000000009";
  test("the first edit stands on the empty clock and the next on the first", () => {
    const first = unhex(CLIENT_FIRST).subarray(CONTEXT_ROOT_AT, CONTEXT_ROOT_AT + 32);
    const second = unhex(CLIENT_SECOND).subarray(CONTEXT_ROOT_AT, CONTEXT_ROOT_AT + 32);
    expect(hex(first)).toBe(ClockTrie.EMPTY.root(new Uint8Array(32), 0n).slice(3));
    expect(hex(second)).toBe(
      ClockTrie.of([{ actor: unhex(CLIENT_ACTOR), counter: 0n, height: 1n }])
        .root(new Uint8Array(32), 0n)
        .slice(3),
    );
  });

  const admit = (engine: FieldEngine, bytes: Uint8Array) =>
    engine.admit("text", [Frame.decode(bytes)]);

  test("admits the first edit a real client authors into an empty field", () => {
    expect(admit(new FieldEngine(0n), unhex(CLIENT_FIRST))).toHaveProperty("placed");
  });

  test("admits the second edit a real client authors against the field it already holds", () => {
    const engine = new FieldEngine(0n);
    engine.import(buffer(unhex(CLIENT_FIRST)));
    expect(admit(engine, unhex(CLIENT_SECOND))).toHaveProperty("placed");
  });

  /**
   * The same two frames with an unrecognized root isolate what refuses them: everything else about
   * these bytes — actor, counter, epoch, operations — is what the client authored, so a run where
   * only the altered pair is refused has found the author-context check and nothing else.
   */
  test("refuses a group whose author-context root this field has never held", () => {
    const engine = new FieldEngine(0n);
    expect(admit(engine, withUnknownContextRoot(unhex(CLIENT_FIRST)))).toEqual({
      refused: "contextMismatch",
    });
    engine.import(buffer(unhex(CLIENT_FIRST)));
    expect(admit(engine, withUnknownContextRoot(unhex(CLIENT_SECOND)))).toEqual({
      refused: "contextMismatch",
    });
  });

  /**
   * A root the field will reach later is not a root its author can have seen. Admitting one would
   * let a client claim a causal context it never held, which is the whole of what this gate stops.
   */
  test("refuses a root drawn from a state the field has not reached yet", () => {
    const ahead = unhex(CLIENT_FIRST).slice();
    ahead.set(
      unhex(CLIENT_SECOND).subarray(CONTEXT_ROOT_AT, CONTEXT_ROOT_AT + 32),
      CONTEXT_ROOT_AT,
    );
    expect(admit(new FieldEngine(0n), ahead)).toEqual({ refused: "contextMismatch" });
  });
});

describe("native merge nested containers", () => {
  const actor = unhex(ACTOR);

  const operationId = (counter: bigint, ordinal: number): Uint8Array => {
    const out = new Uint8Array(26);
    out.set(groupId(actor, counter));
    new DataView(out.buffer).setUint16(24, ordinal);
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
    "0000013baabbccddeeff001122334455667788990000000000000000000000000000000081f09adef995908b160a9d707f944cc9b185b201fca1404b733ba3e003e0e9ff000000000000000000000000000000000000000000000000000000000000000000080003000500010500046d65746109010372656607aabbccddeeff0011223344556677889900000000000000000000050004626f647907aabbccddeeff00112233445566778899000000000000000000010501aabbccddeeff001122334455667788990000000000000000000005776f726473080207aabbccddeeff00112233445566778899000000000000000000020301780a01aabbccddeeff0011223344556677889900000000000000000001000568656c6c6f0201aabbccddeeff001122334455667788990000000000000000000201070000";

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

    const engine = new FieldEngine(0n);
    engine.import(buffer(await nested()));
    expect(engine.materialize("doc")).toEqual({
      body: "hello",
      meta: { ref: { words: [7, "x"] } },
    });
  });
});
