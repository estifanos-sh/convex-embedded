import type { Value } from "convex/values";

import { Diff } from "../../sequence/diff";
import { richChanges } from "../../sequence/rich";
import { Id } from "../../sequence/id";
import { Writer } from "../../sequence/writer";
import { keyText } from "../../sequence/key";
import { type Form, type Op, Row, opMinted, opRun } from "../../sequence/fold/row";
import { type Frontier } from "../../sequence/fold/frontier";
import type { Path, Step } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { PRESENCE_PATH, emptyValue, fieldKind } from "../../sequence/schema";
import { equalValues, valueObject } from "../../sequence/values";
import { EmbeddedError, hostedFailure } from "../../lib/error";
import type { Text } from "../../sequence/text/delta";
import type { Field } from "./field";
import { foldList } from "./lists";
import type { Logged } from "./log";
import type { Unit } from "./placed";
import { pathSlot } from "./route";
import type { Ranks } from "./ranks";
import { View } from "./view";
import type { Faithful, Removed } from "../../../../../docs/spec/fields/log.yaml";
import type { Deployed } from "../../../../../docs/spec/fields/ids.yaml";
import { scalars } from "../../sequence/text/delta";

type Change = ReturnType<typeof richChanges>[number] | Text;

/** {@link Faithful} */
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

  /** {@link Deployed} */
  static #next(this: void, field: Field, tail: readonly Logged[], deployment: Writer): number {
    const { hex } = deployment;
    let highest = field.root === null ? 0 : View.decode(field.root.clocks).get(hex);
    for (const { row } of tail)
      if (row.writer.hex === hex)
        for (const op of row.ops) {
          const run = opRun(op);
          if (run?.[1].writer.hex === hex) highest = Math.max(highest, run[1].clock);
        }
    return highest + 1;
  }

  static #typed(this: void, error: unknown): never {
    throw error instanceof EmbeddedError ? hostedFailure(error) : error;
  }

  #push(path: Path, form: Form): void {
    this.ops.push({ path, form });
  }

  /** {@link Removed} */
  #presence(head: Value | undefined, written: Value | undefined): void {
    if (written === undefined) {
      if (head !== undefined) this.#push(PRESENCE_PATH, { kind: "clear" });
    } else if (head === undefined && equalValues(written, emptyValue(this.field.kind) ?? null))
      this.#push(PRESENCE_PATH, { kind: "cell", value: null });
  }

  async #walk(
    kind: Kind,
    path: Path,
    head: Value | undefined,
    written: Value | undefined,
  ): Promise<void> {
    if (equalValues(head ?? null, written ?? null)) return;
    switch (kind.kind) {
      case "text":
        return await this.#text(
          path,
          Diff.textChanges(Compile.#string(head), Compile.#string(written)),
        );
      case "rich":
        return await this.#text(path, richChanges(head, written));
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
          (Array.isArray(head) ? head : []).map((value) => [keyText(value), value]),
        );
        const after = new Map(
          (Array.isArray(written) ? written : []).map((value) => [keyText(value), value]),
        );
        for (const [key, value] of before)
          if (!after.has(key)) this.#push(path, { kind: "remove", value });
        for (const [key, value] of after)
          if (!before.has(key)) this.#push(path, { kind: "add", value });
        return;
      }
      case "map": {
        const before = valueObject(head ?? {}) ?? {};
        const after = valueObject(written ?? {}) ?? {};
        for (const key of new Set([...Object.keys(before), ...Object.keys(after)])) {
          const nested = fieldKind(kind, key);
          const step: Step = { key };
          if (nested !== undefined) {
            const count = this.ops.length;
            await this.#walk(nested, [...path, step], before[key], after[key]);
            if (after[key] === undefined) {
              if (before[key] !== undefined) this.#push(path, { kind: "unset", key });
            } else if (this.ops.length === count && before[key] === undefined) {
              const empty = emptyValue(nested);
              if (empty !== undefined) this.#push(path, { kind: "assign", key, value: empty });
            }
          } else if (after[key] === undefined) {
            if (before[key] !== undefined) this.#push(path, { kind: "unset", key });
          } else if (before[key] === undefined || !equalValues(before[key], after[key]))
            this.#push(path, { kind: "assign", key, value: after[key] });
        }
        return;
      }
      case "list":
      case "tree": {
        const fold = await foldList(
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
          this.#clock += opMinted(op);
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
    const slot = pathSlot(path);
    const units: Unit[] = this.tail.flatMap(({ row, ts, seq }) =>
      row.ops.flatMap((op, index) =>
        pathSlot(op.path) === slot ? [{ op, row, index, at: { ts, seq } }] : [],
      ),
    );
    const seek = await this.field.seek(slot, units, this.#known);
    for (const change of changes) {
      const form = await this.#resolve(seek, change);
      if (form === undefined) continue;
      const op: Op = { path, form };
      await seek.put({ op, row: this.#row, index: this.ops.length });
      this.ops.push(op);
    }
  }

  get #row(): Row {
    return new Row(this.dot[0], this.dot[1], 0, this.#known.frontier, []);
  }

  async #resolve(seek: Ranks, change: Change): Promise<Form | undefined> {
    switch (change.kind) {
      case "insert": {
        const left = change.rank === 0 ? undefined : await seek.at(change.rank - 1);
        const [origin, right, side] = await seek.origin(left);
        const first = new Id(this.#minter, this.#clock);
        this.#clock += scalars(change.text);
        return { kind: "insert", left: origin, right, side, first, text: change.text };
      }
      case "delete": {
        const first = await seek.at(change.rank);
        const last = await seek.at(change.rank + change.len - 1);
        return first === undefined || last === undefined
          ? undefined
          : { kind: "delete", first, last };
      }
      case "mark": {
        const first = await seek.at(change.from);
        const last = await seek.at(change.to - 1);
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
}
