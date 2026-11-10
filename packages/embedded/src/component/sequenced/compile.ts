import type { Value } from "convex/values";

import { Diff } from "../../sequence/diff";
import { Id, Writer } from "../../sequence/id";
import { Key } from "../../sequence/key";
import { type Form, type Frontier, type Op, Ops, Row, type Side } from "../../sequence/fold/row";
import type { Path, Step } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Schema } from "../../sequence/schema";
import { Values } from "../../sequence/values";
import { EmbeddedError, hostedFailure } from "../../lib/error";
import type { Text } from "../../sequence/text/delta";
import { Cuts } from "./cut";
import type { Field } from "./field";
import type { Fragment } from "./fragment";
import { Lists } from "./lists";
import type { Logged } from "./log";
import { Placing, type Unit } from "./placing";
import { Routes } from "./route";
import { Scalars } from "./fragment";
import { View } from "./view";
import type { Listed, Removed, Written } from "../../../../../docs/spec/fields/log.yaml";
import type { Deployed } from "../../../../../docs/spec/fields/ids.yaml";

type Change = ReturnType<typeof Diff.richChanges>[number] | Text;

/** {@link Written} */
export class Compile {
  readonly #minter: Writer;
  #clock = 0;
  readonly ops: Op[] = [];
  readonly #known: View;

  private constructor(
    private readonly field: Field,
    private readonly tail: readonly Logged[],
    private readonly frontier: Frontier,
    private readonly dot: readonly [Writer, number],
    private readonly view: View,
  ) {
    const deployment = Writer.deployment();
    const hosted = dot[0].equals(deployment);
    this.#minter = hosted ? deployment : Writer.head(dot[0], dot[1]);
    if (hosted) this.#clock = Compile.#next(field, tail, deployment);
    this.#known = view.copy;
    this.#known.raise(dot[0].hex, dot[1]);
  }

  static async row(
    this: void,
    field: Field,
    head: Value | undefined,
    written: Value | undefined,
    dot: readonly [Writer, number],
    stamp: number,
    view = field.shown,
  ): Promise<Row> {
    const frontier = view.frontier;
    const compile = new Compile(field, await field.rows(view), frontier, dot, view);
    await compile.#walk(field.kind, [], head, written).catch(Compile.#typed);
    compile.#presence(head, written);
    return new Row(dot[0], dot[1], stamp, frontier, compile.ops);
  }

  /** {@link Listed}: `row` diffed at what is shown to what its own frontier folds it to. */
  static async shown(
    this: void,
    field: Field,
    head: Value | undefined,
    row: Row,
    stamp: number,
  ): Promise<Row> {
    const dot = [row.writer, row.counter] as const;
    const after = field.shown;
    after.raise(row.writer.hex, row.counter);
    const folded = Cuts.apply(head, await field.view(after, row));
    const unminted = Compile.#unminted(folded, Writer.head(...dot));
    return await Compile.row(field, head, unminted, dot, stamp);
  }

  /** {@link Deployed} */
  static #next(this: void, field: Field, tail: readonly Logged[], deployment: Writer): number {
    const { hex } = deployment;
    let highest = field.root === null ? 0 : View.decode(field.root.clocks).get(hex);
    for (const { row } of tail)
      if (row.writer.hex === hex)
        for (const op of row.ops) {
          const run = Ops.run(op);
          if (run?.[1].writer.hex === hex) highest = Math.max(highest, run[1].clock);
        }
    return highest + 1;
  }

  static #unminted<Held extends Value | undefined>(this: void, value: Held, minter: Writer): Held;
  static #unminted(this: void, value: Value | undefined, minter: Writer): Value | undefined {
    if (Array.isArray(value)) return value.map((item) => Compile.#unminted(item, minter));
    const fields = Values.object(value ?? null);
    if (fields === undefined) return value;
    return Object.fromEntries(
      Object.entries(fields).flatMap(([key, held]) => {
        const minted =
          key === "_id" && typeof held === "string" ? Id.parse(held)?.writer : undefined;
        return minted?.hex === minter.hex ? [] : [[key, Compile.#unminted(held, minter)]];
      }),
    );
  }

  static #typed(this: void, error: unknown): never {
    throw error instanceof EmbeddedError ? hostedFailure(error) : error;
  }

  static rich(this: void, head: Value | undefined, written: Value | undefined) {
    const text = Compile.#string(Values.get(head ?? {}, "text"));
    const marks = Compile.#marks(Values.get(head ?? {}, "marks"));
    return Diff.richChanges({ text, marks }, written ?? { marks: [], text: "" });
  }

  #push(path: Path, form: Form): void {
    this.ops.push({ path, form });
  }

  /** {@link Removed} */
  #presence(head: Value | undefined, written: Value | undefined): void {
    if (written === undefined) {
      if (head !== undefined) this.#push(Schema.presence, { kind: "clear" });
    } else if (head === undefined && Values.equal(written, Schema.empty(this.field.kind) ?? null))
      this.#push(Schema.presence, { kind: "cell", value: null });
  }

  async #walk(
    kind: Kind,
    path: Path,
    head: Value | undefined,
    written: Value | undefined,
  ): Promise<void> {
    if (Values.equal(head ?? null, written ?? null)) return;
    switch (kind.kind) {
      case "text":
        return await this.#text(
          path,
          Diff.textChanges(Compile.#string(head), Compile.#string(written)),
        );
      case "rich":
        return await this.#text(path, Compile.rich(head, written));
      case "count": {
        const diff = Number(written ?? 0) - Number(head ?? 0);
        if (diff !== 0) this.#push(path, { kind: "count", diff });
        return;
      }
      case "cell":
        if (written === undefined || written === null) this.#push(path, { kind: "clear" });
        else this.#push(path, { kind: "cell", value: written });
        return;
      case "set": {
        const before = new Map(
          (Array.isArray(head) ? head : []).map((value) => [Key.text(value), value]),
        );
        const after = new Map(
          (Array.isArray(written) ? written : []).map((value) => [Key.text(value), value]),
        );
        for (const [key, value] of before)
          if (!after.has(key)) this.#push(path, { kind: "remove", value });
        for (const [key, value] of after)
          if (!before.has(key)) this.#push(path, { kind: "add", value });
        return;
      }
      case "map": {
        const before = Values.object(head ?? {}) ?? {};
        const after = Values.object(written ?? {}) ?? {};
        for (const key of new Set([...Object.keys(before), ...Object.keys(after)])) {
          const nested = Schema.field(kind, key);
          const step: Step = { key };
          if (nested !== undefined) {
            const count = this.ops.length;
            await this.#walk(nested, [...path, step], before[key], after[key]);
            if (after[key] === undefined) {
              if (before[key] !== undefined) this.#push(path, { kind: "unset", key });
            } else if (this.ops.length === count && before[key] === undefined) {
              const empty = Schema.empty(nested);
              if (empty !== undefined) this.#push(path, { kind: "assign", key, value: empty });
            }
          } else if (after[key] === undefined) {
            if (before[key] !== undefined) this.#push(path, { kind: "unset", key });
          } else if (before[key] === undefined || !Values.equal(before[key], after[key]))
            this.#push(path, { kind: "assign", key, value: after[key] });
        }
        return;
      }
      case "list":
      case "tree": {
        const fold = await Lists.fold(
          this.field.db,
          this.field.ref,
          path,
          kind,
          this.tail,
          this.field.lists,
          this.view,
        );
        const ops = fold.write(this.frontier, this.dot, [this.#minter, this.#clock], written ?? []);
        for (const op of ops) {
          this.#clock += Ops.minted(op);
          this.ops.push({ ...op, path: [...path, ...op.path] });
        }
        return;
      }
      case "value":
        return;
    }
  }

  async #text(path: Path, changes: readonly Change[]): Promise<void> {
    if (changes.length === 0) return;
    const slot = Routes.slot(path);
    const units: Unit[] = this.tail.flatMap(({ row, ts, seq }) =>
      row.ops.flatMap((op, index) =>
        Routes.slot(op.path) === slot ? [{ op, row, index, at: { ts, seq } }] : [],
      ),
    );
    const { fragment } = await this.field.whole(slot, units, this.#known);
    if (fragment === undefined) return;
    for (const change of changes) {
      const form = this.#resolve(fragment, change);
      if (form === undefined) continue;
      const op: Op = { path, form };
      Placing.put(fragment, { op, row: this.#row, index: this.ops.length });
      this.ops.push(op);
    }
  }

  get #row(): Row {
    return new Row(this.dot[0], this.dot[1], 0, this.#known.frontier, []);
  }

  #resolve(fragment: Fragment, change: Change): Form | undefined {
    const known = this.#known.knows;
    const scalar = (rank: number): Id | undefined => fragment.at(rank, known);
    switch (change.kind) {
      case "insert": {
        const left = change.rank === 0 ? undefined : scalar(change.rank - 1);
        const [origin, right, side]: readonly [Id | undefined, Id | undefined, Side] =
          fragment.origin(left, known);
        const first = new Id(this.#minter, this.#clock);
        this.#clock += Scalars.count(change.text);
        return { kind: "insert", left: origin, right, side, first, text: change.text };
      }
      case "delete": {
        const first = scalar(change.rank);
        const last = scalar(change.rank + change.len - 1);
        return first === undefined || last === undefined
          ? undefined
          : { kind: "delete", first, last };
      }
      case "mark": {
        const first = scalar(change.from);
        const last = scalar(change.to - 1);
        return first === undefined || last === undefined
          ? undefined
          : { kind: "mark", first, last, key: change.key, value: change.value };
      }
      default:
        return undefined;
    }
  }

  static #string(this: void, value: Value | undefined): string {
    return typeof value === "string" ? value : "";
  }

  static #marks(this: void, value: Value | undefined) {
    return (Array.isArray(value) ? value : []).flatMap((mark) => {
      const fields = Values.object(mark);
      return fields === undefined
        ? []
        : [
            {
              from: Number(fields.from),
              to: Number(fields.to),
              key: typeof fields.key === "string" ? fields.key : "",
              value: fields.value ?? null,
            },
          ];
    });
  }
}
