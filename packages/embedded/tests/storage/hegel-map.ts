import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { appendFileSync } from "node:fs";
import { isDeepStrictEqual } from "node:util";
import { expect, test } from "vitest";

import { FieldEngine } from "../../src/component/merge/engine";
import { Clock } from "../../src/merge/clock";
import { Frame, ROOT } from "../../src/merge/frame";
import { hex, unhex } from "../../src/merge/identity";
import type { AuthoredOperation } from "../../src/merge/operation";
import { Refusal } from "../../src/merge/refusal";
import { nativeModule } from "../testkit/native";

/**
 * Hegel step 0: a doc field's root map, authored by two actors with arbitrary sync between them
 * and delivered in an arbitrary order, materializes to the same observation with the same
 * per-group verdict on the TypeScript component engine and the Rust engine.
 */

const EPOCH = 0n;
const ACTORS = [
  unhex("aabbccddeeff00112233445566778899"),
  unhex("99887766554433221100ffeeddccbbaa"),
];
const KEYS = ["a", "b", "c"];
const encoder = new TextEncoder();

const GROUPS = Number(process.env["HEGEL_GROUPS"] ?? 20);
const MIN_GROUPS = Number(process.env["HEGEL_MIN_GROUPS"] ?? 1);
const CASES = Number(process.env["HEGEL_CASES"] ?? 100);
const SEED = process.env["HEGEL_SEED"];
const DATABASE = process.env["HEGEL_DB"];
const AUTHOR = process.env["HEGEL_AUTHOR"] ?? "rust";

type Apply = (kind: string, epoch: string, frames: string[]) => string;
type AuthorMap = (steps: string) => string[];
type Result = { readonly observed: unknown; readonly verdicts: readonly string[] };

const groupId = (actor: Uint8Array, counter: bigint): Uint8Array => {
  const out = new Uint8Array(24);
  out.set(actor);
  new DataView(out.buffer).setBigUint64(16, counter, false);
  return out;
};

class Author {
  readonly clock = new Clock(EPOCH);
  readonly seen = new Set<number>();
  counter = 0n;

  constructor(readonly actor: Uint8Array) {}

  learn(index: number, frame: Frame): void {
    if (this.seen.has(index)) return;
    this.seen.add(index);
    if (this.clock.advance(frame.group, frame.root, frame.context) === undefined) {
      throw new Error("an author learned a group before its context");
    }
  }

  write(operation: AuthoredOperation): Frame {
    const frame = new Frame(
      {
        groupId: groupId(this.actor, this.counter),
        epoch: EPOCH,
        authorContextRoot: unhex(this.clock.root),
        authorContext: this.clock.context.leaves,
      },
      [operation],
    );
    this.counter += 1n;
    return frame;
  }
}

const buffer = (bytes: Uint8Array): ArrayBuffer => bytes.slice().buffer;

/** Bigints spelled as decimal strings, so both engines' JSON compares by value. */
const plain = (value: unknown): unknown =>
  JSON.parse(
    JSON.stringify(value, (_, each: unknown) => (typeof each === "bigint" ? `${each}` : each)),
  );

const typescript = (frames: readonly Frame[]): Result => {
  const engine = new FieldEngine(EPOCH);
  const refused = new Map<string, string>();
  for (const frame of frames) {
    try {
      engine.import(buffer(frame.bytes), "doc");
    } catch (error) {
      if (!(error instanceof Refusal)) throw error;
      refused.set(frame.group.id, error.code);
    }
  }
  const verdicts = frames.map(
    ({ group }) =>
      refused.get(group.id) ?? (engine.held(group.id)?.withheld === false ? "applied" : "withheld"),
  );
  return { observed: plain(engine.materialized("doc").table[ROOT]), verdicts };
};

const rust = (apply: Apply, frames: readonly Frame[]): Result => {
  const { observed, verdicts } = JSON.parse(
    apply(
      "doc",
      EPOCH.toString(),
      frames.map((frame) => hex(frame.bytes)),
    ),
  ) as { observed: Record<string, unknown>; verdicts: string[] };
  const root = plain(observed[ROOT]);
  return { observed: root, verdicts };
};

const authored = (
  steps: readonly { author: number; sync: boolean; retract: boolean; key: string; value: number }[],
): Frame[] => {
  const authors = ACTORS.map((actor) => new Author(actor));
  const frames: Frame[] = [];
  for (const step of steps) {
    const author = authors[step.author];
    const other = authors[1 - step.author];
    if (author === undefined || other === undefined) throw new Error("two authors");
    if (step.sync) {
      for (const index of [...other.seen].sort((left, right) => left - right)) {
        const frame = frames[index];
        if (frame !== undefined) author.learn(index, frame);
      }
    }
    const key = encoder.encode(step.key);
    const operation: AuthoredOperation = step.retract
      ? { type: "mapRetract", address: null, key }
      : {
          type: "mapAssign",
          address: null,
          key,
          value: { kind: "bigint", value: BigInt(step.value) },
        };
    const frame = author.write(operation);
    frames.push(frame);
    author.learn(frames.length - 1, frame);
  }
  return frames;
};

const timing = { draw: 0, author: 0, ts: 0, rust: 0, cases: 0 };
let sample = "";

test("map: TypeScript and Rust engines agree on any two-author history", () => {
  const native = nativeModule() as unknown as {
    testkitMergeApply?: Apply;
    testkitMergeAuthorMap?: AuthorMap;
  };
  const apply = native.testkitMergeApply;
  if (apply === undefined || native.testkitMergeAuthorMap === undefined) {
    throw new Error("build the native artifact with testkit");
  }
  const started = performance.now();
  try {
    hegel.test(
      (tc) => {
        timing.cases += 1;
        let at = performance.now();
        const steps = tc
          .draw(
            gs.arrays(
              gs.tuples(
                gs.integers({ minValue: 0, maxValue: 1 }),
                gs.booleans(),
                gs.booleans(),
                gs.sampledFrom(KEYS),
                gs.integers({ minValue: 0, maxValue: 3 }),
              ),
              { minSize: MIN_GROUPS, maxSize: GROUPS },
            ),
          )
          .map(([author, sync, retract, key, value]) => ({ author, sync, retract, key, value }));
        // One sort key per group: the shrinker deletes a group's key with it and drives every key
        // to zero, which is authored order.
        const keys = tc.draw(
          gs.arrays(gs.integers({ minValue: 0, maxValue: 2 ** 31 }), {
            minSize: steps.length,
            maxSize: steps.length,
          }),
        );
        const order = steps
          .map((_, index) => index)
          .sort((left, right) => (keys[left] ?? 0) - (keys[right] ?? 0) || left - right);
        timing.draw += performance.now() - at;

        at = performance.now();
        const frames =
          AUTHOR === "rust"
            ? (native.testkitMergeAuthorMap ?? (() => []))(
                JSON.stringify(
                  steps.map(({ author, sync, retract, key, value }) => [
                    author,
                    sync,
                    retract,
                    key,
                    value,
                  ]),
                ),
              ).map((frame) => Frame.decode(unhex(frame)))
            : authored(steps);
        const delivered = order.flatMap((index) => frames[index] ?? []);
        timing.author += performance.now() - at;

        at = performance.now();
        const left = typescript(delivered);
        timing.ts += performance.now() - at;
        at = performance.now();
        const right = rust(apply, delivered);
        timing.rust += performance.now() - at;
        if (JSON.stringify(right).length > sample.length) sample = JSON.stringify(right);
        if (!isDeepStrictEqual(left, right)) {
          throw new Error(
            `engines diverge\nts:   ${JSON.stringify(left)}\nrust: ${JSON.stringify(right)}`,
          );
        }
      },
      {
        testCases: CASES,
        ...(SEED === undefined ? {} : { seed: Number(SEED), derandomize: false }),
        database:
          DATABASE === undefined ? hegel.Database.disabled : hegel.Database.fromPath(DATABASE),
        suppressHealthCheck: Object.values(hegel.HealthCheck),
      },
    );
  } finally {
    appendFileSync(
      "/tmp/hegel-cases.log",
      `cases=${timing.cases} ms=${(performance.now() - started).toFixed(0)}\n`,
    );
  }
  const total = performance.now() - started;
  const hegelOverhead = total - timing.author - timing.ts - timing.rust - timing.draw;
  appendFileSync(
    process.env["HEGEL_LOG"] ?? "/tmp/hegel-ts.log",
    `HEGEL groups<=${GROUPS} cases=${timing.cases} total=${total.toFixed(0)}ms ` +
      `rate=${((timing.cases / total) * 1000).toFixed(1)}/s draw=${timing.draw.toFixed(0)} ` +
      `author=${timing.author.toFixed(0)} ts=${timing.ts.toFixed(0)} rust=${timing.rust.toFixed(0)} ` +
      `runner=${hegelOverhead.toFixed(0)} sample=${sample}\n`,
  );
  expect(timing.cases).toBeGreaterThan(0);
}, 600_000);
