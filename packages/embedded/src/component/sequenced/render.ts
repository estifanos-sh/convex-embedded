import type { Value } from "convex/values";

import { compare } from "../../lib/compare";
import type { Path, Step } from "../../sequence/op";
import { type Kind, emptyValue } from "../../sequence/schema";
import type { Field } from "./field";
import { foldList, listValue } from "./lists";
import type { Unit } from "./placed";
import type { Logged } from "./log";
import { CELL, Registers, registerWrite, type Write } from "./keyed";
import { pathSlot } from "./route";
import { sameValue } from "./same";
import type { Adopted } from "../../../../../docs/spec/fields/log.yaml";
import type { Omitted, Unwritten } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Unhosted } from "../../../../../docs/spec/fields/lineage.yaml";

/** {@link Adopted}, {@link Unwritten}, {@link Omitted} */
export class Render {
  private constructor(
    private readonly field: Field,
    private readonly tail: readonly Logged[],
    private readonly texts: boolean,
  ) {}

  static async value(this: void, field: Field): Promise<Value | undefined> {
    return await Render.#render(field, true);
  }

  /** {@link Unhosted} */
  static async ids(this: void, field: Field): Promise<Value | undefined> {
    return await Render.#render(field, false);
  }

  static async #render(this: void, field: Field, texts: boolean): Promise<Value | undefined> {
    const render = new Render(field, await field.rows(field.shown), texts);
    const value = await render.#walk(field.kind, []);
    return await field.presented(value, render.tail);
  }

  #units(slot: string): Unit[] {
    return this.tail.flatMap(({ row, ts, seq }) =>
      row.ops.flatMap((op, index) =>
        pathSlot(op.path) === slot ? [{ op, row, index, at: { ts, seq } }] : [],
      ),
    );
  }

  async #walk(kind: Kind, path: Path): Promise<Value | undefined> {
    const { field } = this;
    const { knows } = field.shown;
    const slot = pathSlot(path);
    if (path.length > 0 && kind.kind !== "map" && !(await field.reached(path, this.tail)))
      return undefined;
    switch (kind.kind) {
      case "text":
      case "rich": {
        if (!this.texts) return undefined;
        const { fragment } = await field.whole(slot, this.#units(slot), field.shown);
        const [text, stretches] = fragment?.render(knows) ?? ["", []];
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
        return listValue(
          await foldList(field.db, field.ref, path, kind, this.tail, field.lists),
          field.shown.frontier,
        );
      case "value":
        return undefined;
      case "cell":
      case "set":
      case "map": {
        const route = { kind: kind.kind, path } as const;
        const writes = this.#units(slot).flatMap(({ op, row, index }): Write[] => {
          const write = registerWrite(route, op, row, index);
          return write === undefined ? [] : [write];
        });
        const winners = await new Registers(field.db, field.ref, field.past).all(
          route,
          writes,
          knows,
        );
        if (kind.kind === "cell") return winners.get(CELL)?.value;
        if (kind.kind === "set")
          return [...winners]
            .sort(([a], [b]) => compare(a, b))
            .flatMap(([, { value }]) => (value === undefined ? [] : [value]));
        const out: Record<string, Value> = {};
        for (const [key, { value }] of winners) if (value !== undefined) out[key] = value;
        for (const [key, nested] of kind.fields) {
          const step: Step = { key };
          const value = await this.#walk(nested, [...path, step]);
          if (value === undefined) continue;
          const unset = winners.has(key) && winners.get(key)?.value === undefined;
          if (unset && sameValue(nested, value, emptyValue(nested))) delete out[key];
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
