import {
  type GenericDataModel,
  type GenericDocument,
  type GenericMutationCtx,
} from "convex/server";
import type { Value } from "convex/values";

import { Meter } from "../component/meter";
import { compare } from "../lib/compare";
import { ItemId } from "../sequence/chunk/items";
import { Author } from "../sequence/chunk/author";
import type { Kind } from "../sequence/schema";
import { equalValues, valueField } from "../sequence/values";
import { HeldKind } from "./held";
import type { Installation } from "./installation";
import type { Ids, Minted } from "../../../../docs/spec/sync/reset.md";
import type { Opaque } from "../../../../docs/spec/fields/kinds.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

/** {@link Ids}, {@link Minted} */
export class Remint {
  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
  ) {}

  async run(slice: number): Promise<void> {
    const { ctx } = this;
    const { component } = this.installation;
    const owed = await ctx.runQuery(component.contracts.reminting, { slice });
    if (owed === null) return;
    const meter = new Meter(ctx);
    const line = Meter.plus(Meter.STEP, Meter.LINE);
    const tables = this.#tables();
    const from = Math.max(
      0,
      tables.findIndex(([table]) => table === owed.table),
    );
    for (const [table, fields] of tables.slice(from)) {
      const resumed = table === owed.table ? owed : undefined;
      const after = resumed?.after ?? 0;
      let passed =
        resumed?.id === undefined || !(await this.#holds(table, after, resumed.id))
          ? undefined
          : resumed.id;
      for await (const row of ctx.db
        .query(table)
        .withIndex("by_creation_time", (q) => q.gte("_creationTime", after))) {
        const created = typeof row._creationTime === "number" ? row._creationTime : after;
        const id = typeof row._id === "string" ? row._id : undefined;
        if (passed !== undefined && created === after) {
          if (id === passed) passed = undefined;
          continue;
        }
        passed = undefined;
        await this.#row(table, row, fields, owed.index);
        if ((await meter.shortfall(line)) !== undefined) {
          await ctx.runMutation(component.contracts.reminted, {
            slice,
            table,
            after: created,
            ...(id === undefined ? {} : { id }),
          });
          return;
        }
      }
    }
    await ctx.runMutation(component.contracts.reminted, { slice, after: 0 });
  }

  async #holds(table: string, after: number, id: string): Promise<boolean> {
    const normal = this.ctx.db.normalizeId(table, id);
    const row = normal === null ? null : await this.ctx.db.get(table, normal);
    return row?._creationTime === after;
  }

  async #row(
    table: string,
    row: GenericDocument,
    fields: readonly (readonly [string, Kind])[],
    index: number,
  ): Promise<void> {
    const patch: Record<string, Value> = {};
    for (const [name, kind] of fields) {
      const value: Value | undefined = row[name];
      if (value === undefined) continue;
      const minted = Remint.row(kind, value, index);
      if (!equalValues(minted, value)) patch[name] = minted;
    }
    const id = typeof row._id === "string" ? this.ctx.db.normalizeId(table, row._id) : null;
    if (id !== null && Object.keys(patch).length > 0) await this.ctx.db.patch(table, id, patch);
  }

  /** {@link Opaque} */
  #tables(): [string, [string, Kind][]][] {
    const out: [string, [string, Kind][]][] = [];
    for (const [table, kinds] of this.installation.kinds) {
      const fields = [...kinds].filter(([, kind]) => Remint.#named(kind));
      if (fields.length > 0) out.push([table, fields]);
    }
    return out.sort(([a], [b]) => compare(a, b));
  }

  static #named(this: void, kind: Kind | undefined): boolean {
    switch (kind?.kind) {
      case "list":
      case "tree":
        return kind.item.kind === "map";
      case "map":
        return kind.fields.some(([, inner]) => Remint.#named(inner));
      default:
        return false;
    }
  }

  /** {@link Minted} */
  static row(this: void, kind: Kind, value: Value, index: number): Value {
    return HeldKind.decode(kind) === undefined
      ? Remint.bare(kind, value)
      : Remint.value(kind, value, index);
  }

  /** {@link Ids} */
  static bare(this: void, kind: Kind, value: Value): Value {
    switch (kind.kind) {
      case "map": {
        const out = Remint.#copy(value);
        if (out === undefined) return value;
        for (const [key, inner] of kind.fields) {
          const at = valueField(value, key);
          if (at !== undefined) out[key] = Remint.bare(inner, at);
        }
        return out;
      }
      case "list":
      case "tree": {
        if (!Array.isArray(value) || kind.item.kind !== "map") return value;
        const at = new Map<string, number>();
        value.forEach((item, position) => {
          const id = valueField(item, "_id");
          if (typeof id === "string") at.set(id, position);
        });
        return value.map((item) => {
          const out = Remint.#copy(Remint.bare(kind.item, item));
          if (out === undefined) return item;
          delete out._id;
          const parent = valueField(item, "parent");
          const position = typeof parent === "string" ? at.get(parent) : undefined;
          if (kind.kind === "tree" && position !== undefined) out.parent = position;
          return out;
        });
      }
      default:
        return value;
    }
  }

  static #copy(this: void, value: Value): Record<string, Value> | undefined {
    if (typeof value !== "object" || value === null || Array.isArray(value)) return undefined;
    if (value instanceof ArrayBuffer) return undefined;
    const out: Record<string, Value> = {};
    for (const [key, at] of Object.entries(value)) if (at !== undefined) out[key] = at;
    return out;
  }

  /** {@link Minted} */
  static value(this: void, kind: Kind, value: Value, index: number): Value {
    let next = 0;
    Remint.#walk(kind, value, (item) => {
      const named = valueField(item, "_id");
      const id = typeof named === "string" ? ItemId.decode(named) : undefined;
      if (id !== undefined && Remint.#under(id, index)) next = Math.max(next, id.counter + 1);
      return item;
    });
    const renamed = new Map<string, string>();
    return Remint.#walk(
      kind,
      value,
      (item) => {
        const named = valueField(item, "_id");
        const out = Remint.#copy(item);
        const id = typeof named === "string" ? ItemId.decode(named) : undefined;
        if (typeof named !== "string" || out === undefined) return item;
        if (id !== undefined && Remint.#under(id, index)) return item;
        out._id = new ItemId(Author.deployment(index), next).text;
        next += 1;
        renamed.set(named, out._id);
        return out;
      },
      renamed,
    );
  }

  static #under(this: void, id: ItemId, index: number): boolean {
    return id.author.minter === "deployment" && id.author.who === index;
  }

  static #walk(
    this: void,
    kind: Kind,
    value: Value,
    item: (item: Value) => Value,
    renamed?: ReadonlyMap<string, string>,
  ): Value {
    switch (kind.kind) {
      case "map": {
        const out = Remint.#copy(value);
        if (out === undefined) return value;
        for (const [key, inner] of kind.fields) {
          const at = valueField(value, key);
          if (at !== undefined) out[key] = Remint.#walk(inner, at, item, renamed);
        }
        return out;
      }
      case "list":
      case "tree": {
        if (!Array.isArray(value) || kind.item.kind !== "map") return value;
        const items = value.map(item);
        if (kind.kind === "list" || renamed === undefined) return items;
        return items.map((node) => {
          const parent = valueField(node, "parent");
          const id = typeof parent === "string" ? renamed.get(parent) : undefined;
          const out = Remint.#copy(node);
          if (id === undefined || out === undefined) return node;
          out.parent = id;
          return out;
        });
      }
      default:
        return value;
    }
  }
}
