import { Node } from "./node";
import { type Assigned, type Hung, type Kept, type Placed, type Then } from "./items";
import { ItemId } from "./items";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Glossary } from "./codec";
import { indexed, type Names } from "./names";
import { type Inc } from "./key";
import { Rank } from "./rank";
import { Values } from "../values";

export class Ids {
  constructor(
    readonly number: Inc,
    public entries: Placed[],
    public kept: Kept[] = [],
    public sets: Assigned[] = [],
  ) {}

  #assignedAt(id: ItemId, key: string): readonly [boolean, number] {
    let [lo, hi] = [0, this.sets.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const set = this.sets[mid];
      if (set === undefined) break;
      const order = set.id.order(id) || Values.compare(set.key, key);
      if (order === 0) return [true, mid];
      if (order < 0) lo = mid + 1;
      else hi = mid;
    }
    return [false, lo];
  }

  assigned(id: ItemId, key: string): Rank | undefined {
    const [found, at] = this.#assignedAt(id, key);
    return found ? this.sets[at]?.rank : undefined;
  }

  assign(id: ItemId, key: string, rank: Rank): void {
    const [found, at] = this.#assignedAt(id, key);
    this.sets.splice(at, found ? 1 : 0, { id, key, rank });
  }

  #sought(id: ItemId): readonly [boolean, number] {
    let [lo, hi] = [0, this.kept.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const kept = this.kept[mid];
      if (kept === undefined) break;
      const order = kept.id.order(id);
      if (order === 0) return [true, mid];
      if (order < 0) lo = mid + 1;
      else hi = mid;
    }
    return [false, lo];
  }

  awaits(id: ItemId): Kept | undefined {
    const [found, at] = this.#sought(id);
    return found ? this.kept[at] : undefined;
  }

  keep(kept: Kept): void {
    const [found, at] = this.#sought(kept.id);
    this.kept.splice(at, found ? 1 : 0, kept);
  }

  met(id: ItemId): Kept | undefined {
    const [found, at] = this.#sought(id);
    return found ? this.kept.splice(at, 1)[0] : undefined;
  }

  #search(id: ItemId): readonly [boolean, number] {
    let [lo, hi] = [0, this.entries.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const entry = this.entries[mid];
      if (entry === undefined) break;
      const order = entry.id.order(id);
      if (order === 0) return [true, mid];
      if (order < 0) lo = mid + 1;
      else hi = mid;
    }
    return [false, lo];
  }

  get(id: ItemId): Placed | undefined {
    const [found, at] = this.#search(id);
    return found ? this.entries[at] : undefined;
  }

  set(placed: Placed): void {
    const [found, at] = this.#search(placed.id);
    this.entries.splice(at, found ? 1 : 0, placed);
  }

  remove(id: ItemId): void {
    const [found, at] = this.#search(id);
    if (found) this.entries.splice(at, 1);
    const lo = this.sets.findIndex((set) => set.id.order(id) >= 0);
    if (lo < 0) return;
    let hi = lo;
    while (this.sets[hi]?.id.order(id) === 0) hi++;
    this.sets.splice(lo, hi - lo);
  }

  write(out: Bytes): void {
    out.bool(this.entries[0]?.node !== undefined);
    out.count(this.entries.length);
    let prev: Placed | undefined;
    const placed = indexed();
    for (const entry of this.entries) {
      Ids.place(out, entry, prev, placed);
      prev = entry;
    }
    out.count(this.kept.length);
    const moved = indexed();
    for (const kept of this.kept) {
      kept.id.write(out, indexed());
      const then = kept.after;
      if (then.kind === "drop") out.u32(0);
      if (then.kind === "move") {
        out.u32(then.parent.kind === "list" ? 1 : 2);
        Glossary.run(out, then.run, undefined, 0, moved);
        out.i64(then.off);
        if (then.parent.kind !== "list") {
          out.bool(then.parent.kind === "under");
          if (then.parent.kind === "under") then.parent.id.write(out, indexed());
        }
      }
      Ids.#floor(out, kept.rank);
    }
    out.count(this.sets.length);
    for (const set of this.sets) {
      set.id.write(out, indexed());
      out.str(set.key);
      set.rank.write(out);
    }
  }

  static place(
    this: void,
    out: Bytes,
    entry: Placed,
    prev: Placed | undefined,
    names: Names,
  ): void {
    entry.id.write(out, names);
    Glossary.run(out, entry.run, prev?.run, 0, names);
    out.i64(entry.off);
    entry.node?.write(out);
    Ids.#floor(out, entry.floor);
  }

  static #floor(this: void, out: Bytes, floor: Rank | undefined): void {
    out.bool(floor !== undefined);
    floor?.write(out);
  }

  static #floored(this: void, reader: Reader): Rank | undefined {
    return reader.bool() ? Rank.read(reader) : undefined;
  }

  encode(): Uint8Array {
    const out = new Bytes();
    this.write(out);
    return out.finish();
  }

  clone(): Ids {
    return new Ids(
      this.number,
      this.entries.map((entry) =>
        entry.node === undefined ? entry : { ...entry, node: entry.node.clone() },
      ),
      [...this.kept],
      [...this.sets],
    );
  }

  static read(this: void, reader: Reader, number: Inc): Ids {
    const tree = reader.bool();
    const n = reader.count();
    const entries: Placed[] = [];
    const placed = indexed();
    for (let at = 0; at < n; at++) {
      const id = ItemId.read(reader, placed);
      const [run] = Glossary.readRun(reader, entries[entries.length - 1]?.run, [], placed);
      const off = reader.i64();
      const node = tree ? Node.read(reader) : undefined;
      const floor = Ids.#floored(reader);
      entries.push(floor === undefined ? { id, run, off, node } : { id, run, off, node, floor });
    }
    const held = reader.count();
    const kept: Kept[] = [];
    const moved = indexed();
    for (let at = 0; at < held; at++) {
      const id = ItemId.read(reader, indexed());
      const tag = reader.tag(3);
      if (tag === 0) {
        const rank = Ids.#floored(reader);
        kept.push(
          rank === undefined
            ? { id, after: { kind: "drop" } }
            : { id, after: { kind: "drop" }, rank },
        );
        continue;
      }
      const [run] = Glossary.readRun(reader, undefined, [], moved);
      const off = reader.i64();
      const parent: Hung =
        tag !== 2
          ? { kind: "list" }
          : reader.bool()
            ? { kind: "under", id: ItemId.read(reader, indexed()) }
            : { kind: "root" };
      const rank = Ids.#floored(reader);
      const after: Then = { kind: "move", run, off, parent };
      kept.push(rank === undefined ? { id, after } : { id, after, rank });
    }
    const assigned = reader.count();
    const sets: Assigned[] = [];
    for (let at = 0; at < assigned; at++) {
      const id = ItemId.read(reader, indexed());
      const key = reader.str();
      sets.push({ id, key, rank: Rank.read(reader) });
    }
    return new Ids(number, entries, kept, sets);
  }

  static decode(this: void, bytes: Uint8Array, number: Inc): Ids {
    const reader = new Reader(bytes);
    const ids = Ids.read(reader, number);
    reader.finish();
    return ids;
  }
}
