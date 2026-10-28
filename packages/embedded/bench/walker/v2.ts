/**
 * The v2 engine's parity driver (G14), the TypeScript half of
 * `crates/bench/src/merge/parity.rs v2`: a trace's transactions are typed by `writers` devices in
 * turn, each a record resolved on its device's `B` (its canonical copy with its in-flight records
 * folded), and the sequencer places a device's oldest record at the head whenever it holds `k` in
 * flight, after which that device learns the head. Every entry's canonical ops, the head's view
 * root and every device's convergence are printed as one JSON line per trace, so the two ports and
 * the Rust port's WebAssembly build are held to one digest. Beside the head, a `Shadow` places
 * every record as the deployment does, from pages it reopens at seeded batch ends and loads as
 * placement asks; `lazy` counts the ops, roots and text it parted from the head on. A rich replay
 * (`rich`) types the same trace into a rich text and marks a span after every third transaction, by
 * one rule both ports share (`Race.marking`), so the marks are held to the same digests. With
 * `reclaims`, the device about to type every `reclaims`-th transaction is reclaimed first
 * ({@link Aliases}): it takes a fresh writer, which its records in flight move to, and the
 * head (and its shadow) and the device give the fresh writer the old one's frame, so a device
 * reclaimed again chains its writers.
 *
 * A record's seq is its commit ordinal, and a drop takes none: it carries the ordinal of the commit
 * it rides with and applies after it ({@link Ordinal}), so the device whose commit it is
 * learns both together. The checks of ARCHITECTURE.md §5: a cuts pass runs a commit behind every
 * device, so every record sampled at a base is known before the cut at that base: at each cut a
 * shadow folding the interval since the last cut from its pages is compared with the pass's own
 * copy of the head by root (a) and by the pages it persists (d), and the sampled records resolve
 * on `B` read from the cut at their base with their own records folded (b). Collection at seeded
 * positions and none at all must place the same ops (e); a record whose placement exceeds `void`
 * fragments writes nothing (f); every insert the head places is checked against the scan the
 * order's descents replaced (g). What a replay holds is what is live: the log entries some device
 * has yet to learn, the cuts pass's steps and samples a commit behind, and running digests.
 */
import { readFileSync } from "node:fs";

import { Hex } from "../../src/lib/digest";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Writer as Bytes } from "../../src/lib/writer";
import { type Id, Writer } from "../../src/sequence/id";
import type { Change } from "../../src/sequence/op";
import { Collect } from "../../src/sequence/v2/collect";
import { Frame } from "../../src/sequence/v2/frame";
import { FOLD, Integrate } from "../../src/sequence/v2/integrate";
import { Writers } from "../../src/sequence/v2/codec";
import { Mint } from "../../src/sequence/v2/mint";
import { Edit, type EditForm, Op, type OpForm } from "../../src/sequence/v2/ops";
import type { Order, Spot } from "../../src/sequence/v2/order";
import { type Key, Memory, type Nodes, type Page, Pages } from "../../src/sequence/v2/store";
import type { Summary } from "../../src/sequence/v2/summary";
import { Tag } from "../../src/sequence/v2/tag";
import { type Placing, type Roots as Tops, Text } from "../../src/sequence/v2/text";
import { Values } from "../../src/sequence/values";
import { Hashes } from "../../src/sequence/v2/view";
import { Collector, type Dropped } from "./collect";
import { Shadow } from "./lazy";
import type { Ordinal } from "../../../../docs/spec/fields/drops.yaml";
import type { Aliases } from "../../../../docs/spec/sync/reclaim.yaml";

/** When a replay reads the head's root: after every placement, at batch ends (`BATCHES`), or only at the end. */
type Roots = "every" | "batches" | "end";

/** Where the head collects: after every eighth placement, at seeded placements, or never. */
type Policy =
  | { readonly kind: "every" }
  | { readonly kind: "seeded"; readonly seed: bigint }
  | { readonly kind: "never" };

/**
 * How a replay runs: its roots, collection, void limit, (b) sampling and cuts, and whether the
 * head's inserts are checked against the scan (g).
 */
interface Mode {
  readonly roots: Roots;
  readonly policy: Policy;
  readonly void: number | undefined;
  readonly sample: number;
  readonly every: number;
  readonly check: boolean;
}

/** FNV-1a over 32 bits, as the Rust half computes it. */
class Fnv {
  #hash = 0x811c9dc5;

  bytes(bytes: Iterable<number>): void {
    for (const byte of bytes) this.#hash = Math.imul(this.#hash ^ byte, 0x01000193) >>> 0;
  }

  get value(): number {
    return this.#hash;
  }
}

/** A seeded xorshift, as `v2.rs` draws. */
class Random {
  constructor(private state: bigint) {}

  next(): bigint {
    const wide = (1n << 64n) - 1n;
    let value = this.state;
    value ^= (value << 13n) & wide;
    value ^= value >> 7n;
    value ^= (value << 17n) & wide;
    this.state = value;
    return value;
  }

  below(count: number): number {
    return Number(this.next() % BigInt(count));
  }
}

/** A queue whose taken front is let go a slice at a time, so it holds what is still queued. */
class Queue<T> {
  #items: T[] = [];
  #head = 0;

  get length(): number {
    return this.#items.length - this.#head;
  }

  push(item: T): void {
    this.#items.push(item);
  }

  at(index: number): T | undefined {
    return this.#items[this.#head + index];
  }

  shift(): T | undefined {
    const item = this.#items[this.#head];
    if (item === undefined) return undefined;
    this.#head += 1;
    if (this.#head > 1024 && this.#head * 2 > this.#items.length) {
      this.#items = this.#items.slice(this.#head);
      this.#head = 0;
    }
    return item;
  }
}

interface Txn {
  readonly patches: readonly (readonly [number, number, string, unknown?])[];
}

/** A record as its device pushed it. */
interface Rec {
  readonly base: number;
  readonly edits: readonly EditForm[];
}

/**
 * A record's entry, or (writer `-1`) a drop's: the stretches it took out of every view. `ord` is
 * the record's commit ordinal, or the ordinal of the commit a drop rides with.
 */
interface Entry {
  readonly writer: number;
  readonly author: Writer;
  readonly rec: Rec;
  readonly ops: readonly OpForm[];
  readonly drops: readonly Dropped[];
  readonly ord: number;
  readonly voided: boolean;
}

/** One step the head took, as the cuts pass replays it. */
type Step =
  | { readonly kind: "place"; readonly entry: Entry }
  | { readonly kind: "expire"; readonly writer: Writer; readonly pin: number }
  | { readonly kind: "drop"; readonly entry: Entry }
  | { readonly kind: "purge"; readonly floor: number }
  | { readonly kind: "reclaim"; readonly old: Writer; readonly fresh: Writer };

/** A record sampled for (b): its device's base, writer, records in flight, changes and mint clock. */
interface Authored {
  readonly base: number;
  readonly writer: Writer;
  readonly inflight: readonly Rec[];
  readonly changes: readonly Change[];
  readonly clock: number;
  readonly edits: string;
  readonly rendered: string;
}

/** What the cuts pass counted. */
interface Cuts {
  cuts: number;
  cutsParted: number;
  forksParted: number;
  overlays: number;
  overlaysParted: number;
}

/**
 * The roots a replay read: their digest and count, the last, and those read at batch ends, which
 * a replay reading every root is compared with one reading at batch ends by.
 */
interface Read {
  readonly digest: Fnv;
  count: number;
  last: string | undefined;
  readonly batches: (readonly [number, string])[];
}

/** What a replay's root reads leave: the roots read, and its shadow's parts and loads. */
interface Reads {
  readonly read: Read;
  readonly lazy: number;
  readonly loads: number;
}

/**
 * What the head's placements counted: inserts the scan oracle (g) checked, those whose destination
 * parted from the scan's and those on a branch an override shapes; the order-tree nodes the
 * placements' descents stepped onto and the items the scan compared, in all and at most for one;
 * the most own runs (`Order.own`) the head held after a placement; the order reads of the head's
 * placements, and those the checks took.
 */
class Checked {
  indexed = 0;
  parted = 0;
  framed = 0;
  visits = 0;
  most = 0;
  scanned = 0;
  scannedMost = 0;
  ownMost = 0;
  work = 0;
  reads = 0;
}

/**
 * The log as the line reports it, digested as it grows: every entry's ops, drops and edits, and the
 * record entries' ops, edits and ordinals, which (e) compares across collection policies.
 */
class Tally {
  readonly digest = new Fnv();
  readonly edits = new Fnv();
  ops = 0;
  readonly placed = new Fnv();
  readonly placedEdits = new Fnv();
  readonly ords = new Fnv();

  add(entry: Entry): void {
    const record = entry.writer !== -1;
    for (const op of entry.ops) {
      const bytes = new Op([], op).encode();
      this.digest.bytes(bytes);
      if (record) this.placed.bytes(bytes);
      this.ops += 1;
    }
    this.digest.bytes([0xff]);
    for (const [first, len] of entry.drops) {
      this.digest.bytes(first.bytes);
      this.digest.bytes([len >>> 24, (len >>> 16) & 0xff, (len >>> 8) & 0xff, len & 0xff]);
    }
    for (const edit of entry.rec.edits)
      this.edits.bytes(Bytes.encode((out) => new Edit([], edit).write(out, new Writers())));
    this.edits.bytes([0xff]);
    if (record) {
      this.placed.bytes([0xff]);
      this.placedEdits.bytes(unhex(editsHex(entry.rec.edits)) ?? []);
      this.ords.bytes(new TextEncoder().encode(`${entry.ord},`));
    }
  }

  get placements(): string {
    return `${this.placed.value} ${this.placedEdits.value} ${this.ords.value}`;
  }
}

/** Collection runs after every placement whose log position is a multiple of this. */
const COLLECT = 8;

/** The seed of the batch ends at which a replay reads the head's root (`batches`). */
const BATCHES = 0x5eedn;

function scalars(text: string): number {
  let count = 0;
  for (const _ of text) count += 1;
  return count;
}

function unhex(text: string): Uint8Array | undefined {
  if (!/^(?:[0-9a-f]{2})*$/.test(text)) return undefined;
  return Uint8Array.from(text.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));
}

function editsHex(edits: readonly EditForm[]): string {
  return Hex.encode(
    Bytes.encode((out) => {
      for (const edit of edits) new Edit([], edit).write(out, new Writers());
    }),
  );
}

/** A seeded draw for log position `seq`. */
function mixed(seed: bigint, seq: number): bigint {
  const wide = (1n << 64n) - 1n;
  let out = ((seed ^ BigInt(seq)) * 0x9e37_79b9_7f4a_7c15n) & wide;
  out ^= out >> 29n;
  return out;
}

/** `text` with `inflight` folded at `FOLD` on, as their author placed them: its `B`. */
function folded(text: Text, writer: Writer, inflight: readonly Rec[]): void {
  inflight.forEach((rec, at) => {
    const op = { next: 0 };
    for (const edit of rec.edits)
      text.place(
        edit,
        { writer, base: rec.base, pin: 0, seq: FOLD + at, own: true, names: false },
        op,
      );
  });
}

/**
 * The placement the order's descents replaced, kept as the oracle (g) holds them to: from the item
 * after the left origin it passes every item the record could not know that stands in the left
 * origin's subtree, one item at a time. Answers the item before the destination and the items it
 * compared.
 */
function scan(
  order: Order,
  frame: Frame,
  base: number,
  left: Spot | undefined,
): readonly [Id | undefined, number] {
  const total = frame.total;
  const myLeft = left === undefined ? undefined : frame.branch(left.total);
  const start = myLeft === undefined ? 0 : myLeft + 1;
  const mine = myLeft ?? -1;
  let dest = start;
  let at = start;
  let scanned = 0;
  while (at < total) {
    const spot = frame.seek(order, at);
    if (spot === undefined)
      throw new EmbeddedInvariantError("scan: a branch position past the order");
    if (Integrate.absent(spot.run.dropped, base)) {
      at = frame.present(order, at, base);
      continue;
    }
    if (Integrate.known(spot.tag.seq, order.author(spot.run), base, frame.writer)) break;
    scanned += 1;
    const parent = spot.parent;
    let theirs = -1;
    if (parent !== undefined) {
      const held = order.locate(parent);
      if (held === undefined) throw new EmbeddedInvariantError("scan: a parent not held");
      theirs = frame.branch(held.total);
    }
    if (theirs < mine) break;
    at = Math.min(at + spot.run.len - spot.offset, frame.span(at));
    dest = at;
  }
  let pred: Id | undefined;
  if (dest === 0) pred = undefined;
  else if (dest === start && left !== undefined) pred = left.id;
  else pred = order.seek(frame.unbranch(dest - 1))?.id;
  return [pred, scanned];
}

/** One device: its canonical copy, the log position and ordinal it holds, and its records in flight. */
class Device {
  readonly text: Text;
  mint: Mint;
  known = 0;
  ord = 0;
  readonly inflight: Rec[] = [];
  reclaims = 0;

  constructor(
    readonly index: number,
    public writer: Writer,
    rich: boolean,
  ) {
    this.mint = new Mint(writer, 0);
    this.text = rich ? Text.rich(0) : new Text(0);
  }

  overlay(): Text {
    const text = this.text.clone();
    folded(text, this.writer, this.inflight);
    return text;
  }

  /** The pin it would send: its lowest in-flight base, or the ordinal it holds. */
  get pin(): number {
    let pin = this.ord;
    for (const rec of this.inflight) pin = Math.min(pin, rec.base);
    return pin;
  }
}

/** Apply one of the head's steps to `text`. */
function apply(text: Text, step: Step): void {
  if (step.kind === "place") {
    const entry = step.entry;
    const op = { next: 0 };
    for (const edit of entry.rec.edits)
      text.place(
        edit,
        {
          writer: entry.author,
          base: entry.rec.base,
          pin: 0,
          seq: entry.ord,
          own: true,
          names: true,
        },
        op,
      );
  } else if (step.kind === "expire") Collect.expire(text, step.writer, step.pin);
  else if (step.kind === "drop") Collector.drop(text.order, step.entry.drops, step.entry.ord);
  else if (step.kind === "purge") Collector.purge(text, step.floor);
  else text.reclaim(step.old, step.fresh);
}

/**
 * The cuts pass: its own copy of the head replays the head's steps a commit behind every device,
 * so the records sampled at a base are all known when the boundary after that base's commit is
 * reached. It cuts at the empty head, at every `every`-th ordinal, at every sampled base and at
 * the end: it persists its head there, compares the shadow folding from the last cut's pages
 * (a, d), reopens that shadow from the cut, resolves the samples at that base (b) and collects the
 * pages no later cut reads. It holds the steps and samples not yet past, and one cut's pages.
 */
class Cutter {
  readonly head: Text;
  readonly store = new Memory();
  readonly hashes = new Hashes();
  readonly fold: Shadow;
  readonly steps = new Queue<Step>();
  authored: Authored[] = [];
  current = 0;
  /** Whether the boundary after the commit at `current` was decided. */
  decided = false;
  cut0 = false;
  readonly out: Cuts = { cuts: 0, cutsParted: 0, forksParted: 0, overlays: 0, overlaysParted: 0 };

  constructor(
    readonly rich: boolean,
    readonly every: number,
    readonly rendered: (text: Text) => string,
  ) {
    this.head = rich ? Text.rich(0) : new Text(0);
    this.fold = new Shadow(rich);
  }

  /**
   * Replay the steps whose boundary every device's ordinal (`safe`, the least) has passed, or every
   * step when `finished`.
   */
  advance(safe: number, finished: boolean): void {
    for (;;) {
      const front = this.steps.at(0);
      if (front === undefined) break;
      const boundary = !this.cut0 || front.kind === "place";
      if (boundary && !this.decided) {
        if (!finished && safe <= this.current) return;
        const current = this.current;
        if (
          !this.cut0 ||
          current % this.every === 0 ||
          this.authored.some((authored) => authored.base === current)
        )
          this.cut();
        this.decided = true;
      }
      const step = this.steps.shift();
      if (step === undefined) break;
      apply(this.head, step);
      this.fold.run((text) => apply(text, step));
      if (step.kind === "place") {
        this.current = step.entry.ord;
        this.decided = false;
      }
    }
    if (finished) this.cut();
  }

  cut(): void {
    const ord = this.current;
    const store = this.store;
    store.stamp(ord);
    const tops = this.head.persist(store, this.hashes);
    const root = Hex.encode(this.head.root(this.hashes));
    const first = !this.cut0;
    if (!first) {
      this.out.cuts += 1;
      if (this.fold.run((text) => Hex.encode(text.root(new Hashes()))) !== root)
        this.out.cutsParted += 1;
    }
    const forked = this.fold.reopen(ord);
    if (!first && Race.digest(this.fold.store, forked) !== Race.digest(store, tops))
      this.out.forksParted += 1;
    this.cut0 = true;
    const kept: Authored[] = [];
    for (const authored of this.authored) {
      if (authored.base > ord) kept.push(authored);
      if (authored.base !== ord) continue;
      const b = this.fold.fork(forked);
      const [edits, rendered] = b.run((text) => {
        folded(text, authored.writer, authored.inflight);
        const placing: Placing = {
          writer: authored.writer,
          base: authored.base,
          pin: 0,
          seq: FOLD + authored.inflight.length,
          own: true,
          names: false,
        };
        const mint = new Mint(authored.writer, authored.clock);
        return [
          editsHex(text.resolve(authored.changes, placing, mint)),
          this.rendered(text),
        ] as const;
      });
      this.out.overlays += 1;
      if (edits !== authored.edits || rendered !== authored.rendered) this.out.overlaysParted += 1;
    }
    this.authored = kept;
    store.collect(ord);
  }
}

export class Race {
  readonly text: Text;
  /** The log from position `first` on: the entries some device has yet to learn. */
  readonly entries = new Queue<Entry>();
  first = 0;
  logged = 0;
  readonly devices: Device[];
  ord = 0;
  /** Own entries a device placed otherwise than the head did. */
  parted = 0;
  readonly read: Read = { digest: new Fnv(), count: 0, last: undefined, batches: [] };
  readonly shadow: Shadow;
  /** Ops, roots and text the shadow placed or read otherwise than the head. */
  lazy = 0;
  /** Stretches dropped and runs purged at the head. */
  dropped = 0;
  purged = 0;
  reclaimed = 0;
  voided = 0;
  readonly tally = new Tally();
  checked = new Checked();
  readonly cutter: Cutter | undefined;

  constructor(
    writers: number,
    private readonly k: number,
    private readonly mode: Mode,
    readonly rich: boolean,
    /** Every this many transactions, the device about to type is reclaimed; never at 0. */
    private readonly reclaims: number,
  ) {
    this.text = rich ? Text.rich(0) : new Text(0);
    this.shadow = new Shadow(rich);
    this.devices = Array.from(
      { length: writers },
      (_, at) => new Device(at, Writer.replica(`w${at}`), rich),
    );
    this.cutter =
      mode.sample > 0 ? new Cutter(rich, mode.every, (text) => this.#rendered(text)) : undefined;
  }

  /**
   * The mark a rich replay adds to transaction `at`, over a text of `len` scalars: after every
   * third, a span from `(at·7) mod len` of `1 + at mod 11` scalars, under `b` or `i` in turn,
   * retracted every fifth.
   */
  static marking(this: void, at: number, len: number): Change | undefined {
    if (at % 3 !== 0 || len === 0) return undefined;
    const from = (at * 7) % len;
    return {
      kind: "mark",
      from,
      to: Math.min(len, from + 1 + (at % 11)),
      key: at % 2 === 0 ? "b" : "i",
      value: at % 5 === 0 ? undefined : true,
      covers: [],
    };
  }

  #step(step: Step): void {
    this.cutter?.steps.push(step);
  }

  #log(entry: Entry): Entry {
    this.tally.add(entry);
    this.entries.push(entry);
    this.logged += 1;
    return entry;
  }

  /** Device `w` takes a fresh writer, and the head and the device give it the old one's frame. */
  reclaim(w: number): void {
    const device = this.device(w);
    device.reclaims += 1;
    const old = device.writer;
    const fresh = Writer.replica(`w${w}r${device.reclaims}`);
    device.text.reclaim(old, fresh);
    device.writer = fresh;
    device.mint = new Mint(fresh, device.mint.clock);
    this.text.reclaim(old, fresh);
    this.shadow.run((text) => text.reclaim(old, fresh));
    this.#step({ kind: "reclaim", old, fresh });
    this.reclaimed += 1;
  }

  /** Device `w` types `changes` as one record. */
  record(w: number, text: Text, changes: readonly Change[], at: number): void {
    if (changes.length === 0) return;
    const device = this.device(w);
    const placing: Placing = {
      writer: device.writer,
      base: device.ord,
      pin: 0,
      seq: FOLD + device.inflight.length,
      own: true,
      names: false,
    };
    const clock = device.mint.clock;
    const edits = text.resolve(changes, placing, device.mint);
    if (this.cutter !== undefined && at % this.mode.sample === 0)
      this.cutter.authored.push({
        base: device.ord,
        writer: device.writer,
        inflight: [...device.inflight],
        changes,
        clock,
        edits: editsHex(edits),
        rendered: this.#rendered(text),
      });
    if (edits.length === 0) return;
    device.inflight.push({ base: device.ord, edits });
    while (device.inflight.length >= this.k) this.place(w);
  }

  /** Device `w` types transaction `at`'s `patches` as one record. */
  author(w: number, at: number, patches: Txn["patches"]): void {
    if (this.reclaims > 0 && (at + 1) % this.reclaims === 0) this.reclaim(w);
    const text = this.device(w).overlay();
    let len = text.order.visible;
    const changes: Change[] = [];
    for (const [index, remove, insert] of patches) {
      const pos = Math.min(index, len);
      const del = Math.min(remove, len - pos);
      if (del > 0) {
        changes.push({ kind: "delete", rank: pos, len: del });
        len -= del;
      }
      if (insert !== "") {
        changes.push({ kind: "insert", rank: pos, text: insert });
        len += scalars(insert);
      }
    }
    const mark = this.rich ? Race.marking(at, len) : undefined;
    if (mark !== undefined) changes.push(mark);
    this.record(w, text, changes, at);
  }

  #collects(log: number): boolean {
    const policy = this.mode.policy;
    if (policy.kind === "every") return log % COLLECT === 0;
    if (policy.kind === "never") return false;
    return mixed(policy.seed, log) % BigInt(COLLECT) === 0n;
  }

  /** Check an insert the head is about to place against the scan (g), off the placement work. */
  #check(edit: EditForm, placing: Placing): void {
    if (edit.kind !== "text" || edit.edit.kind !== "insert") return;
    const order = this.text.order;
    const before = order.reads;
    const frame = Frame.standing(order, placing.writer, this.text.overrides, placing.pin);
    const id = edit.edit.left;
    let left: Spot | undefined;
    if (id !== undefined) {
      left = order.locate(id);
      if (left === undefined)
        throw new EmbeddedInvariantError("check: an origin the order does not hold");
    }
    const reads = order.reads;
    const placement = new Integrate(order, frame, placing.base).place(left);
    const visits = order.reads - reads;
    const [pred, scanned] = scan(order, frame, placing.base, left);
    const checked = this.checked;
    checked.indexed += 1;
    if (pred === undefined ? placement.pred !== undefined : !pred.equals(placement.pred))
      checked.parted += 1;
    if (!frame.identity) checked.framed += 1;
    checked.visits += visits;
    checked.most = Math.max(checked.most, visits);
    checked.scanned += scanned;
    checked.scannedMost = Math.max(checked.scannedMost, scanned);
    checked.reads += order.reads - before;
  }

  /**
   * The sequencer places device `w`'s oldest record at the head at the next ordinal; the head
   * expires and collects in the same commit, then the device learns it.
   */
  place(w: number): void {
    const device = this.device(w);
    const rec = device.inflight.shift();
    if (rec === undefined) return;
    const log = this.logged + 1;
    const ord = this.ord + 1;
    const writer = device.writer;
    const placing: Placing = { writer, base: rec.base, pin: 0, seq: ord, own: true, names: true };
    const limit = this.mode.void;
    if (limit !== undefined) {
      const probe = this.text.clone();
      const op = { next: 0 };
      let fragments = 0;
      for (const edit of rec.edits) fragments += probe.place(edit, placing, op).length;
      if (fragments > limit) {
        this.voided += 1;
        this.#log({
          writer: w,
          author: writer,
          rec,
          ops: [],
          drops: [],
          ord: this.ord,
          voided: true,
        });
        this.learn(w);
        return;
      }
    }
    const op = { next: 0 };
    const ops: OpForm[] = [];
    for (const edit of rec.edits) {
      if (this.mode.check) this.#check(edit, placing);
      const reads = this.text.order.reads;
      for (const placed of this.text.place(edit, placing, op)) ops.push(placed.op);
      this.checked.work += this.text.order.reads - reads;
    }
    this.ord = ord;
    const shadowed = this.shadow.run((text) => {
      const at = { next: 0 };
      const out: OpForm[] = [];
      for (const edit of rec.edits)
        for (const placed of text.place(edit, placing, at)) out.push(placed.op);
      return out;
    });
    if (!Race.#same(ops, shadowed)) this.lazy += 1;
    const batch = mixed(BATCHES, log) % 7n === 0n;
    const roots = this.mode.roots;
    if (roots === "every" || (roots === "batches" && batch)) {
      const root = Hex.encode(this.text.root(new Hashes()));
      this.read.digest.bytes(unhex(root) ?? []);
      this.read.count += 1;
      this.read.last = root;
      if (batch) this.read.batches.push([log, root]);
      if (this.shadow.run((text) => Hex.encode(text.root(new Hashes()))) !== root) this.lazy += 1;
    }
    const entry = this.#log({ writer: w, author: writer, rec, ops, drops: [], ord, voided: false });
    this.#step({ kind: "place", entry });
    let pin = ord;
    for (const held of device.inflight) pin = Math.min(pin, held.base);
    Collect.expire(this.text, writer, pin);
    this.shadow.run((text) => Collect.expire(text, writer, pin));
    this.#step({ kind: "expire", writer, pin });
    if (this.#collects(log)) this.#collect(w, pin);
    this.checked.ownMost = Math.max(this.checked.ownMost, this.text.order.own.length);
    this.learn(w);
    if (mixed(0x10adn, log) % 5n === 0n) this.shadow.reopen(ord);
    this.#advance(false);
  }

  /**
   * Collection at the floor every device's pin holds (device `w`'s as its commit leaves it): the
   * tombstones it has passed dropped at the head's ordinal, then the dropped runs it has passed
   * purged at the head (and its shadow).
   */
  #collect(w: number, pin: number): void {
    let floor = Number.MAX_SAFE_INTEGER;
    const held: Id[] = [];
    for (const device of this.devices) {
      floor = Math.min(floor, device.index === w ? pin : device.pin);
      for (const rec of device.inflight)
        for (const form of rec.edits) {
          if (form.kind !== "text") continue;
          const edit = form.edit;
          if (edit.kind !== "insert") held.push(edit.range.first, edit.range.last);
          else if (edit.left !== undefined) held.push(edit.left);
        }
    }
    const drops = Collector.drops(this.text, floor, held);
    if (drops.length > 0) {
      const ord = this.ord;
      Collector.drop(this.text.order, drops, ord);
      this.shadow.run((text) => Collector.drop(text.order, drops, ord));
      const entry = this.#log({
        writer: -1,
        author: Writer.replica("drop"),
        rec: { base: 0, edits: [] },
        ops: [],
        drops,
        ord,
        voided: false,
      });
      this.#step({ kind: "drop", entry });
      this.dropped += drops.length;
    }
    this.purged += Collector.purge(this.text, floor);
    this.shadow.run((text) => Collector.purge(text, floor));
    this.#step({ kind: "purge", floor });
  }

  /**
   * Device `w` applies every entry up to the head: its own by placing them, as the head did. The
   * log keeps only what some device has yet to learn.
   */
  learn(w: number): void {
    const device = this.device(w);
    while (device.known < this.logged) {
      const entry = this.entries.at(device.known - this.first);
      if (entry === undefined) break;
      const seq = entry.ord;
      if (!entry.voided) {
        if (entry.writer === -1) Collector.drop(device.text.order, entry.drops, seq);
        else if (entry.writer === w) {
          const op = { next: 0 };
          const ops: OpForm[] = [];
          for (const edit of entry.rec.edits)
            for (const placed of device.text.place(
              edit,
              { writer: device.writer, base: entry.rec.base, pin: 0, seq, own: true, names: true },
              op,
            ))
              ops.push(placed.op);
          if (!Race.#same(ops, entry.ops)) this.parted += 1;
        } else
          entry.ops.forEach((op, index) => device.text.apply(op, new Tag(seq, index), undefined));
      }
      device.ord = Math.max(device.ord, seq);
      device.known += 1;
    }
    Collect.expire(device.text, device.writer, device.pin);
    let least = this.logged;
    for (const each of this.devices) least = Math.min(least, each.known);
    while (this.first < least) {
      this.entries.shift();
      this.first += 1;
    }
  }

  /** Run the cuts pass as far as every device's ordinal allows, or to the end. */
  #advance(finished: boolean): void {
    let safe = this.ord;
    for (const device of this.devices) safe = Math.min(safe, device.ord);
    this.cutter?.advance(safe, finished);
  }

  /**
   * Place every record still in flight, writer by writer in turn, then let every device learn and
   * the cuts pass finish.
   */
  drain(): void {
    for (;;) {
      let any = false;
      for (const device of this.devices)
        if (device.inflight.length > 0) {
          this.place(device.index);
          any = true;
        }
      if (!any) break;
    }
    for (const device of this.devices) this.learn(device.index);
    this.#advance(true);
  }

  static #same(a: readonly OpForm[], b: readonly OpForm[]): boolean {
    return (
      a.length === b.length &&
      a.every((op, index) => {
        const other = b[index];
        return (
          other !== undefined &&
          Hex.encode(new Op([], op).encode()) === Hex.encode(new Op([], other).encode())
        );
      })
    );
  }

  device(w: number): Device {
    const device = this.devices[w];
    if (device === undefined) throw new EmbeddedInvariantError(`v2 race: no device ${w}`);
    return device;
  }

  /** What convergence and the text digest compare: a plain text's string, or a rich text's value encoded. */
  #rendered(text: Text): string {
    return this.rich ? Race.#value(text.value()) : text.render();
  }

  /** The digest of the pages `tops` reach in `store`. */
  static digest(store: Nodes, tops: Tops): number {
    const keys: Key[] = [];
    if (tops.order !== undefined) keys.push(tops.order.key);
    if (tops.view?.node.kind === "page") keys.push(tops.view.node.key);
    if (tops.marks?.node.kind === "page") keys.push(tops.marks.node.key);
    const pages = new Fnv();
    for (const page of Race.pages(store, keys)) pages.bytes(page.encode());
    return pages.value;
  }

  /**
   * Replay the trace at `path` as `mode` says. With `hold`, the first device types its first
   * transaction and nothing more, its record in flight until the end, so its pin holds the floor
   * every collection reads.
   */
  static run(
    path: string,
    writers: number,
    k: number,
    mode: Mode,
    rich: boolean,
    reclaims: number,
    hold = false,
  ): Race {
    const loaded = JSON.parse(readFileSync(path, "utf8")) as { readonly txns: readonly Txn[] };
    const race = new Race(writers, k, mode, rich, reclaims);
    loaded.txns.forEach((txn, at) => {
      if (!hold || at % writers !== 0 || at === 0) race.author(at % writers, at, txn.patches);
    });
    race.drain();
    return race;
  }

  /**
   * The trace at `path` typed by `writers` devices with `k` in flight while the first holds the
   * floor, as `parity.rs scale` types it: the records placed, and the order's descents the head
   * and every device took for them.
   */
  static held(path: string, writers: number, k: number): { records: number; reads: number } {
    const mode: Mode = {
      roots: "end",
      policy: { kind: "every" },
      void: undefined,
      sample: 0,
      every: 1,
      check: false,
    };
    const race = Race.run(path, writers, k, mode, false, 0, true);
    return {
      records: race.logged,
      reads: race.devices.reduce(
        (sum, device) => sum + device.text.order.reads,
        race.text.order.reads,
      ),
    };
  }

  /** Every page the tops reach, from `store`, top first, each tree's subtrees last child first. */
  static pages(store: Nodes, tops: readonly Key[]): Page[] {
    const out: Page[] = [];
    for (const top of tops) {
      const stack = [top];
      for (;;) {
        const key = stack.pop();
        if (key === undefined) break;
        const page = store.read(key);
        // A group's pages share its key, which their parent names once a page.
        const push = (child: Key): void => {
          if (stack.at(-1)?.key !== child.key) stack.push(child);
        };
        if (page.tree === "order") {
          const body = Pages.order(page).body;
          if (body.kind === "branch") for (const child of body.children) push(child.key);
        } else
          for (const item of Pages.view(page).items)
            if (item.node.kind === "page") push(item.node.key);
        out.push(page);
      }
    }
    return out;
  }

  /**
   * Replay the trace at `path` with roots read as `mode` says: the roots read, and what its shadow
   * parted from the head on and loaded. Only these outlive the replay, so one race's trees are held
   * at a time.
   */
  static #observe(
    path: string,
    writers: number,
    k: number,
    mode: Mode,
    rich: boolean,
    reclaims: number,
  ): Reads {
    const race = Race.run(path, writers, k, mode, rich, reclaims);
    const lazy =
      race.lazy +
      (Race.#value(race.shadow.run((shadow) => shadow.value())) === Race.#value(race.text.value())
        ? 0
        : 1);
    return { read: race.read, lazy, loads: race.shadow.loads };
  }

  /** A value's bytes: what convergence and the text digest compare. */
  static #value(this: void, value: ReturnType<Text["value"]>): string {
    return Hex.encode(Values.encode(value));
  }

  /**
   * Replay the trace at `path` and answer its line; `rich` types it into a rich text, a device is
   * reclaimed every `reclaims` transactions (never at 0), and a record whose placement exceeds
   * `limit` fragments is voided. Each replay's texts are let go once its part of the line is read,
   * so one is held at a time.
   */
  static replay(
    path: string,
    writers: number,
    k: number,
    rich: boolean,
    reclaims = 0,
    limit?: number,
  ): Record<string, unknown> {
    const named = !path.includes("seed-");
    const mode = (roots: Roots, policy: Policy, sample: number, check: boolean): Mode => ({
      roots,
      policy,
      void: limit,
      sample,
      every: named ? 1024 : 1,
      check,
    });
    const always: Policy = { kind: "every" };
    const started = performance.now();
    const race = Race.run(
      path,
      writers,
      k,
      mode("end", always, named ? 256 : 1, true),
      rich,
      reclaims,
    );
    const ms = performance.now() - started;
    const head = race.#rendered(race.text);
    const root = Hex.encode(race.text.root(new Hashes()));
    const store = new Memory();
    store.stamp(race.ord);
    const pages = Race.digest(store, race.text.persist(store, new Hashes()));
    let converged = 0;
    for (const device of race.devices)
      if (
        race.#rendered(device.text) === head &&
        Hex.encode(device.text.root(new Hashes())) === root
      )
        converged += 1;
    const text = new Fnv();
    text.bytes(rich ? (unhex(head) ?? []) : new TextEncoder().encode(head));
    let lazy = race.lazy;
    const shadowed = race.shadow.run((shadow) => shadow.value());
    if ((rich ? Race.#value(shadowed) : shadowed) !== head) lazy += 1;
    const loads = race.shadow.loads;
    const placed = race.tally.placements;
    const cuts = race.cutter?.out ?? {
      cuts: 0,
      cutsParted: 0,
      forksParted: 0,
      overlays: 0,
      overlaysParted: 0,
    };
    const checked = race.checked;
    const line: Record<string, unknown> = {
      trace: path,
      writers,
      k,
      records: race.logged,
      ordinals: race.ord,
      ops: race.tally.ops,
      digest: race.tally.digest.value,
      opsDigest: race.tally.placed.value,
      edits: race.tally.edits.value,
      text: text.value,
      root,
      pages,
      parted: race.parted,
      dropped: race.dropped,
      purged: race.purged,
      reclaimed: race.reclaimed,
      voided: race.voided,
      cuts: cuts.cuts,
      cutsParted: cuts.cutsParted,
      forksParted: cuts.forksParted,
      overlays: cuts.overlays,
      overlaysParted: cuts.overlaysParted,
      indexed: checked.indexed,
      indexParted: checked.parted,
      framed: checked.framed,
      visits: checked.visits,
      visitsMost: checked.most,
      scanned: checked.scanned,
      scannedMost: checked.scannedMost,
      ownMost: checked.ownMost,
      work: checked.work,
      converged: `${converged}/${writers}`,
      ms,
    };
    // A root read after every placement, at batch ends, or once at the end is one root: the view
    // spliced by every placement since the last read.
    const every = Race.#observe(path, writers, k, mode("every", always, 0, false), rich, reclaims);
    const batches = Race.#observe(
      path,
      writers,
      k,
      mode("batches", always, 0, false),
      rich,
      reclaims,
    );
    let dropsParted = 0;
    const policies: Policy[] = [{ kind: "never" }, { kind: "seeded", seed: 0xd209n }];
    for (const policy of policies) {
      const other = Race.run(path, writers, k, mode("end", policy, 0, false), rich, reclaims);
      if (other.tally.placements !== placed) dropsParted += 1;
    }
    const sampled = new Map(every.read.batches);
    let rootsParted = 0;
    for (const [log, read] of batches.read.batches) if (sampled.get(log) !== read) rootsParted += 1;
    if (every.read.last !== root) rootsParted += 1;
    return {
      ...line,
      roots: every.read.digest.value,
      rootsRead: every.read.count + batches.read.count,
      rootsParted,
      dropsParted,
      lazy: lazy + every.lazy + batches.lazy,
      loads: loads + every.loads + batches.loads,
    };
  }

  /** The summaries the head's order pages hold, and the bytes their `earliest` takes encoded. */
  static #index(text: Text): readonly [number, number] {
    const store = new Memory();
    const tops = text.persist(store, new Hashes());
    let summaries = 0;
    let bytes = 0;
    const count = (summary: Summary): void => {
      summaries += 1;
      bytes += Bytes.encode((out) =>
        out.count(summary.earliest === Number.POSITIVE_INFINITY ? 0 : summary.earliest + 1),
      ).length;
    };
    if (tops.order !== undefined) {
      count(tops.order.summary);
      for (const page of Race.pages(store, [tops.order.key]))
        if (page.tree === "order") {
          const body = Pages.order(page).body;
          if (body.kind === "branch") for (const child of body.children) count(child.summary);
        }
    }
    return [summaries, bytes];
  }

  /**
   * The same-origin generator, as `v2.rs origin` runs it: `k` devices learn a seed text, then each
   * inserts right after its end, every record's left origin the seed's last scalar; the records are
   * placed in a seeded order. `append`: every record stands on the seed's ordinal. `own`: each
   * device inserts twice, the second before its first. `mixed`: a device learns the head before it
   * types with even odds and a record in flight is placed after each with even odds.
   */
  static origin(ks: readonly number[], kind: string): Record<string, unknown>[] {
    const lines: Record<string, unknown>[] = [];
    const mode: Mode = {
      roots: "end",
      policy: { kind: "every" },
      void: undefined,
      sample: 0,
      every: 1,
      check: true,
    };
    for (const k of ks) {
      const race = new Race(k, Number.MAX_SAFE_INTEGER, mode, false, 0);
      race.record(0, race.device(0).overlay(), [{ kind: "insert", rank: 0, text: "ab" }], 1);
      race.place(0);
      for (let w = 0; w < k; w++) race.learn(w);
      race.checked = new Checked();
      const random = new Random(0x5eedn + BigInt(k));
      const devices = Array.from({ length: k }, (_, w) => w);
      Race.#shuffle(devices, random);
      const pending: number[] = [];
      for (const w of devices) {
        if (kind === "mixed" && random.next() % 2n === 0n) race.learn(w);
        const texts = kind === "own" ? [`m${w}`, `n${w}`] : [`m${w}`];
        for (const text of texts) {
          race.record(w, race.device(w).overlay(), [{ kind: "insert", rank: 2, text }], 1);
          pending.push(w);
        }
        if (kind === "mixed" && random.next() % 2n === 0n && pending.length > 0) {
          const pick = random.below(pending.length);
          const last = pending.pop();
          if (last === undefined) break;
          const chosen = pending[pick];
          if (chosen === undefined) race.place(last);
          else {
            pending[pick] = last;
            race.place(chosen);
          }
        }
      }
      Race.#shuffle(pending, random);
      for (const w of pending) race.place(w);
      race.drain();
      const head = race.text.render();
      const root = Hex.encode(race.text.root(new Hashes()));
      let converged = 0;
      for (const device of race.devices)
        if (device.text.render() === head && Hex.encode(device.text.root(new Hashes())) === root)
          converged += 1;
      const [summaries, indexBytes] = Race.#index(race.text);
      const digest = new Fnv();
      digest.bytes(new TextEncoder().encode(head));
      const checked = race.checked;
      lines.push({
        origin: kind,
        k,
        records: race.ord,
        text: digest.value,
        root,
        indexed: checked.indexed,
        indexParted: checked.parted,
        framed: checked.framed,
        visits: checked.visits,
        visitsMost: checked.most,
        bound: Math.floor((2 * Math.log2(k) + 2) * 1000) / 1000,
        scanned: checked.scanned,
        scannedMost: checked.scannedMost,
        ownMost: checked.ownMost,
        summaries,
        indexBytes,
        parted: race.parted,
        converged: `${converged}/${k}`,
      });
    }
    return lines;
  }

  /** A seeded Fisher-Yates shuffle, as `v2.rs` draws it. */
  static #shuffle(items: number[], random: Random): void {
    for (let at = items.length - 1; at >= 1; at--) {
      const pick = random.below(at + 1);
      const held = items[at];
      const other = items[pick];
      if (held === undefined || other === undefined) continue;
      items[at] = other;
      items[pick] = held;
    }
  }
}
