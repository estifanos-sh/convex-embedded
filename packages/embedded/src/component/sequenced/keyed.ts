import { Rows } from "../../lib/rows";
import type { Value } from "convex/values";

import { keyText } from "../../sequence/key";
import type { Op, Row } from "../../sequence/fold/row";
import { PRESENCE_PATH } from "../../sequence/schema";
import type { MutationCtx, QueryCtx } from "../server";
import type { Cut } from "./cut";
import { pathSteps } from "./cut";
import type { Known } from "./fragment";
import { type Past, stamp } from "./log";
import type { Newest } from "./newest";
import { type Route, PRESENCE_SLOT, pathSlot } from "./route";
import type { Adopted, Keyed, Removed, Stamped } from "../../../../../docs/spec/fields/log.yaml";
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

export const writeOrder = (a: Write, b: Write): number => {
  if (a.stamp !== b.stamp) return a.stamp - b.stamp;
  if (a.writer !== b.writer) return a.writer < b.writer ? -1 : 1;
  if (a.counter !== b.counter) return a.counter - b.counter;
  return a.index - b.index;
};

export const CELL = "";

const PRESENCE = { slot: PRESENCE_SLOT, key: CELL };

/** {@link Keyed} */
export function registerWrite(route: Route, op: Op, row: Row, index: number): Write | undefined {
  const base = {
    slot: pathSlot(route.path),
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
      return { ...base, key: keyText(form.value), value: form.value, member: form.value };
    case "remove":
      return { ...base, key: keyText(form.value), value: undefined, member: form.value };
    case "cell":
      return { ...base, key: CELL, value: form.value };
    case "clear":
      return { ...base, key: CELL, value: undefined };
    default:
      return undefined;
  }
}

export async function storeWrites(
  db: MutationCtx["db"],
  field: string,
  writes: readonly Write[],
): Promise<void> {
  for (const { slot, key, stamp: stamped, writer, counter, index, value } of writes)
    await db.insert("fieldKeys", {
      field,
      slot,
      key,
      stamp: stamped,
      writer,
      counter,
      index,
      ...(value === undefined ? {} : { value }),
    });
}

/** {@link Keyed} */
export class Registers {
  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
    private readonly past: Past,
  ) {}

  /** {@link Keyed}, {@link Stamped} */
  async #winner(
    { slot, key, route }: Pick<Write, "slot" | "key" | "route">,
    newest: Newest,
  ): Promise<Write | undefined> {
    const best = newest.get({ slot, key });
    if (best !== undefined && best.stamp > stamp(this.past.ts)) return best;
    const { known } = newest;
    for await (const doc of this.db
      .query("fieldKeys")
      .withIndex("by_key", (q) => q.eq("field", this.field).eq("slot", slot).eq("key", key))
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
        value: doc.value,
      };
      return best === undefined || writeOrder(best, stored) < 0 ? stored : best;
    }
    return best;
  }

  /** {@link Removed} */
  async present(newest: Newest): Promise<boolean | undefined> {
    const route: Route = { kind: "cell", path: PRESENCE_PATH };
    const winner = await this.#winner({ ...PRESENCE, route }, newest);
    return winner === undefined ? undefined : winner.value !== undefined;
  }

  /** {@link Omitted} */
  async set(route: Route, key: string, newest: Newest): Promise<boolean | undefined> {
    const slot = pathSlot(route.path);
    const winner = await this.#winner({ slot, key, route }, newest);
    return winner === undefined ? undefined : winner.value !== undefined;
  }

  /** {@link Adopted} */
  async all(route: Route, writes: readonly Write[], known: Known): Promise<Map<string, Write>> {
    const slot = pathSlot(route.path);
    const out = new Map<string, Write>();
    const put = (write: Write): void => {
      const held = out.get(write.key);
      if (held === undefined || writeOrder(held, write) < 0) out.set(write.key, write);
    };
    for (const write of writes) if (known(write.writer, write.counter)) put(write);
    let below: string | undefined;
    for (let more = true; more;) {
      more = false;
      const before = below;
      let won: string | undefined;
      for await (const doc of this.db
        .query("fieldKeys")
        .withIndex("by_key", (q) =>
          before === undefined
            ? q.eq("field", this.field).eq("slot", slot)
            : q.eq("field", this.field).eq("slot", slot).lt("key", before),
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
          value: doc.value,
        });
        won = doc.key;
      }
    }
    return out;
  }

  async cuts(differing: readonly Write[], newest: Newest): Promise<Cut[]> {
    const seen = new Rows<Write>();
    for (const write of differing) seen.set(write.slot, write.key, write);
    return await Promise.all(
      [...seen.entries()]
        .map(([, , write]) => write)
        .map(async (write): Promise<Cut> => {
          const path = pathSteps(write.route.path);
          const winner = await this.#winner(write, newest);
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
}
