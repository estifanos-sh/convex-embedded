import type { Value } from "convex/values";

import { Key } from "../../sequence/key";
import type { Op, Row } from "../../sequence/fold/row";
import { Schema } from "../../sequence/schema";
import type { MutationCtx, QueryCtx } from "../server";
import type { Cut } from "./cut";
import { Cuts } from "./cut";
import type { Known } from "./fragment";
import { Routes, type Route } from "./route";
import type { Adopted, Keyed, Removed } from "../../../../../docs/spec/fields/log.yaml";
import type { Omitted } from "../../../../../docs/spec/fields/kinds.yaml";

export interface Write {
  readonly slot: string;
  readonly route: Route;
  readonly key: string;
  readonly stamp: number;
  readonly writer: string;
  readonly counter: number;
  readonly index: number;
  readonly value: Value | undefined;
  readonly member?: Value;
}

const order = (a: Write, b: Write): number => {
  if (a.stamp !== b.stamp) return a.stamp - b.stamp;
  if (a.writer !== b.writer) return a.writer < b.writer ? -1 : 1;
  if (a.counter !== b.counter) return a.counter - b.counter;
  return a.index - b.index;
};

const CELL = "";

/** {@link Keyed} */
export class Registers {
  static readonly CELL = CELL;

  static write(this: void, route: Route, op: Op, row: Row, index: number): Write | undefined {
    const base = {
      slot: Routes.slot(route.path),
      route,
      stamp: row.stamp,
      writer: row.writer.hex,
      counter: row.counter,
      index,
    };
    const { form } = op;
    switch (form.kind) {
      case "assign":
        return { ...base, key: form.key, value: form.value };
      case "unset":
        return { ...base, key: form.key, value: undefined };
      case "add":
        return { ...base, key: Key.text(form.value), value: form.value, member: form.value };
      case "remove":
        return { ...base, key: Key.text(form.value), value: undefined, member: form.value };
      case "cell":
        return { ...base, key: CELL, value: form.value };
      case "clear":
        return { ...base, key: CELL, value: undefined };
      default:
        return undefined;
    }
  }

  static async #winner(
    db: QueryCtx["db"],
    field: string,
    { slot, key, route }: Pick<Write, "slot" | "key" | "route">,
    writes: readonly Write[],
    known: Known,
  ): Promise<Write | undefined> {
    let best: Write | undefined;
    for (const write of writes)
      if (write.slot === slot && write.key === key && known(write.writer, write.counter))
        if (best === undefined || order(best, write) < 0) best = write;
    for await (const doc of db
      .query("fieldKeys")
      .withIndex("by_key", (q) => q.eq("field", field).eq("slot", slot).eq("key", key))
      .order("desc")) {
      if (!known(doc.writer, doc.counter)) continue;
      const stored: Write = {
        slot,
        route,
        key,
        stamp: doc.stamp,
        writer: doc.writer,
        counter: doc.counter,
        index: doc.index,
        value: doc.value as Value | undefined,
      };
      return best === undefined || order(best, stored) < 0 ? stored : best;
    }
    return best;
  }

  /** {@link Removed}: whether a view renders the field, or nothing where no write it knows says. */
  static async present(
    this: void,
    db: QueryCtx["db"],
    field: string,
    writes: readonly Write[],
    known: Known,
  ): Promise<boolean | undefined> {
    const route: Route = { kind: "cell", path: Schema.presence };
    const winner = await Registers.#winner(
      db,
      field,
      { ...Registers.#presence, route },
      writes,
      known,
    );
    return winner === undefined ? undefined : winner.value !== undefined;
  }

  static readonly #presence = { slot: Routes.presence, key: CELL };

  /** {@link Omitted} */
  static async set(
    this: void,
    db: QueryCtx["db"],
    field: string,
    route: Route,
    key: string,
    writes: readonly Write[],
    known: Known,
  ): Promise<boolean | undefined> {
    const slot = Routes.slot(route.path);
    const winner = await Registers.#winner(db, field, { slot, key, route }, writes, known);
    return winner === undefined ? undefined : winner.value !== undefined;
  }

  /** {@link Adopted}: each key's winner is the newest write `known` answers, `by_key` holding a
   * key's writes in `order`; the read steps past a key at its first write the winner overwrote,
   * so a key costs the writes down to that one, not its history. */
  static async all(
    this: void,
    db: QueryCtx["db"],
    field: string,
    route: Route,
    writes: readonly Write[],
    known: Known,
  ): Promise<Map<string, Write>> {
    const slot = Routes.slot(route.path);
    const out = new Map<string, Write>();
    const put = (write: Write): void => {
      const held = out.get(write.key);
      if (held === undefined || order(held, write) < 0) out.set(write.key, write);
    };
    for (const write of writes) if (known(write.writer, write.counter)) put(write);
    let below: string | undefined;
    for (let more = true; more;) {
      more = false;
      const before = below;
      let won: string | undefined;
      for await (const doc of db
        .query("fieldKeys")
        .withIndex("by_key", (q) =>
          before === undefined
            ? q.eq("field", field).eq("slot", slot)
            : q.eq("field", field).eq("slot", slot).lt("key", before),
        )
        .order("desc")) {
        if (doc.key === won) {
          below = won;
          more = true;
          break;
        }
        if (!known(doc.writer, doc.counter)) continue;
        put({
          slot,
          route,
          key: doc.key,
          stamp: doc.stamp,
          writer: doc.writer,
          counter: doc.counter,
          index: doc.index,
          value: doc.value as Value | undefined,
        });
        won = doc.key;
      }
    }
    return out;
  }

  static async cuts(
    this: void,
    db: QueryCtx["db"],
    field: string,
    differing: readonly Write[],
    writes: readonly Write[],
    after: Known,
  ): Promise<Cut[]> {
    const seen = new Map<string, Write>();
    for (const write of differing) seen.set(`${write.slot}\u0000${write.key}`, write);
    return await Promise.all(
      [...seen.values()].map(async (write): Promise<Cut> => {
        const path = Cuts.steps(write.route.path);
        const winner = await Registers.#winner(db, field, write, writes, after);
        switch (write.route.kind) {
          case "set":
            return {
              kind: "member",
              path,
              member: write.member ?? null,
              present: winner?.value !== undefined,
            };
          case "cell":
            return {
              kind: "value",
              path,
              ...(winner?.value === undefined ? {} : { value: winner.value }),
            };
          default:
            return {
              kind: "key",
              path,
              key: write.key,
              ...(winner?.value === undefined ? {} : { value: winner.value }),
            };
        }
      }),
    );
  }

  static async store(
    this: void,
    db: MutationCtx["db"],
    field: string,
    writes: readonly Write[],
  ): Promise<void> {
    for (const { slot, key, stamp, writer, counter, index, value } of writes)
      await db.insert("fieldKeys", {
        field,
        slot,
        key,
        stamp,
        writer,
        counter,
        index,
        ...(value === undefined ? {} : { value }),
      });
  }
}
