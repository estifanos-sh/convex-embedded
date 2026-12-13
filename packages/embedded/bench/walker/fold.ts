/**
 * The TypeScript half of the fold's parity (`bench/merge/src/merge/fold.rs replay` is the Rust
 * half): `replay` runs each trace's events (apply, hold, replace, author, settle, remove, value) through
 * the TypeScript fold and prints the same line per event, then each fold's items, shape and work.
 */
import { readFileSync } from "node:fs";

import { Domain } from "../../src/lib/domain";
import { Hasher, Hex } from "../../src/lib/digest";
import { EmbeddedError, EmbeddedInvariantError } from "../../src/lib/error";
import { Writer } from "../../src/sequence/writer";
import { decodeEdits } from "../../src/sequence/op";
import type { Kind } from "../../src/sequence/schema";
import { Values } from "../../src/sequence/values";
import { Fold } from "../../src/sequence/fold/field";
import { type Op, Row, opAnchor, opsBytes } from "../../src/sequence/fold/row";
import { Frontier } from "../../src/sequence/fold/frontier";
import type { Id } from "../../src/sequence/id";
import type { Writer as WriterId } from "../../src/sequence/writer";
import type { Path } from "../../src/sequence/op";
import { findSeat } from "../../src/component/sequenced/seat";

/** The schemas the harness drives, by name, as `bench/merge/src/merge/fold.rs` names them. */
function named(name: string): Kind | undefined {
  const rich: Kind = { kind: "rich" };
  switch (name) {
    case "text":
      return { kind: "text" };
    case "rich":
      return rich;
    case "list":
      return { kind: "list", item: { kind: "map", fields: [["n", { kind: "count" }]] } };
    case "tree":
    case "cycle":
      return { kind: "tree", item: { kind: "map", fields: [] } };
    case "map":
      return {
        kind: "map",
        fields: [
          ["tags", { kind: "set" }],
          ["score", { kind: "count" }],
        ],
      };
    case "set":
      return { kind: "set" };
    case "count":
      return { kind: "count" };
    case "cell":
      return { kind: "cell" };
    case "doc":
      return {
        kind: "map",
        fields: [
          ["title", rich],
          ["blocks", { kind: "tree", item: { kind: "map", fields: [["content", rich]] } }],
        ],
      };
    case "ids":
      return { kind: "list", item: { kind: "value" } };
    case "optional":
      return { kind: "map", fields: [["cell", { kind: "cell" }]] };
    default:
      return undefined;
  }
}

/** The first eight bytes of `bytes`' digest, in hex: what a line names a value by. */
function short(bytes: Uint8Array): string {
  return Hex.encode(new Hasher(Domain.FILE).fixed(bytes).finish().subarray(0, 8));
}

type Event = readonly [string, number, ...unknown[]];

interface Trace {
  readonly folds: number;
  readonly kinds?: readonly string[];
  readonly writers: readonly string[];
  readonly rows: readonly string[];
  readonly events: readonly Event[];
}

const SCHEMA: Kind = {
  kind: "map",
  fields: [
    ["body", { kind: "rich" }],
    ["ids", { kind: "list", item: { kind: "value" } }],
    ["items", { kind: "list", item: { kind: "map", fields: [["n", { kind: "count" }]] } }],
    ["likes", { kind: "count" }],
    [
      "meta",
      {
        kind: "map",
        fields: [
          ["c", { kind: "cell" }],
          ["n", { kind: "count" }],
        ],
      },
    ],
    ["nodes", { kind: "tree", item: { kind: "map", fields: [] } }],
    ["state", { kind: "cell" }],
    ["tags", { kind: "set" }],
  ],
};

const bytes = (text: unknown): Uint8Array =>
  (typeof text === "string" ? Hex.decode(text) : undefined) ?? new Uint8Array();

const invariant = (message: string): never => {
  throw new EmbeddedInvariantError(message);
};

const number = (value: unknown): number => (typeof value === "number" ? value : -1);

/** Whether `run` ends without a typed refusal. */
const done = (run: () => void): string => {
  try {
    run();
    return "ok";
  } catch (error) {
    if (error instanceof EmbeddedError) return "refused";
    throw error;
  }
};

interface Seated {
  readonly path: Path;
  readonly parent: Id | undefined;
  readonly first: Id;
  readonly seat: number;
  readonly between: boolean;
}

const [CORRECTED, RENDERED] = [9, 10];

type Queue = [WriterId, [number, boolean][]][];

/** Where `seat` puts each placement of `row` in `fold`, and whether that is between its origins. */
const seatings = (fold: Fold, row: Row): Seated[] =>
  row.ops.flatMap((op: Op): Seated[] => {
    const form = op.form;
    if (form.kind !== "insert" && form.kind !== "place" && form.kind !== "move") return [];
    const parent = form.kind === "insert" ? undefined : form.parent;
    const first = form.kind === "move" ? form.key : form.first;
    const walk = fold.walk(op.path, parent);
    const at = (id: Id): number => walk.findIndex((placed) => placed.id.equals(id));
    const left = form.left === undefined ? -1 : at(form.left);
    const right = form.right === undefined ? walk.length : at(form.right);
    const known =
      (form.left === undefined || left >= 0) && (form.right === undefined || right >= 0);
    const start = left + 1;
    if (!known || start > right)
      return [{ path: op.path, parent, first, seat: -1, between: false }];
    const seat =
      start +
      findSeat(
        walk.slice(start, right),
        opAnchor(form.side, form.left, form.right),
        form.side,
        first,
      );
    return [{ path: op.path, parent, first, seat, between: true }];
  });

/** Folds `row` in by `run` and says how many of its placements landed where `seat` says. */
const landed = (fold: Fold, row: Row, run: () => void): string => {
  const placements = seatings(fold, row);
  const folded = done(run);
  if (folded !== "ok" || placements.length === 0) return folded;
  const seated = placements.filter(
    (seating) =>
      seating.between &&
      fold
        .walk(seating.path, seating.parent)
        .findIndex((placed) => placed.id.equals(seating.first)) === seating.seat,
  ).length;
  return `ok seated=${seated}/${placements.length}`;
};

/** Applies each writer's first waiting row while it is ready, or spends a refused one's counter. */
const drain = (fold: Fold, waiting: Queue, rows: readonly Row[]): readonly [number, number] => {
  let [count, errors] = [0, 0];
  for (let progress = true; progress;) {
    progress = false;
    for (const [, queue] of waiting) {
      for (let next = queue[0]; next !== undefined; next = queue[0]) {
        const [at, applied] = next;
        const row = rows[at] ?? invariant(`a trace's row ${at}`);
        if (!applied) fold.spend(row.writer, row.counter);
        else if (!fold.ready(row)) break;
        else if (done(() => fold.apply(row)) !== "ok") errors += 1;
        queue.shift();
        count += 1;
        progress = true;
      }
    }
  }
  return [count, errors];
};

export class FoldReplay {
  static run(paths: readonly string[]): void {
    for (const path of paths)
      for (const line of FoldReplay.#replay(path)) process.stdout.write(`${path} ${line}\n`);
  }

  static #replay(path: string): string[] {
    const trace = JSON.parse(readFileSync(path, "utf8")) as Trace;
    const writers = trace.writers.map((text) => new Writer(bytes(text)));
    const rows = trace.rows.map((text) => Row.decode(bytes(text)));
    const kinds = Array.from({ length: trace.folds }, (_, at) =>
      trace.kinds === undefined
        ? SCHEMA
        : (named(trace.kinds[at] ?? "") ?? invariant(`a trace's kind ${at}`)),
    );
    const folds = kinds.map((kind) => new Fold(kind, Fold.TOP));
    const writer = (at: unknown): Writer =>
      writers[number(at)] ?? new Writer(new Uint8Array(writers[0]?.bytes.length ?? 0));
    const frontier = (held: unknown): Frontier | undefined =>
      Array.isArray(held)
        ? new Frontier(
            held.map((entry: unknown) =>
              Array.isArray(entry)
                ? ([writer(entry[0]), number(entry[1])] as const)
                : ([writer(-1), 0] as const),
            ),
          )
        : undefined;
    const lines: string[] = [];
    const waiting: Queue[] = folds.map(() => []);
    for (const event of trace.events) {
      const [name, at] = event;
      const fold = folds[at];
      const row = rows[number(event[2])];
      if (fold === undefined) return invariant(`a trace's fold ${at}`);
      switch (name) {
        case "renew": {
          const seeded = done(() => {
            const kind = kinds[at] ?? SCHEMA;
            folds[at] =
              typeof event[2] === "string"
                ? Fold.decode(kind, Fold.TOP, bytes(event[2]))
                : new Fold(kind, Fold.TOP);
          });
          lines.push(`renew ${seeded}`);
          break;
        }
        case "encode": {
          let encoded = "refused";
          done(() => {
            encoded = short(fold.encode());
          });
          lines.push(`encode ${encoded}`);
          break;
        }
        case "apply": {
          if (row === undefined) return invariant(`a trace's row ${String(event[2])}`);
          lines.push(`apply ${landed(fold, row, () => fold.apply(row))}`);
          break;
        }
        case "hold":
          if (row === undefined) return invariant(`a trace's row ${String(event[2])}`);
          lines.push(`hold ${landed(fold, row, () => fold.hold(row))}`);
          break;
        case "restore":
          if (row === undefined) return invariant(`a trace's row ${String(event[2])}`);
          lines.push(`restore ${done(() => fold.restore(row, writer(event[3])))}`);
          break;
        case "refuse":
          lines.push(`refuse ${done(() => fold.refuse(writer(event[2]), number(event[3])))}`);
          break;
        case "refold":
          lines.push(`refold ${done(() => fold.refold())}`);
          break;
        case "replace": {
          const by = typeof event[4] === "number" ? rows[event[4]] : undefined;
          lines.push(`replace ${done(() => fold.replace(writer(event[2]), number(event[3]), by))}`);
          break;
        }
        case "spend":
          lines.push(`spend ${done(() => fold.spend(writer(event[2]), number(event[3])))}`);
          break;
        case "arrive": {
          if (row === undefined) return invariant(`a trace's row ${String(event[2])}`);
          const queues = waiting[at] ?? invariant(`a trace's fold ${at}`);
          const entry: [number, boolean] = [number(event[2]), event[3] === true];
          const queue = queues.find(([held]) => held.hex === row.writer.hex);
          if (queue === undefined) queues.push([row.writer, [entry]]);
          else queue[1].push(entry);
          const [applied, errors] = drain(fold, queues, rows);
          lines.push(`arrive ${applied} errors=${errors}`);
          break;
        }
        case "author": {
          let authored = "refused";
          done(() => {
            authored = short(
              opsBytes(
                fold.author(
                  frontier(event[2]),
                  [writer(event[3]), number(event[4])],
                  [writer(event[5]), number(event[6])],
                  decodeEdits(bytes(event[7])),
                ),
              ),
            );
          });
          lines.push(`author ${authored}`);
          break;
        }
        case "write": {
          let wrote = "refused";
          const minter = writer(event[3]);
          done(() => {
            wrote = short(
              opsBytes(
                fold.write(
                  frontier(event[2]),
                  [minter, number(event[4])],
                  [minter, number(event[5])],
                  Values.decode(bytes(event[6])),
                ),
              ),
            );
          });
          lines.push(`write ${wrote}`);
          break;
        }
        case "purge":
          fold.purge(frontier(event[2]) ?? new Frontier());
          lines.push("purge");
          break;
        case "settle":
          lines.push(
            `settle ${done(() => fold.settle(writer(event[2]), number(event[3]), number(event[4])))}`,
          );
          break;
        case "remove":
          fold.remove(writer(event[2]), number(event[3]));
          lines.push("remove ok");
          break;
        case "value": {
          let value = "refused";
          done(() => {
            value = short(Values.encode(fold.value(frontier(event[2]))));
          });
          lines.push(`value ${value}`);
          break;
        }
        default:
          return invariant(`an event ${name}`);
      }
    }
    for (const [at, fold] of folds.entries()) {
      const work = fold.work.counters.map((count, index) =>
        index === CORRECTED || index === RENDERED ? 0 : count,
      );
      lines.push(
        `fold ${at} items=${fold.items} shape=${short(fold.shape())} work=${work.join(",")}`,
      );
    }
    lines.push(`end events=${trace.events.length}`);
    return lines;
  }
}
