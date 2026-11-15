/**
 * The TypeScript half of the chunk core's parity (`crates/bench/src/merge/chunk.rs` is the Rust
 * half, `crates/bench/src/merge/chunk/world.rs` the same harness): `search <seeds> [control]` runs
 * k4fix.md's adversarial search over every config and prints one line each, with a digest of every
 * seed's final chunks and router; `codec` prints seeded chunks, rows and answers in hex. Every line
 * must match the Rust core's.
 */
import type { Value } from "convex/values";

import { Hex } from "../../src/lib/digest";
import { EmbeddedInvariantError, errorMessage } from "../../src/lib/error";
import { Writer as Bytes } from "../../src/lib/writer";
import { Writer } from "../../src/sequence/id";
import { Chunk } from "../../src/sequence/chunk/codec";
import { type Bound, type Chunks, Fold } from "../../src/sequence/chunk/fold";
import { Author, Element, type Inc, Key, type Run, Runs } from "../../src/sequence/chunk/key";
import { KeyMaps } from "../../src/sequence/chunk/map";
import { Marks, type Stretch } from "../../src/sequence/chunk/marks";
import { type Counter, Mint } from "../../src/sequence/chunk/mint";
import { Answer, type Op, Row } from "../../src/sequence/chunk/op";
import { type Entry, Router } from "../../src/sequence/chunk/router";
import { Writers } from "../../src/sequence/chunk/writers";
import { Scalars, Seg, type Span, Text } from "../../src/sequence/chunk/text";

/** k4fix's seeded generator, the same in both ports. */
class Random {
  constructor(private state: number) {}

  next(): number {
    this.state = (this.state + 0x6d2b79f5) >>> 0;
    let t = this.state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  }

  below(n: number): number {
    return Math.floor(this.next() * n);
  }
}

const idChar = (id: number): string => {
  const code = id + 0x100;
  return String.fromCodePoint(code >= 0xd800 ? code + 0x800 : code);
};

const charId = (c: string): number => {
  const code = c.codePointAt(0) ?? 0;
  return (code >= 0xe000 ? code - 0x800 : code) - 0x100;
};

const writer = (index: number): Writer => Writer.replica(`chunk writer ${index}`);

const runKey = (run: Run): string =>
  run
    .map((element) =>
      element.kind === "at"
        ? `a${element.position}w${element.author.who}${element.author.minter}`
        : element.kind === "off"
          ? `o${element.off}`
          : `${element.kind}${element.inc}`,
    )
    .join(",");

interface Rec {
  readonly id: number;
  readonly writer: Writer;
  ops: Op[];
  readonly ins: number[];
  readonly del: number[];
  sent: boolean;
}

class Store implements Chunks {
  readonly chunks = new Map<Inc, Chunk>();
  reads = 0;

  read(inc: Inc): Chunk {
    this.reads += 1;
    const chunk = this.chunks.get(inc);
    if (chunk === undefined) throw new EmbeddedInvariantError(`chunk ${inc}`);
    return chunk.clone();
  }
}

class Container {
  router: Router;
  readonly store = new Store();
  readonly maps = new KeyMaps();
  readonly next = { inc: 1 };
  version = 1;
  rekeys = 0;
  byLevels = 0;
  translated = 0;

  constructor(
    seed: string,
    readonly bound: Bound,
    readonly append: boolean,
  ) {
    const segs = seed.length === 0 ? [] : [Seg.of([Element.inc(1)], 0, seed)];
    const chunk = new Chunk(1, new Text(segs));
    this.store.chunks.set(1, chunk);
    this.router = new Router([{ inc: 1, version: 0, chars: chunk.text.chars }]);
  }

  /** One fold, giving each record's writer an index in the field's dictionary `writers` at its
   * first record. */
  fold(records: readonly (readonly [Writer, readonly Op[]])[], writers: Writers): void {
    const owns = records.map(([writer]) => writers.admit(writer));
    const fold = new Fold("text", this.router.clone(), this.maps, this.store);
    records.forEach(([, ops], at) => {
      for (const op of ops) fold.step(op, owns[at] ?? 0);
    });
    const folded = fold.finish(this.bound, this.next, this.version);
    this.translated += folded.translated;
    this.rekeys += folded.maps.length;
    const before = new Set(this.router.entries.map((entry) => entry.inc));
    this.byLevels += folded.byLevels;
    for (const chunk of folded.chunks) this.store.chunks.set(chunk.inc, chunk);
    for (const map of folded.maps) {
      this.store.chunks.delete(map.inc);
      this.maps.insert(map);
    }
    if (this.append) {
      const entries = folded.router.entries;
      this.router = new Router([
        ...entries.filter((entry) => before.has(entry.inc)),
        ...entries.filter((entry) => !before.has(entry.inc)),
      ]);
    } else this.router = folded.router;
    this.version += 1;
  }

  head(): Text {
    const segs: Seg[] = [];
    for (const entry of this.router.entries) {
      const chunk = this.store.chunks.get(entry.inc);
      if (chunk !== undefined)
        for (const seg of chunk.text.segs) segs.push(new Seg(seg.run, seg.off, seg.len, seg.text));
    }
    return new Text(segs);
  }

  digest(hash: { value: number }): number {
    const out = new Bytes();
    this.router.write(out);
    const parts: Uint8Array[] = [out.finish()];
    let bytes = 0;
    for (const entry of this.router.entries) {
      const chunk = this.store.chunks.get(entry.inc);
      if (chunk === undefined) continue;
      const encoded = chunk.encode();
      bytes += encoded.length;
      parts.push(encoded);
    }
    for (const part of parts)
      for (const byte of part) hash.value = Math.imul(hash.value ^ byte, 0x01000193) >>> 0;
    return bytes;
  }
}

const translate = (
  maps: KeyMaps,
  ops: readonly Op[],
  upto: number,
  own: number | undefined,
): [Span[], Seg[]] => {
  const read = new Set<Inc>();
  const held = (span: Span): Span =>
    own === undefined ? span : { run: Runs.resolve(span.run, own), off: span.off, len: span.len };
  const dels: Span[] = [];
  const ins: Seg[] = [];
  for (const op of ops) {
    if (op.kind === "delete")
      for (const span of op.spans) dels.push(...maps.current(held(span), upto, read));
    else if (op.kind === "insert") {
      let rest = op.text;
      for (const span of op.spans)
        for (const piece of maps.current(held(span), upto, read)) {
          const cut = Scalars.unit(rest, piece.len);
          ins.push(Seg.of(piece.run, piece.off, rest.slice(0, cut)));
          rest = rest.slice(cut);
        }
    } else throw new EmbeddedInvariantError("marks are not in this harness");
  }
  return [dels, ins];
};

class World {
  readonly field: Container;
  readonly writers = new Writers();
  rows: Rec[] = [];
  readonly folded = new Set<number>();
  readonly applied: Rec[] = [];
  readonly snapshots: string[] = [];
  readonly seedIds: number[] = [];
  nextId = 0;
  nextRec = 0;
  sentDeepest = 0;

  constructor(
    seedLen: number,
    bound: Bound,
    readonly random: Random,
    readonly refuse: number,
    append: boolean,
  ) {
    let seed = "";
    for (let at = 0; at < seedLen; at++) {
      this.seedIds.push(this.nextId);
      seed += idChar(this.nextId);
      this.nextId += 1;
    }
    this.field = new Container(seed, bound, append);
  }

  fold(): void {
    const rows = this.rows;
    this.rows = [];
    this.field.fold(
      rows.map((rec) => [rec.writer, rec.ops] as const),
      this.writers,
    );
    for (const rec of rows) {
      this.folded.add(rec.id);
      this.applied.push(rec);
    }
    this.snapshots.push(this.field.head().render());
  }
}

const joined = (spans: Span[], char: Span): void => {
  const last = spans[spans.length - 1];
  if (last !== undefined && Runs.equal(last.run, char.run) && last.off + last.len === char.off)
    spans[spans.length - 1] = { run: last.run, off: last.off, len: last.len + 1 };
  else spans.push({ run: char.run, off: char.off, len: 1 });
};

const keyOf = (span: Span | undefined): Key | undefined =>
  span === undefined ? undefined : Key.char(span.run, span.off);

class Dev {
  readonly writer: Writer;
  /** Its index in the field's dictionary, once a check read it. */
  index: number | undefined;
  readonly chars: Counter = { next: 1 };
  head: Text;
  router: Router;
  since: number;
  pending: Rec[] = [];
  #seen: [Text, number] | undefined;
  offline = false;

  constructor(index: number, world: World) {
    this.writer = writer(index);
    this.head = world.field.head();
    this.router = world.field.router.clone();
    this.since = world.field.version;
  }

  get author(): Author {
    return Author.device(this.index ?? "own");
  }

  view(world: World): Text {
    let [text, count] = this.#seen ?? [this.head.clone(), 0];
    for (; count < this.pending.length; count++) {
      const rec = this.pending[count];
      if (rec === undefined) continue;
      const [dels, ins] = translate(world.field.maps, rec.ops, this.since, this.index);
      for (const span of dels) text.strike(this.router, span);
      for (const seg of ins) text.place(this.router, seg);
    }
    this.#seen = [text, count];
    return text;
  }

  #snap(world: World): void {
    world.snapshots.push(this.view(world).render());
  }

  len(world: World): number {
    return this.view(world).chars;
  }

  kind(world: World, pos: number, len: number): void {
    const view = this.view(world);
    const p = Math.min(pos, view.chars);
    const left = p > 0 ? view.at(p - 1) : undefined;
    const right = view.at(p);
    const ids: number[] = [];
    let text = "";
    for (let at = 0; at < len; at++) {
      ids.push(world.nextId);
      text += idChar(world.nextId);
      world.nextId += 1;
    }
    const made = Mint.run(keyOf(left), keyOf(right), len, this.author, this.chars, this.router);
    this.pending.push({
      id: world.nextRec++,
      writer: this.writer,
      ops: [{ kind: "insert", spans: [{ run: made.run, off: made.off, len }], text }],
      ins: ids,
      del: [],
      sent: false,
    });
    this.#snap(world);
  }

  erase(world: World, pos: number, len: number): void {
    const view = this.view(world);
    const n = view.chars;
    if (pos >= n) return;
    const take = Math.min(len, n - pos);
    const rendered = Array.from(view.render());
    const spans: Span[] = [];
    const ids: number[] = [];
    for (let at = pos; at < pos + take; at++) {
      const char = view.at(at);
      if (char === undefined) continue;
      const c = rendered[at];
      if (c !== undefined) ids.push(charId(c));
      joined(spans, char);
    }
    this.pending.push({
      id: world.nextRec++,
      writer: this.writer,
      ops: [{ kind: "delete", spans }],
      ins: [],
      del: ids,
      sent: false,
    });
    this.#snap(world);
  }

  send(world: World, max: number): void {
    let n = 0;
    let index = 0;
    while (index < this.pending.length) {
      const rec = this.pending[index];
      if (rec === undefined) break;
      if (rec.sent) {
        index += 1;
        continue;
      }
      if (n >= max) break;
      n += 1;
      if (world.random.next() < world.refuse) {
        this.pending.splice(index, 1);
        this.#seen = undefined;
        continue;
      }
      rec.sent = true;
      for (const op of rec.ops)
        for (const span of op.spans)
          world.sentDeepest = Math.max(world.sentDeepest, Runs.levels(span.run));
      world.rows.push({ ...rec, ops: [...rec.ops] });
      index += 1;
    }
    this.#snap(world);
  }

  sync(world: World): void {
    this.head = world.field.head();
    this.router = world.field.router.clone();
    this.since = world.field.version;
    this.index ??= world.writers.get(this.writer);
    this.pending = this.pending.filter((rec) => !world.folded.has(rec.id));
    this.#seen = undefined;
    this.#remint(world);
    this.#snap(world);
  }

  /** Fix 3: every unsent record is minted again in the head's keys; a record in flight keeps the
   * keys it was sent in. */
  #remint(world: World): void {
    const maps = world.field.maps;
    const esc = this.head.clone();
    const fresh = this.head.clone();
    const now = new Map<string, Span>();
    for (const rec of this.pending) {
      const [dels, ins] = translate(maps, rec.ops, this.since, this.index);
      if (rec.sent) {
        for (const span of dels) {
          esc.strike(this.router, span);
          fresh.strike(this.router, span);
        }
        for (const seg of ins) {
          esc.place(this.router, new Seg(seg.run, seg.off, seg.len, seg.text));
          fresh.place(this.router, seg);
        }
        continue;
      }
      const spans: Span[] = [];
      for (const span of dels) {
        esc.strike(this.router, span);
        for (let k = 0; k < span.len; k++) {
          const off = span.off + k;
          joined(spans, now.get(`${runKey(span.run)}|${off}`) ?? { run: span.run, off, len: 1 });
        }
      }
      for (const span of spans) fresh.strike(this.router, span);
      const ops: Op[] = [];
      if (spans.length > 0) ops.push({ kind: "delete", spans });
      const first = ins[0];
      if (first !== undefined) {
        for (const seg of ins) esc.place(this.router, new Seg(seg.run, seg.off, seg.len, seg.text));
        const at = esc.position(this.router, Key.char(first.run, first.off));
        const text = ins.map((seg) => seg.text).join("");
        const len = Scalars.count(text);
        const left = at > 0 ? fresh.at(at - 1) : undefined;
        const right = fresh.at(at);
        const made = Mint.run(keyOf(left), keyOf(right), len, this.author, this.chars, this.router);
        fresh.place(this.router, Seg.of(made.run, made.off, text));
        let k = 0;
        for (const seg of ins)
          for (let j = 0; j < seg.len; j++) {
            now.set(`${runKey(seg.run)}|${seg.off + j}`, {
              run: made.run,
              off: made.off + k,
              len: 1,
            });
            k += 1;
          }
        ops.push({ kind: "insert", spans: [{ run: made.run, off: made.off, len }], text });
      }
      rec.ops = ops;
    }
    if (esc.render() !== fresh.render())
      throw new EmbeddedInvariantError(
        "remint: the re-minted view differs from the translated one",
      );
  }
}

interface Checked {
  readonly converged: boolean;
  readonly dup: number;
  readonly lost: number;
  readonly extra: number;
  readonly inversions: number;
}

const check = (world: World, devices: readonly Dev[]): Checked => {
  const text = world.field.head().render();
  const pos = new Map<number, number>();
  let dup = 0;
  let index = 0;
  for (const c of text) {
    if (pos.has(charId(c))) dup += 1;
    pos.set(charId(c), index++);
  }
  const expected = new Set(world.seedIds);
  for (const rec of world.applied) for (const id of rec.ins) expected.add(id);
  for (const rec of world.applied) for (const id of rec.del) expected.delete(id);
  let lost = 0;
  for (const id of expected) if (!pos.has(id)) lost += 1;
  let extra = 0;
  for (const id of pos.keys()) if (!expected.has(id)) extra += 1;
  let inversions = 0;
  for (const snap of world.snapshots) {
    let prev: number | undefined;
    for (const c of snap) {
      const at = pos.get(charId(c));
      if (at === undefined) continue;
      if (prev !== undefined && at < prev) inversions += 1;
      prev = at;
    }
  }
  let converged = true;
  for (const device of devices)
    converged &&= device.pending.length === 0 && device.view(world).render() === text;
  return { converged, dup, lost, extra, inversions };
};

type Shape = "any" | "nest" | "prepend";

interface Config {
  readonly name: string;
  readonly devices: number;
  readonly steps: number;
  readonly runs: number;
  readonly bytes: number;
  readonly refuse: number;
  readonly maxIns: number;
  readonly maxDel: number;
  readonly seedLen: number;
  readonly shape: Shape;
}

const NONE = Number.MAX_SAFE_INTEGER;

const config = (
  name: string,
  devices: number,
  steps: number,
  runs: number,
  bytes: number,
  refuse: number,
  [maxIns, maxDel]: readonly [number, number],
  seedLen: number,
  shape: Shape,
): Config => ({ name, devices, steps, runs, bytes, refuse, maxIns, maxDel, seedLen, shape });

const CONFIGS: readonly Config[] = [
  config("single-char edits", 3, 120, 3, 96, 0.0, [1, 1], 6, "any"),
  config("single-char edits, refusals", 4, 160, 3, 96, 0.15, [1, 1], 6, "any"),
  config("multi-char inserts, single deletes", 3, 120, 3, 96, 0.1, [4, 1], 6, "any"),
  config("multi-char inserts and deletes", 3, 120, 3, 96, 0.1, [4, 4], 6, "any"),
  config("multi-char, run bound only", 4, 200, 4, NONE, 0.1, [3, 3], 8, "any"),
  config("multi-char, size bound only", 4, 200, NONE, 80, 0.1, [3, 3], 8, "any"),
  config("deep: 5 devices, 400 steps, runs 2", 5, 400, 2, NONE, 0.1, [3, 3], 4, "any"),
  config("deep: 5 devices, 400 steps, bytes 64", 5, 400, NONE, 64, 0.1, [3, 3], 4, "any"),
  config("deep: 2 devices, 600 steps, runs 3 and bytes 120", 2, 600, 3, 120, 0.2, [5, 5], 4, "any"),
  config("deep: single-char, 6 devices, 500 steps, runs 2", 6, 500, 2, 64, 0.1, [1, 1], 4, "any"),
  config("nest-then-delete: 4 devices, 400 steps, runs 3", 4, 400, 3, NONE, 0.1, [2, 3], 4, "nest"),
  config(
    "nest-then-delete: 3 devices, 400 steps, bytes 80",
    3,
    400,
    NONE,
    80,
    0.1,
    [2, 3],
    4,
    "nest",
  ),
  config(
    "prepend-at-top: 3 devices, 1,500 steps, bytes 64",
    3,
    1500,
    NONE,
    64,
    0.05,
    [4, 2],
    4,
    "prepend",
  ),
  config(
    "prepend-at-top: 4 devices, 1,500 steps, runs 2",
    4,
    1500,
    2,
    96,
    0.05,
    [4, 2],
    4,
    "prepend",
  ),
];

const fuzz = (seed: number, o: Config, append: boolean): { world: World; checked: Checked } => {
  const world = new World(
    o.seedLen,
    { bytes: o.bytes, chars: NONE, runs: o.runs },
    new Random(seed),
    o.refuse,
    append,
  );
  const devices = Array.from({ length: o.devices }, (_, index) => new Dev(index + 1, world));
  const carets = devices.map(() => 0);
  for (let step = 0; step < o.steps; step++) {
    const which = world.random.below(devices.length);
    const d = devices[which];
    if (d === undefined) continue;
    const roll = world.random.next();
    if (o.shape === "nest" && roll < 0.55) {
      const n = d.len(world);
      const at = Math.min(carets[which] ?? 0, n);
      const inside = at > 0 && at < n;
      if (roll < 0.3 || n < 3) {
        d.kind(world, inside ? at : world.random.below(n + 1), 2);
        carets[which] = (inside ? at : 0) + 1;
      } else if (roll < 0.45) d.erase(world, Math.max(at - 2, 0), 1);
      else d.erase(world, Math.min(n - 1, at + 1), 1 + world.random.below(o.maxDel));
    } else if (o.shape === "prepend" && roll < 0.55) {
      if (roll < 0.45) d.kind(world, 0, 1 + world.random.below(o.maxIns));
      else {
        const n = d.len(world);
        const pos = world.random.below(n + 1);
        d.erase(world, pos, 1 + world.random.below(o.maxDel));
      }
    } else if (roll < 0.35) {
      const n = d.len(world);
      const pos = world.random.below(n + 1);
      d.kind(world, pos, 1 + world.random.below(o.maxIns));
    } else if (roll < 0.55) {
      const n = d.len(world);
      const pos = world.random.below(n + 1);
      d.erase(world, pos, 1 + world.random.below(o.maxDel));
    } else if (roll < 0.7) {
      if (!d.offline) d.send(world, 1 + world.random.below(4));
    } else if (roll < 0.82) world.fold();
    else if (roll < 0.95) {
      if (!d.offline) d.sync(world);
    } else d.offline = !d.offline;
  }
  for (const d of devices) d.offline = false;
  for (let round = 0; round < 1000; round++) {
    if (devices.every((d) => d.pending.length === 0)) break;
    for (const d of devices) d.send(world, NONE);
    world.fold();
    for (const d of devices) d.sync(world);
  }
  world.fold();
  for (const d of devices) d.sync(world);
  return { world, checked: check(world, devices) };
};

const search = (o: Config, seeds: number, append: boolean): Record<string, unknown> => {
  let failures = 0;
  let threw = 0;
  let first: string | null = null;
  const kinds = { converged: 0, dup: 0, lost: 0, extra: 0, inversions: 0 };
  let [rekeys, byLevels, most, applied, sentDeepest, translated, bytes] = [0, 0, 0, 0, 0, 0, 0];
  const hash = { value: 0x811c9dc5 };
  for (let seed = 1; seed <= seeds; seed++) {
    let ran: { world: World; checked: Checked };
    try {
      ran = fuzz(seed, o, append);
    } catch (error) {
      threw += 1;
      failures += 1;
      first ??= `seed ${seed}: ${errorMessage(error)}`;
      continue;
    }
    const field = ran.world.field;
    rekeys += field.rekeys;
    byLevels += field.byLevels;
    most = Math.max(most, field.rekeys);
    translated += field.translated;
    applied += ran.world.applied.length;
    sentDeepest = Math.max(sentDeepest, ran.world.sentDeepest);
    bytes += field.digest(hash);
    const c = ran.checked;
    if (!c.converged || c.dup > 0 || c.lost > 0 || c.extra > 0 || c.inversions > 0) {
      failures += 1;
      first ??= `seed ${seed}`;
      kinds.converged += c.converged ? 0 : 1;
      kinds.dup += c.dup > 0 ? 1 : 0;
      kinds.lost += c.lost > 0 ? 1 : 0;
      kinds.extra += c.extra > 0 ? 1 : 0;
      kinds.inversions += c.inversions > 0 ? 1 : 0;
    }
  }
  return {
    search: o.name,
    control: append,
    seeds,
    failures,
    kinds,
    threw,
    first,
    rekeys,
    rekeysByLevelsOnly: byLevels,
    mostRekeysInARun: most,
    appliedRecords: applied,
    deepestKeySent: sentDeepest,
    mapsTranslatedThrough: translated,
    finalChunkBytes: bytes,
    digest: hash.value.toString(16).padStart(8, "0"),
  };
};

const KEYS = ["bold", "italic", "link"] as const;

const shuffle = <T>(r: Random, items: T[]): void => {
  for (let at = items.length - 1; at >= 1; at--) {
    const other = r.below(at + 1);
    const a = items[at];
    const b = items[other];
    if (a === undefined || b === undefined) continue;
    items[at] = b;
    items[other] = a;
  }
};

const typed = (r: Random, router: Router): Text => {
  const text = new Text([Seg.of([Element.inc(1)], 0, "seed")]);
  const counters: Counter[] = Array.from({ length: 8 }, () => ({ next: 1 }));
  for (let step = 0, steps = r.below(24); step < steps; step++) {
    const who = r.below(4);
    const deployed = r.next() < 0.25;
    const author = deployed ? Author.deployment(who * 40) : Author.device(who * 40);
    const counter = counters[who + (deployed ? 4 : 0)] ?? { next: 1 };
    const n = text.chars;
    const pos = r.below(n + 1);
    const len = 1 + r.below(3);
    const left = pos > 0 ? text.at(pos - 1) : undefined;
    const made = Mint.run(keyOf(left), keyOf(text.at(pos)), len, author, counter, router);
    let letters = "";
    for (let at = 0; at < len; at++) letters += String.fromCharCode(97 + ((pos + at) % 26));
    text.place(router, Seg.of(made.run, made.off, letters));
  }
  return text;
};

const stretches = (r: Random, chars: number): Stretch[] => {
  const held: Stretch[] = [];
  for (let step = 0, steps = r.below(6); step < steps; step++) {
    const start = r.below(chars);
    const len = 1 + r.below(Math.min(5, chars - start));
    const key = KEYS[r.below(KEYS.length)] ?? "bold";
    const value: Value = key === "link" ? `https://${r.below(3)}` : true;
    const overlaps = held.some(
      (each) => each.key === key && each.start < start + len && start < each.start + each.len,
    );
    if (!overlaps) held.push({ start, len, key, value });
  }
  return held;
};

const split = (r: Random, held: readonly Stretch[]): Stretch[] => {
  const pieces: Stretch[] = [];
  for (const stretch of held) {
    let start = stretch.start;
    const end = stretch.start + stretch.len;
    while (start < end) {
      const len = 1 + r.below(end - start);
      pieces.push({ start, len, key: stretch.key, value: stretch.value });
      start += len;
    }
  }
  shuffle(r, pieces);
  return pieces;
};

const spans = (r: Random, text: Text): Span[] => {
  const out: Span[] = [];
  for (let step = 0, steps = 1 + r.below(3); step < steps; step++) {
    const span = text.at(r.below(text.chars));
    if (
      span !== undefined &&
      !out.some((each) => Runs.equal(each.run, span.run) && each.off === span.off)
    )
      out.push(span);
  }
  shuffle(r, out);
  return out;
};

const same = (a: Uint8Array, b: Uint8Array): boolean => Hex.encode(a) === Hex.encode(b);

const codecLine = (seed: number): Record<string, unknown> => {
  const r = new Random(seed);
  const router = new Router([{ inc: 1, version: 1, chars: 0 }]);
  const text = typed(r, router);
  const held = stretches(r, text.chars);
  const bytes = new Chunk(1, text, new Marks(split(r, held))).encode();
  if (!same(new Chunk(1, text, new Marks(held)).encode(), bytes))
    throw new EmbeddedInvariantError(`seed ${seed}: split stretches spelled apart from whole ones`);
  if (!same(Chunk.decode(bytes, 1).encode(), bytes))
    throw new EmbeddedInvariantError(`seed ${seed}: a chunk read back spelled apart`);
  const marked = spans(r, text).reverse();
  const at = r.below(text.chars + 1);
  const len = 1 + r.below(3);
  const left = at > 0 ? text.at(at - 1) : undefined;
  const made = Mint.run(
    keyOf(left),
    keyOf(text.at(at)),
    len,
    Author.device("own"),
    { next: 1 },
    router,
  );
  const inserted: Span[] = [{ run: made.run, off: made.off, len }];
  const deleted = spans(r, text);
  const ops: Op[] = [
    { kind: "delete", spans: deleted },
    { kind: "mark", key: "bold", value: r.next() < 0.5 ? true : undefined, spans: marked },
    {
      kind: "insert",
      text: "x".repeat(inserted.reduce((sum, span) => sum + span.len, 0)),
      spans: inserted,
    },
  ];
  const row = new Row(ops).encode();
  if (!same(new Row(Row.decode(row).ops).encode(), row))
    throw new EmbeddedInvariantError(`seed ${seed}: a row read back apart`);
  const entries: Entry[] = [
    { inc: 1, version: seed, chars: text.chars },
    { inc: 3, version: seed + 1, chars: 0 },
  ];
  const answer = new Answer(
    [
      { counter: seed, ops },
      { counter: -seed, ops: [] },
    ],
    entries,
  ).encode();
  if (!same(Answer.decode(answer).encode(), answer))
    throw new EmbeddedInvariantError(`seed ${seed}: an answer read back apart`);
  return {
    codec: seed,
    chars: text.chars,
    stretches: held.length,
    markBytes: bytes.length - new Chunk(1, text).encode().length + 1,
    chunk: Hex.encode(bytes),
    row: Hex.encode(row),
    answer: Hex.encode(answer),
  };
};

export class ChunkParity {
  /** Prints the lines; false when a non-control search failed or a control found nothing. */
  static run(this: void, args: readonly string[]): boolean {
    const [command, seeds = "0", flag] = args;
    if (command === "codec") {
      for (let seed = 1; seed <= 64; seed++)
        process.stdout.write(`${JSON.stringify(codecLine(seed))}\n`);
      return true;
    }
    const control = flag === "control";
    let failed = 0;
    for (const o of CONFIGS) {
      const line = search(o, Number(seeds), control);
      failed += Number(line.failures);
      process.stdout.write(`${JSON.stringify(line)}\n`);
    }
    return control ? failed > 0 : failed === 0;
  }
}
