import type { QueryCtx, Doc } from "../server";
import { Fragment, type Known, type Mark, type Run } from "./fragment";
import { type Allowance, Log, type Past } from "./log";
import { Routes } from "./route";
import { View } from "./view";
import type { Paged, Root, Sown as SownLaw } from "../../../../../docs/spec/fields/log.yaml";

/** {@link SownLaw} */
export interface Header {
  readonly slot: string;
  readonly upTo: Past;
  readonly floored: bigint;
  readonly state: ArrayBuffer;
  readonly frontier: readonly (readonly [writer: string, counter: number])[];
  readonly spent: readonly (readonly [writer: string, counter: number])[];
}

/** {@link Paged}: the first page a part did not spell. */
export interface Cursor {
  readonly k: string;
}

export type Part =
  | { readonly kind: "runs"; readonly runs: readonly Run[]; readonly next?: Cursor }
  | { readonly kind: "again" }
  | { readonly kind: "diverged" }
  | { readonly kind: "gone" };

/** {@link SownLaw} */
export class Sown {
  /** {@link Root} */
  static header(this: void, root: Doc<"fieldRoots">): Header {
    const folded = new Map(root.folded?.map(({ writer, counter }) => [writer, counter]));
    const frontier: (readonly [string, number])[] = [];
    const spent: (readonly [string, number])[] = [];
    for (const [writer, counter] of View.decode(root.state).held) {
      const top = folded.get(writer);
      if ((top ?? counter) > 0) frontier.push([writer, top ?? counter]);
      if (top !== undefined && counter > top) spent.push([writer, counter]);
    }
    const order = ([a]: readonly [string, number], [b]: readonly [string, number]) =>
      a < b ? -1 : a > b ? 1 : 0;
    return {
      slot: Routes.slot([]),
      upTo: Log.past(root.upTo),
      floored: typeof root.floored === "bigint" ? root.floored : 0n,
      state: root.state,
      frontier: frontier.sort(order),
      spent: spent.sort(order),
    };
  }

  /** {@link SownLaw}, {@link Paged}: the pages from `from` on, the first exempt from `room`. */
  static async part(
    this: void,
    db: QueryCtx["db"],
    field: string,
    header: Header,
    from: Cursor | undefined,
    room: Allowance,
  ): Promise<Part> {
    const live = await db
      .query("fieldLive")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
    if (live === null) return { kind: "gone" };
    if (
      (header.upTo.ts !== 0n || header.upTo.seq !== 0) &&
      (await Log.moved(db, field, header.upTo))
    )
      return { kind: "diverged" };
    const buried = await db
      .query("fieldRoots")
      .withIndex("by_floored", (q) => q.eq("field", field).gt("floored", header.floored))
      .first();
    if (buried !== null) return { kind: "again" };
    const { knows } = View.decode(header.state);
    const runs: Run[] = [];
    let [bytes, documents] = [0, 0];
    for await (const page of db.query("fieldPages").withIndex("by_key", (q) => {
      const slot = q.eq("field", field).eq("slot", header.slot);
      return from === undefined ? slot : slot.gte("k", from.k);
    })) {
      bytes += page.body.length;
      documents += 1;
      if (documents > 1 && (bytes > room.bytes || documents > room.documents))
        return { kind: "runs", runs, next: { k: page.k } };
      for (const stored of Fragment.load([page.body]).runs)
        runs.push(...Sown.#viewed(stored, knows));
    }
    return { kind: "runs", runs };
  }

  /** The parts of `run` the view holds, in text order, each shown or dead whole. */
  static #viewed(this: void, run: Run, knows: Known): Run[] {
    const out: Run[] = [];
    for (const piece of Fragment.cut(run, [knows])) {
      if (!knows(piece.writer, piece.counter)) continue;
      const shown =
        !piece.dead && !piece.deleters.some(({ writer, counter }) => knows(writer, counter));
      const winners = new Map<string, Mark>();
      if (shown)
        for (const mark of piece.marks) {
          if (!knows(mark.writer, mark.counter)) continue;
          const held = winners.get(mark.key);
          if (held === undefined || Fragment.order(held, mark) < 0) winners.set(mark.key, mark);
        }
      out.push({
        ...piece,
        text: shown ? piece.text : "",
        deleters: [],
        marks: [...winners.values()],
        dead: !shown,
      });
    }
    return run.down ? out.reverse() : out;
  }
}
