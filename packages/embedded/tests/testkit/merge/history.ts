import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";

import { Frame } from "../../../src/merge/frame";
import { unhex } from "../../../src/merge/identity";
import type { AuthoredOperation } from "../../../src/merge/operation";
import { nativeModule } from "../native";

/**
 * Drawn merge histories for the parity properties: steps drawn as a collection with one sort key
 * each, authored once in Rust by `testkitMergeAuthor` (the interpreter the Rust laws draw from),
 * and delivered in the drawn order.
 *
 * The lane pass is derandomized; `HEGEL_SOAK` (set by `tool parity --soak`) draws from
 * `HEGEL_SEED` with `HEGEL_CASES` cases and keeps failures in `HEGEL_DB`.
 */

export const KINDS = ["doc", "doc", "doc", "text", "count", "set"] as const;
export type Kind = (typeof KINDS)[number];

type Author = (kind: string, steps: string) => (string | null)[];

const SOAK = process.env["HEGEL_SOAK"] !== undefined;
const GROUPS = Number(process.env["HEGEL_GROUPS"] ?? 12);

const byte = () => gs.integers({ minValue: 0, maxValue: 255 });

export function settings(cases: number): Partial<hegel.Settings> {
  const seed = process.env["HEGEL_SEED"];
  const database = process.env["HEGEL_DB"];
  return {
    testCases: Number(process.env["HEGEL_CASES"] ?? (SOAK ? 10_000 : cases)),
    ...(SOAK
      ? { derandomize: false, ...(seed === undefined ? {} : { seed: Number(seed) }) }
      : { derandomize: true }),
    database:
      SOAK && database !== undefined ? hegel.Database.fromPath(database) : hegel.Database.disabled,
    suppressHealthCheck: Object.values(hegel.HealthCheck),
  };
}

/**
 * One field kind, or `only`, and a history of it: its frames in authored order, from exactly
 * `steps` steps.
 */
export function history(
  tc: hegel.TestCase,
  steps?: number,
  only?: Kind,
): { kind: Kind; frames: Uint8Array[] } {
  const { kind, frames } = authored(tc, steps, false, only);
  return { kind, frames: frames.map(({ frame }) => frame) };
}

/**
 * One field kind and a history of it: its frames in a drawn delivery order. `nested` also draws
 * groups that publish a container of a drawn kind and edit it in the same group.
 */
export function delivery(tc: hegel.TestCase, nested = false): { kind: Kind; frames: Uint8Array[] } {
  const { kind, frames } = authored(tc, undefined, nested);
  // One sort key per step: the shrinker deletes a group's key with it and drives every key to
  // zero, which is authored order.
  const keys = tc.draw(
    gs.arrays(gs.integers({ minValue: 0, maxValue: 2 ** 31 }), {
      minSize: frames.length,
      maxSize: frames.length,
    }),
  );
  return {
    kind,
    frames: frames
      .map((entry, index) => ({ ...entry, key: keys[index] ?? 0 }))
      .sort((left, right) => left.key - right.key || left.index - right.index)
      .map(({ frame }) => frame),
  };
}

/**
 * Three groups that close a tree cycle by concurrency alone: the first publishes a tree (value
 * 160) and places two nodes at its top, then two other authors who learned only it each move one
 * node under the other. Authoring refuses a cycle its author can see, so free draws reach a
 * concurrent one too rarely for the cycle law to be exercised.
 */
const CYCLE = [
  [
    0,
    0,
    [
      [0, 0, 0, 0, 160],
      [1, 0, 0, 0, 0],
      [1, 0, 0, 0, 8],
    ],
  ],
  [1, 0, [[1, 1, 2, 0, 0]]],
  [2, 0, [[1, 1, 1, 1, 0]]],
];

/**
 * A group's edits are drawn freely or as one publication retracted in its own group: a root-map
 * key assigned a tree (value 160) or a map (164) the group creates, then retracted, which free
 * draws reach too rarely for the retraction-coverage law to be exercised. A drawn history may open
 * with the concurrent tree cycle.
 */
function authored(
  tc: hegel.TestCase,
  size?: number,
  nested = false,
  only?: Kind,
): {
  kind: Kind;
  frames: { frame: Uint8Array; index: number }[];
} {
  const author = (nativeModule() as unknown as { testkitMergeAuthor?: Author }).testkitMergeAuthor;
  if (author === undefined) throw new Error("build the native artifact with testkit");
  const kind = only ?? tc.draw(gs.sampledFrom(KINDS));
  const opening = size === undefined && tc.draw(gs.booleans()) ? CYCLE : [];
  const drawn = tc.draw(
    gs.arrays(
      gs.tuples(
        byte(),
        byte(),
        gs.oneOf(
          gs.arrays(gs.tuples(byte(), byte(), byte(), byte(), byte()), { minSize: 1, maxSize: 3 }),
          gs.tuples(gs.sampledFrom([160, 164]), byte()).map(([value, key]) => [
            [0, 0, key, 0, value],
            [0, 1, key, 0, 0],
          ]),
          // A value byte from 160 publishes a container of kind `byte % 7`; target 1 is the
          // container the group created last.
          ...(nested
            ? [
                gs
                  .tuples(
                    gs.integers({ minValue: 160, maxValue: 166 }),
                    byte(),
                    gs.arrays(gs.tuples(byte(), byte(), byte(), byte()), {
                      minSize: 1,
                      maxSize: 3,
                    }),
                  )
                  .map(([value, key, edits]) => [
                    [0, 0, key, 0, value],
                    ...edits.map(([action, a, b, each]) => [1, action % 224, a, b, each % 160]),
                  ]),
              ]
            : []),
        ),
      ),
      { minSize: size ?? 1, maxSize: size ?? GROUPS },
    ),
  );
  const frames = author(kind, JSON.stringify([...opening, ...drawn])).flatMap((frame, index) =>
    frame === null ? [] : [{ frame: unhex(frame), index }],
  );
  return { kind, frames };
}

/**
 * What a replica or a hostile peer can send in place of the next authored group; `field` is the
 * same group authored for another field, which every path refuses as `foreignField`;
 * `unpublished` adds a container no operation publishes (`ownerNotUnique`), and `kind` an
 * operation whose container address names one of its group's operations that creates no container
 * (`referenceKindMismatch`).
 */
export const FORGERIES = [
  "none",
  "epoch",
  "counter",
  "actor",
  "context",
  "reference",
  "replay",
  "truncate",
  "field",
  "unpublished",
  "kind",
] as const;
export type Forgery = (typeof FORGERIES)[number];

/** An operation identity no group of any drawn history names. */
const ghost = (byte: number, length: number): Uint8Array => {
  const out = new Uint8Array(length).fill(0x33);
  out[length - 1] = byte;
  return out;
};

/** Every identity an operation names replaced by one no history holds. */
const dangling = (operation: AuthoredOperation, byte: number): AuthoredOperation => {
  const entries = Object.entries(operation).map(([key, value]) => {
    if (value instanceof Uint8Array && (value.length === 25 || value.length === 27)) {
      return [key, ghost(byte, value.length)];
    }
    if (Array.isArray(value) && value.every((each) => each instanceof Uint8Array)) {
      return [key, value.map((each: Uint8Array) => ghost(byte, each.length))];
    }
    if (key === "address" && value === null) return [key, ghost(byte, 25)];
    return [key, value];
  });
  return Object.fromEntries(entries) as AuthoredOperation;
};

/** `frame` as `forgery` spells it; `accepted` is what the field already holds. */
export function forge(
  frame: Uint8Array,
  accepted: readonly Uint8Array[],
  forgery: Forgery,
  byte: number,
): Uint8Array {
  const decoded = Frame.decode(frame);
  const header = {
    groupId: decoded.groupId,
    epoch: decoded.epoch,
    authorContextRoot: unhex(decoded.root),
    lineage: decoded.lineage,
    authorContext: decoded.context.leaves,
    requirements: decoded.requirements,
  };
  const groupId = (actor: Uint8Array, counter: bigint) => {
    const out = new Uint8Array(24);
    out.set(actor);
    new DataView(out.buffer).setBigUint64(16, counter, false);
    return out;
  };
  switch (forgery) {
    case "none":
      return frame;
    case "epoch":
      return new Frame(
        { ...header, epoch: decoded.epoch + 1n + BigInt(byte % 3) },
        decoded.operations,
      ).bytes;
    case "counter": {
      const counter = decoded.counter + BigInt((byte % 4) + 1) * (byte % 2 === 0 ? 1n : -1n);
      return new Frame(
        { ...header, groupId: groupId(decoded.actor, counter < 0n ? counter + 5n : counter) },
        decoded.operations,
      ).bytes;
    }
    case "actor":
      return new Frame(
        {
          ...header,
          groupId: groupId(new Uint8Array(16).fill(0x77 + (byte % 3)), decoded.counter),
        },
        decoded.operations,
      ).bytes;
    case "context":
      return new Frame(
        { ...header, authorContextRoot: new Uint8Array(32).fill(byte) },
        decoded.operations,
      ).bytes;
    case "reference":
      return new Frame(
        header,
        decoded.operations.map((operation, index) =>
          index === byte % decoded.operations.length ? dangling(operation, byte) : operation,
        ),
      ).bytes;
    case "field":
      // The same group authored for another field, delivered here before it reaches its own.
      return new Frame(
        { ...header, lineage: new Uint8Array(32).fill(0xf0 + (byte % 15) + 1) },
        decoded.operations,
      ).bytes;
    case "unpublished":
      return new Frame(header, [...decoded.operations, { type: "containerCreate", kind: byte % 7 }])
        .bytes;
    case "kind": {
      const ordinal = decoded.operations.findIndex(({ type }) => type !== "containerCreate");
      const address = new Uint8Array(25);
      address.set(decoded.groupId);
      address[24] = ordinal;
      return new Frame(header, [
        ...decoded.operations,
        { type: "countAdd", address, delta: BigInt(byte) },
      ]).bytes;
    }
    case "replay":
      return accepted[byte % accepted.length] ?? frame;
    case "truncate":
      // A push names the frame's actor and epoch beside it, so a cut keeps the prelude through the
      // epoch, or nothing at all; other short bytes are the decoders' fuzz targets.
      return byte % 8 === 0 ? new Uint8Array(0) : frame.slice(0, 36 + (byte % (frame.length - 36)));
  }
}
