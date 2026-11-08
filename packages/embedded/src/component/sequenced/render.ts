import type { Value } from "convex/values";

import type { Path, Step } from "../../sequence/op";
import { type Kind, Schema } from "../../sequence/schema";
import type { Field } from "./field";
import { Lists } from "./lists";
import { Placing, type Unit } from "./placing";
import type { Logged } from "./log";
import { Registers, type Write } from "./keyed";
import { Routes } from "./route";
import { Same } from "./same";
import type { Adopted } from "../../../../../docs/spec/fields/log.yaml";
import type { Omitted, Unwritten } from "../../../../../docs/spec/fields/kinds.yaml";

/** {@link Adopted}, {@link Unwritten}, {@link Omitted} */
export class Render {
  private constructor(
    private readonly field: Field,
    private readonly tail: readonly Logged[],
  ) {}

  static async value(this: void, field: Field): Promise<Value | undefined> {
    const render = new Render(field, await field.rows(field.shown));
    const value = await render.#walk(field.kind, []);
    return await field.presented(value, render.tail);
  }

  #units(slot: string): Unit[] {
    return this.tail.flatMap(({ row, ts, seq }) =>
      row.ops.flatMap((op, index) =>
        Routes.slot(op.path) === slot ? [{ op, row, index, at: { ts, seq } }] : [],
      ),
    );
  }

  async #walk(kind: Kind, path: Path): Promise<Value | undefined> {
    const { field } = this;
    const { knows } = field.shown;
    const slot = Routes.slot(path);
    if (path.length > 0 && kind.kind !== "map" && !(await field.reached(path, this.tail)))
      return undefined;
    switch (kind.kind) {
      case "text":
      case "rich": {
        const placing = await Placing.whole(
          field.ids(),
          field.tree(slot),
          this.#units(slot),
          field.tail.absorbed.get(slot)?.past(field.state),
        );
        const [text, stretches] = placing.fragment?.render(knows) ?? ["", []];
        return kind.kind === "text"
          ? text
          : {
              text,
              marks: stretches.map(([from, to, key, value]) => ({ from, to, key, value })),
            };
      }
      case "count":
        return field.sum(path, this.#units(slot), field.shown);
      case "list":
      case "tree":
        return Lists.value(
          await Lists.fold(field.db, field.ref, path, kind, this.tail, field.lists),
          field.shown.frontier,
        );
      case "value":
        return undefined;
      case "cell":
      case "set":
      case "map": {
        const route = { kind: kind.kind, path } as const;
        const writes = this.#units(slot).flatMap(({ op, row, index }): Write[] => {
          const write = Registers.write(route, op, row, index);
          return write === undefined ? [] : [write];
        });
        const winners = await Registers.all(field.db, field.ref, route, writes, knows);
        if (kind.kind === "cell") return winners.get(Registers.CELL)?.value;
        if (kind.kind === "set")
          return [...winners.values()].flatMap(({ value }) => (value === undefined ? [] : [value]));
        const out: Record<string, Value> = {};
        for (const [key, { value }] of winners) if (value !== undefined) out[key] = value;
        for (const [key, nested] of kind.fields) {
          const step: Step = { key };
          const value = await this.#walk(nested, [...path, step]);
          if (value === undefined) continue;
          const unset = winners.has(key) && winners.get(key)?.value === undefined;
          if (unset && Same.value(nested, value, Schema.empty(nested))) delete out[key];
          else out[key] = value;
        }
        if (
          path.length > 0 &&
          Object.keys(out).length === 0 &&
          !(await field.reached(path, this.tail))
        )
          return undefined;
        return out;
      }
    }
  }
}
