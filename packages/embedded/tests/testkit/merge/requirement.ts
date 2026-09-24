import { FieldEngine, type MergeKind } from "../../../src/component/merge/engine";
import { ClockTrie, type ContextLeaf } from "../../../src/merge/clock";
import { Frame } from "../../../src/merge/frame";
import { compareBytes, concat, unhex } from "../../../src/merge/identity";
import type { AuthoredOperation } from "../../../src/merge/operation";
import { Refusal } from "../../../src/merge/refusal";
import type { Requirement } from "../../../src/merge/requirement";
import { readMergeFixture } from "./fixture";

export const ACTOR = unhex("aabbccddeeff00112233445566778899");
export const OTHER = unhex("99887766554433221100ffeeddccbbaa");
export const THIRD = unhex("11223344556677889900aabbccddeeff");
export const LOW = unhex("01010101010101010101010101010101");
export const HIGH = unhex("fefefefefefefefefefefefefefefefe");

export const groupId = (actor: Uint8Array, counter: bigint): Uint8Array => {
  const out = new Uint8Array(24);
  out.set(actor);
  new DataView(out.buffer).setBigUint64(16, counter, false);
  return out;
};

export const operationId = (actor: Uint8Array, counter: bigint, ordinal: number): Uint8Array =>
  concat(groupId(actor, counter), Uint8Array.of(ordinal));

/** One group at epoch zero, committing to the clock `seen` digests. */
export const frame = (
  actor: Uint8Array,
  counter: bigint,
  seen: readonly ContextLeaf[],
  operations: readonly AuthoredOperation[],
  requirements: readonly Requirement[] = [],
): Frame => {
  const leaves = seen.toSorted((left, right) => compareBytes(left.actor, right.actor));
  return new Frame(
    {
      groupId: groupId(actor, counter),
      epoch: 0n,
      authorContextRoot: unhex(ClockTrie.of(leaves).root(new Uint8Array(32), 0n).slice(3)),
      authorContext: leaves,
      requirements,
    },
    operations,
  );
};

/** An engine holding `frames` as durable history: placed, never judged again. */
export const engineOf = (...frames: readonly Frame[]): FieldEngine => {
  const engine = new FieldEngine(0n);
  for (const each of frames) engine.replay(each.bytes.slice().buffer);
  return engine;
};

/** Whether admission places every frame of one update on `engine`. */
export const holds = (engine: FieldEngine, kind: MergeKind, frames: readonly Frame[]): boolean =>
  "placed" in engine.admit(kind, frames);

/** The refusal code a read throws, or `undefined` when it does not throw. */
export const refusal = (read: () => unknown): string | undefined => {
  try {
    read();
    return undefined;
  } catch (error) {
    return error instanceof Refusal ? error.code : String(error);
  }
};

export interface OracleCase {
  readonly name: string;
  readonly frameHex: string;
  readonly expected:
    | { readonly status: "valid"; readonly contributions: number }
    | { readonly status: "invalid"; readonly error: string };
}

/** Every requirement codec case, one selector kind per corpus file. */
export const oracle = (): readonly OracleCase[] =>
  [
    "requirement.json",
    "requirement-set.json",
    "requirement-tree.json",
    "requirement-sequence.json",
    "requirement-range.json",
  ].flatMap((name) => readMergeFixture<{ cases: OracleCase[] }>(`production-codec/${name}`).cases);

/** One group nesting `levels` maps below the doc root: the root is level 1, so it reaches `levels + 1`. */
export const ladder = (levels: number, counter = 0n): Frame => {
  const operations: AuthoredOperation[] = [];
  for (let level = 0; level < levels; level += 1) {
    const created = operationId(ACTOR, counter, operations.length);
    const owner = level === 0 ? null : operationId(ACTOR, counter, operations.length - 2);
    operations.push({ type: "containerCreate", kind: 3 });
    operations.push({
      type: "mapAssign",
      address: owner,
      key: new TextEncoder().encode("n"),
      value: { kind: "container", operationId: created },
    });
  }
  return frame(ACTOR, counter, [], operations);
};
