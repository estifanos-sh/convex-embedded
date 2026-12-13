/** {@link Diff} */
import type { Value } from "convex/values";

import { Hex } from "../../lib/digest";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import { Writer as Bytes } from "../../lib/writer";
import type { Chunk } from "./codec";
import type { Bound, Next } from "./fold";
import { type Item, ItemId, type Placed } from "./items";
import { Index, type Shelf } from "./index";
import { Ids } from "./ids";
import { Keyeds } from "./keyed";
import type { Slots } from "./slots";
import { type Kind, fieldKind } from "../schema";
import { Values as Plain } from "../values";
import { DICTIONARY, Key } from "./key";
import { type Author } from "./author";
import type { Tie } from "./tie";
import { type Counter, Mint } from "./mint";
import { Names } from "./names";
import type { Op } from "./op";
import type { Router } from "./router";
import { Parcel } from "./parcel";
import type { Span } from "./text";
import type { Values, Diff } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Born, Holds } from "../../../../../docs/spec/fields/merge.yaml";
import type { Ids as ResetIds } from "../../../../../docs/spec/sync/reset.md";

/** {@link Values} */
export type Identity = "id" | "value";

type Place = { readonly kind: "open"; readonly index: number } | { readonly kind: "taken" };

const LISTED: readonly string[] = ["_id"];

export const PLAIN: Kind = { kind: "map", fields: [] };

type Rotation = "front" | "back";

const spelled = (value: Value): string => {
  const out = new Bytes();
  out.value(value);
  return Hex.encode(out.finish());
};

export class List {
  static increasing(this: void, seq: readonly number[]): number[] {
    const tails: number[] = [];
    const back: (number | undefined)[] = [];
    seq.forEach((value, index) => {
      let [lo, hi] = [0, tails.length];
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        if ((seq[tails[mid] ?? 0] ?? 0) < value) lo = mid + 1;
        else hi = mid;
      }
      back.push(lo > 0 ? tails[lo - 1] : undefined);
      tails[lo] = index;
    });
    const out: number[] = [];
    for (let at: number | undefined = tails.at(-1); at !== undefined; at = back[at]) out.push(at);
    return out.reverse();
  }

  /** {@link Born} */
  static keeps(this: void, text: string, author: Author): ItemId | undefined {
    const id = ItemId.decode(text);
    const who = id?.author.who;
    return typeof who === "number" &&
      typeof author.who === "number" &&
      who < author.who &&
      who < DICTIONARY
      ? id
      : undefined;
  }

  static unheld(this: void, id: ItemId): EmbeddedInvalidArgumentError {
    return new EmbeddedInvalidArgumentError(
      `a write naming an _id its base does not hold, or twice (${id.counter})`,
    );
  }

  static keyed(this: void, chunks: readonly Chunk[]): [Span, Item][] {
    const out: [Span, Item][] = [];
    for (const chunk of chunks) {
      const items = chunk.items;
      if (items === undefined) continue;
      let next = 0;
      for (const seg of chunk.text.segs)
        for (let at = 0; at < seg.len; at++) {
          const item = items[next++];
          if (item !== undefined) out.push([{ run: seg.run, off: seg.off + at, len: 1 }, item]);
        }
    }
    return out;
  }

  static *forward(this: void, chunks: readonly Chunk[], start: number): Generator<[Span, Item]> {
    let rest = start;
    for (const chunk of chunks) {
      const items = chunk.items;
      if (items === undefined) continue;
      const paired = Math.min(chunk.text.chars, items.length);
      const skip = Math.min(rest, paired);
      rest -= skip;
      if (skip === paired) continue;
      let base = 0;
      for (const seg of chunk.text.segs) {
        for (let at = Math.max(0, Math.min(seg.len, skip - base)); at < seg.len; at++) {
          const item = base + at < paired ? items[base + at] : undefined;
          if (item !== undefined) yield [{ run: seg.run, off: seg.off + at, len: 1 }, item];
        }
        base += seg.len;
      }
    }
  }

  static render(this: void, chunks: readonly Chunk[]): Item[] {
    const out: Item[] = [];
    for (const chunk of chunks) for (const item of chunk.items ?? []) out.push(item);
    return out;
  }

  static #named(this: void, written: Value): string | undefined | null {
    const fields = Plain.object(written);
    if (fields === undefined) return null;
    const named = fields._id;
    if (named === undefined) return undefined;
    return typeof named === "string" ? named : null;
  }

  static #alike(this: void, item: Item, each: Value, identity: Identity): boolean {
    return identity === "value"
      ? Plain.equal(item.value, each)
      : List.#named(each) === item.id.text;
  }

  /** {@link Values} */
  static #matched(
    view: readonly [Span, Item][],
    written: readonly Value[],
    identity: Identity,
    born: Author | undefined,
  ): (number | undefined)[] | null {
    const out: (number | undefined)[] = [];
    if (identity === "id") {
      const at = new Map<string, Place>();
      view.forEach(([, item], index) => at.set(item.id.text, { kind: "open", index }));
      const fresh = new Set<string>();
      for (const each of written) {
        const named = List.#named(each);
        if (named === null) return null;
        if (named === undefined) {
          out.push(undefined);
          continue;
        }
        const place = at.get(named);
        if (place === undefined) {
          if (born === undefined || List.keeps(named, born) === undefined || fresh.has(named))
            return null;
          fresh.add(named);
          out.push(undefined);
          continue;
        }
        if (place.kind === "taken") return null;
        at.set(named, { kind: "taken" });
        out.push(place.index);
      }
      return out;
    }
    const at = new Map<string, number[]>();
    view.forEach(([, item], index) => {
      const name = spelled(item.value);
      const named = at.get(name);
      if (named === undefined) at.set(name, [index]);
      else named.push(index);
    });
    const taken = new Map<string, number>();
    for (const each of written) {
      const name = spelled(each);
      const next = taken.get(name) ?? 0;
      const found = at.get(name)?.[next];
      if (found !== undefined) taken.set(name, next + 1);
      out.push(found);
    }
    return out;
  }

  static #refused(view: readonly [Span, Item][], written: readonly Value[]): Error {
    const ids = new Map<string, ItemId>();
    for (const [, item] of view) ids.set(item.id.text, item.id);
    const named: ItemId[] = [];
    for (const each of written) {
      const fields = Plain.object(each);
      if (fields === undefined)
        return new EmbeddedInvalidArgumentError("an object list's item is an object");
      const text = fields._id;
      if (text === undefined) continue;
      if (typeof text !== "string")
        return new EmbeddedInvalidArgumentError("an _id is the string a read gave");
      const id = ids.get(text);
      if (id === undefined)
        return new EmbeddedInvalidArgumentError(`an _id the field does not hold: ${text}`);
      named.push(id);
    }
    const seen = new Set<string>();
    for (const id of named) {
      if (seen.has(id.text)) return List.unheld(id);
      seen.add(id.text);
    }
    return new EmbeddedInvariantError(
      "sequence: a write of objects its match refused that a whole-field match takes",
    );
  }

  static stored(this: void, written: Value, identity: Identity, declared: Kind): Value {
    const fields = Plain.object(written);
    if (identity === "value" || fields === undefined) return written;
    const value: Record<string, Value> = {};
    for (const [key, held] of Object.entries(fields))
      if (held !== undefined && key !== "_id" && fieldKind(declared, key) === undefined)
        value[key] = held;
    return value;
  }

  /** {@link Holds} */
  static nested(
    this: void,
    id: ItemId,
    keyed: Slots | undefined,
    declared: Kind,
    now: Value,
    ops: Op[],
  ): void {
    if (declared.kind !== "map" || declared.fields.length === 0) return;
    const fields = Plain.object(now);
    if (fields === undefined)
      throw new EmbeddedInvalidArgumentError("a list item matched by _id that is not an object");
    const written: Record<string, Value> = {};
    for (const [key] of declared.fields) {
      const value = fields[key];
      if (value !== undefined) written[key] = value;
    }
    for (const [path, edit] of new Keyeds(declared).edits(
      keyed === undefined ? [] : [keyed],
      written,
    ))
      ops.push({ kind: "keyed", item: id, path, edit, spans: [] });
  }

  /** {@link Born} */
  static diff(
    this: void,
    chunks: readonly Chunk[],
    written: readonly Value[],
    identity: Identity,
    author: Author,
    tie: Tie,
    counter: Counter,
    router: Router,
    born = false,
    declared: Kind = PLAIN,
    news: [ItemId, Value][] = [],
  ): Op[] {
    const whole = List.keyed(chunks);
    let prefix = 0;
    while (
      prefix < whole.length &&
      prefix < written.length &&
      List.#alike(whole[prefix]?.[1] ?? unitemed(), written[prefix] ?? null, identity)
    )
      prefix += 1;
    let suffix = 0;
    while (
      suffix < Math.min(whole.length, written.length) - prefix &&
      List.#alike(
        whole[whole.length - 1 - suffix]?.[1] ?? unitemed(),
        written[written.length - 1 - suffix] ?? null,
        identity,
      )
    )
      suffix += 1;
    const middle = written.slice(prefix, written.length - suffix);
    const turn = List.#rotation(whole, middle, prefix, whole.length - prefix - suffix, identity);
    if (turn !== undefined)
      return List.#turned(
        whole,
        written,
        turn,
        prefix,
        suffix,
        author,
        tie,
        counter,
        router,
        declared,
      );
    const view = whole.slice(prefix, whole.length - suffix);
    const matched = List.#matched(view, middle, identity, born ? author : undefined);
    if (matched === null) throw List.#refused(whole, written);
    const order: [number, number][] = [];
    matched.forEach((index, at) => {
      if (index !== undefined) order.push([at, index]);
    });
    const kept = middle.map(() => false);
    for (const index of List.increasing(order.map(([, index]) => index))) {
      const at = order[index]?.[0];
      if (at !== undefined) kept[at] = true;
    }
    const held = view.map(() => false);
    for (const index of matched) if (index !== undefined) held[index] = true;
    const ops: Op[] = [];
    view.forEach(([, item], index) => {
      if (!held[index]) ops.push({ kind: "drop", id: item.id, spans: [] });
    });
    const itemAt = (index: number): [Span, Item] | undefined => {
      const at = matched[index];
      return at === undefined ? undefined : view[at];
    };
    let left: Span | undefined = whole[prefix - 1]?.[0];
    let at = 0;
    while (at < middle.length) {
      if (kept[at]) {
        left = itemAt(at)?.[0];
        at += 1;
        continue;
      }
      let end = at;
      while (end < middle.length && !kept[end]) end += 1;
      const right = end < middle.length ? itemAt(end)?.[0] : whole[whole.length - suffix]?.[0];
      const made = Mint.run(
        left === undefined ? undefined : Key.char(left.run, left.off),
        right === undefined ? undefined : Key.char(right.run, right.off),
        end - at,
        author,
        tie,
        counter,
        router,
      );
      const spans: Span[] = [];
      const values: [Value, ItemId | undefined, Value][] = [];
      for (let index = at; index < end; index++) {
        const key: Span = { run: made.run, off: made.off + index - at, len: 1 };
        const moved = itemAt(index);
        if (moved !== undefined) {
          ops.push({ kind: "move", id: moved[1].id, spans: [key] });
          continue;
        }
        const last = spans[spans.length - 1];
        if (last !== undefined && last.off + last.len === key.off)
          spans[spans.length - 1] = { run: last.run, off: last.off, len: last.len + 1 };
        else spans.push(key);
        const each = middle[index];
        const named = born && each !== undefined ? List.#named(each) : undefined;
        if (each !== undefined)
          values.push([
            List.stored(each, identity, declared),
            typeof named === "string" ? List.keeps(named, author) : undefined,
            each,
          ]);
      }
      if (values.length > 0) {
        const items: Item[] = values.map(([value, id]) => ({
          id: id ?? new ItemId(author, counter.next++),
          value,
        }));
        ops.push({ kind: "put", spans, items });
        items.forEach((item, index) => {
          const each = values[index]?.[2] ?? null;
          List.nested(item.id, undefined, declared, each, ops);
          news.push([item.id, each]);
        });
      }
      at = end;
    }
    if (identity === "id")
      written.forEach((each, index) => {
        const item =
          index < prefix
            ? whole[index]?.[1]
            : index >= written.length - suffix
              ? whole[index + whole.length - written.length]?.[1]
              : itemAt(index - prefix)?.[1];
        if (item !== undefined) List.assigned(item, each, LISTED, ops, declared);
      });
    return ops;
  }

  static #rotation(
    whole: readonly [Span, Item][],
    middle: readonly Value[],
    from: number,
    len: number,
    identity: Identity,
  ): Rotation | undefined {
    if (identity !== "id" || len < 2 || middle.length !== len) return undefined;
    const alike = (at: number, each: Value | undefined): boolean =>
      List.#alike(whole[at]?.[1] ?? unitemed(), each ?? null, identity);
    const rest = (skip: number, start: number): boolean => {
      for (let at = 0; at < len - 1; at++)
        if (!alike(from + skip + at, middle[start + at])) return false;
      return true;
    };
    if (alike(from + len - 1, middle[0]) && rest(0, 1)) return "front";
    if (alike(from, middle[len - 1]) && rest(1, 0)) return "back";
    return undefined;
  }

  static #turned(
    whole: readonly [Span, Item][],
    written: readonly Value[],
    turn: Rotation,
    prefix: number,
    suffix: number,
    author: Author,
    tie: Tie,
    counter: Counter,
    router: Router,
    declared: Kind,
  ): Op[] {
    const len = whole.length - prefix - suffix;
    const first = whole[prefix] ?? unturned();
    const last = whole[prefix + len - 1] ?? unturned();
    const [moved, low, high] =
      turn === "front"
        ? [last[1], whole[prefix - 1]?.[0], first[0]]
        : [first[1], last[0], whole[whole.length - suffix]?.[0]];
    const made = Mint.run(
      low === undefined ? undefined : Key.char(low.run, low.off),
      high === undefined ? undefined : Key.char(high.run, high.off),
      1,
      author,
      tie,
      counter,
      router,
    );
    const ops: Op[] = [
      { kind: "move", id: moved.id, spans: [{ run: made.run, off: made.off, len: 1 }] },
    ];
    const end = written.length - suffix;
    written.forEach((each, index) => {
      const item =
        index < prefix || index >= end
          ? whole[index < prefix ? index : index + whole.length - written.length]?.[1]
          : turn === "front"
            ? index === prefix
              ? moved
              : whole[index - 1]?.[1]
            : index === end - 1
              ? moved
              : whole[index + 1]?.[1];
      if (item !== undefined) List.assigned(item, each, LISTED, ops, declared);
    });
    return ops;
  }

  static assigned(
    this: void,
    item: Item,
    now: Value,
    placing: readonly string[],
    ops: Op[],
    declared: Kind = PLAIN,
  ): void {
    List.nested(item.id, item.keyed, declared, now, ops);
    const was = Plain.object(item.value);
    const next = Plain.object(now);
    if (was === undefined || next === undefined) {
      if (Plain.equal(item.value, now)) return;
      throw new EmbeddedInvalidArgumentError("a list item matched by _id that is not an object");
    }
    const keys = [
      ...new Set([
        ...Object.keys(was),
        ...Object.keys(next).filter(
          (key) => !placing.includes(key) && fieldKind(declared, key) === undefined,
        ),
      ]),
    ].sort(Plain.compare);
    for (const key of keys) {
      const [old, value] = [was[key], next[key]];
      if (value !== undefined) {
        if (old === undefined || !Plain.equal(old, value))
          ops.push({ kind: "set", id: item.id, key, value, spans: [] });
      } else if (old !== undefined)
        ops.push({ kind: "set", id: item.id, key, value: undefined, spans: [] });
    }
  }

  /** {@link ResetIds} */
  static remint(
    this: void,
    chunks: readonly Chunk[],
    author: Author,
    counter: Counter,
    bound: Bound,
    next: Next,
    version: number,
  ): [Index, Ids[]] {
    for (const chunk of chunks)
      for (const item of chunk.items ?? itemless())
        if (item.id.author.order(author) === 0)
          counter.next = Math.max(counter.next, item.id.counter + 1);
    const entries: Placed[] = [];
    for (const chunk of chunks) {
      const items = chunk.items ?? itemless();
      let index = 0;
      for (const seg of chunk.text.segs)
        for (let at = 0; at < seg.len; at++) {
          const item = items[index] ?? unitemed();
          const id = new ItemId(author, counter.next++);
          items[index++] = item instanceof Parcel ? item.named(id) : { id, value: item.value };
          entries.push({ id, run: seg.run, off: seg.off + at, node: undefined });
        }
      if (index !== items.length) unitemed();
    }
    return List.index(entries, bound, next, version, new ItemId(author, counter.next));
  }

  static index(
    this: void,
    entries: readonly Placed[],
    bound: Bound,
    next: Next,
    version: number,
    empty: ItemId,
  ): [Index, Ids[]] {
    const built = new Built(bound, next, version);
    for (const placed of entries) built.place(placed);
    built.close(empty);
    return [new Index(built.shelves), built.ids];
  }
}

class Built {
  readonly shelves: Shelf[] = [];
  readonly ids: Ids[] = [];
  #entries: Placed[] = [];
  #bytes = 0;

  constructor(
    readonly bound: Bound,
    readonly next: Next,
    readonly version: number,
  ) {}

  place(placed: Placed): void {
    let size = Built.#spelled(placed, this.#entries[this.#entries.length - 1]);
    const count = Bytes.width(this.#entries.length + 1);
    if (this.#entries.length > 0 && 2 + count + this.#bytes + size > this.bound.bytes) {
      this.close(placed.id);
      size = Built.#spelled(placed, undefined);
    }
    this.#bytes += size;
    this.#entries.push(placed);
  }

  close(empty: ItemId): void {
    this.next.inc += 1;
    const entries = this.#entries;
    this.#entries = [];
    this.#bytes = 0;
    const number = this.next.inc;
    this.shelves.push({
      number,
      first: entries[0]?.id ?? empty,
      version: this.version,
      entries: entries.length,
    });
    this.ids.push(new Ids(number, entries));
  }

  static #spelled(this: void, placed: Placed, prev: Placed | undefined): number {
    const out = new Bytes();
    Ids.place(out, placed, prev, new Names(0, 1, undefined, true));
    return out.finish().length;
  }
}

const itemless = (): never => {
  throw new EmbeddedInvariantError("sequence: a reset's ids for a chunk that holds no items");
};

const unturned = (): never => {
  throw new EmbeddedInvariantError("sequence: a moved list's middle past its view");
};

const unitemed = (): never => {
  throw new EmbeddedInvariantError("sequence: a chunk's items apart from its keys");
};
