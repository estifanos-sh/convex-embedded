/**
 * The v2 engine's parity driver (G14), the TypeScript half of
 * `crates/sequence/examples/parity.rs v2`: a trace's transactions are typed by `writers` devices in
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
 * (docs/laws/retention.md): it takes a fresh writer, which its records in flight move to, and the
 * head (and its shadow) and the device give the fresh writer the old one's frame, so a device
 * reclaimed again chains its writers.
 */
import { readFileSync } from "node:fs";

import { Hex } from "../../src/lib/digest";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Writer as Bytes } from "../../src/lib/writer";
import { type Id, Writer } from "../../src/sequence/id";
import type { Change } from "../../src/sequence/op";
import { Collect } from "../../src/sequence/v2/collect";
import { FOLD } from "../../src/sequence/v2/integrate";
import { Mint } from "../../src/sequence/v2/mint";
import { Edit, type EditForm, Op, type OpForm } from "../../src/sequence/v2/ops";
import { type Key, Memory, type Nodes, type Page, Pages } from "../../src/sequence/v2/store";
import { Tag } from "../../src/sequence/v2/tag";
import { Text } from "../../src/sequence/v2/text";
import { Values } from "../../src/sequence/values";
import { Hashes } from "../../src/sequence/v2/view";
import { Collector, type Dropped, type Gap } from "./collect";
import { Shadow } from "./lazy";

/** When a replay reads the head's root: after every placement, at batch ends drawn from a seed, or only at the end. */
type Roots =
  | { readonly kind: "every" }
  | { readonly kind: "batches"; readonly seed: bigint }
  | { readonly kind: "end" };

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

interface Txn {
  readonly patches: readonly (readonly [number, number, string, unknown?])[];
}

/** A record as its device pushed it. */
interface Rec {
  readonly writer: number;
  readonly base: number;
  readonly edits: readonly EditForm[];
}

/** What a replay's root reads leave: the roots read, by seq, and its shadow's parts and loads. */
interface Reads {
  readonly read: readonly (readonly [number, string])[];
  readonly lazy: number;
  readonly loads: number;
}

/** A record's entry, or (writer `-1`) a drop's: the stretches it took out of every view. */
interface Entry {
  readonly writer: number;
  readonly rec: Rec;
  readonly ops: readonly OpForm[];
  readonly drops: readonly Dropped[];
}

/** Collection runs after every placement whose seq is a multiple of this. */
const COLLECT = 8;

function scalars(text: string): number {
  let count = 0;
  for (const _ of text) count += 1;
  return count;
}

/** One device: its canonical copy of the field, the head seq it holds, and its records in flight. */
class Device {
  readonly text: Text;
  mint: Mint;
  known = 0;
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

  /** Its `B`: the canonical copy with every record in flight folded, as its author placed it. */
  overlay(): Text {
    const text = this.text.clone();
    this.inflight.forEach((rec, at) => {
      const op = { next: 0 };
      for (const edit of rec.edits)
        text.place(
          edit,
          { writer: this.writer, base: rec.base, pin: 0, seq: FOLD + at, own: true, names: false },
          op,
        );
    });
    return text;
  }

  /** The pin it would send: its lowest in-flight base, or the seq it holds. */
  get pin(): number {
    let pin = this.known;
    for (const rec of this.inflight) pin = Math.min(pin, rec.base);
    return pin;
  }
}

export class Race {
  readonly text: Text;
  readonly entries: Entry[] = [];
  readonly devices: Device[];
  /** Own entries a device placed otherwise than the head did. */
  parted = 0;
  /** The roots read, by seq. */
  readonly read: (readonly [number, string])[] = [];
  readonly shadow: Shadow;
  /** Ops, roots and text the shadow placed or read otherwise than the head. */
  lazy = 0;
  /** Stretches dropped and runs purged at the head. */
  dropped = 0;
  purged = 0;
  reclaimed = 0;

  constructor(
    writers: number,
    private readonly k: number,
    private readonly roots: Roots,
    private readonly rich: boolean,
    /** Every this many transactions, the device about to type is reclaimed; never at 0. */
    private readonly reclaims: number,
  ) {
    this.text = rich ? Text.rich(0) : new Text(0);
    this.shadow = new Shadow(rich);
    this.devices = Array.from(
      { length: writers },
      (_, at) => new Device(at, Writer.replica(`w${at}`), rich),
    );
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

  /** Device `w` takes a fresh writer, and the head and the device give it the old one's frame. */
  reclaim(w: number): void {
    const device = this.#device(w);
    device.reclaims += 1;
    const old = device.writer;
    const fresh = Writer.replica(`w${w}r${device.reclaims}`);
    device.text.reclaim(old, fresh);
    device.writer = fresh;
    device.mint = new Mint(fresh, device.mint.clock);
    this.text.reclaim(old, fresh);
    this.shadow.run((text) => text.reclaim(old, fresh));
    this.reclaimed += 1;
  }

  /** Device `w` types transaction `at`'s `patches` as one record. */
  author(w: number, at: number, patches: Txn["patches"]): void {
    if (this.reclaims > 0 && (at + 1) % this.reclaims === 0) this.reclaim(w);
    const device = this.#device(w);
    const text = device.overlay();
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
    if (changes.length === 0) return;
    const edits = text.resolve(
      changes,
      {
        writer: device.writer,
        base: device.known,
        pin: 0,
        seq: FOLD + device.inflight.length,
        own: true,
        names: false,
      },
      device.mint,
    );
    if (edits.length === 0) return;
    device.inflight.push({ writer: w, base: device.known, edits });
    while (device.inflight.length >= this.k) this.place(w);
  }

  /** The sequencer places device `w`'s oldest record at the head; the device then learns it. */
  place(w: number): void {
    const device = this.#device(w);
    const rec = device.inflight.shift();
    if (rec === undefined) return;
    const seq = this.entries.length + 1;
    const op = { next: 0 };
    const ops: OpForm[] = [];
    for (const edit of rec.edits)
      for (const placed of this.text.place(
        edit,
        { writer: device.writer, base: rec.base, pin: 0, seq, own: true, names: true },
        op,
      ))
        ops.push(placed.op);
    const shadowed = this.shadow.run((text) => {
      const at = { next: 0 };
      const out: OpForm[] = [];
      for (const edit of rec.edits)
        for (const placed of text.place(
          edit,
          { writer: device.writer, base: rec.base, pin: 0, seq, own: true, names: true },
          at,
        ))
          out.push(placed.op);
      return out;
    });
    if (!Race.#same(ops, shadowed)) this.lazy += 1;
    if (this.#reads(seq)) {
      const root = Hex.encode(this.text.root(new Hashes()));
      this.read.push([seq, root]);
      if (this.shadow.run((text) => Hex.encode(text.root(new Hashes()))) !== root) this.lazy += 1;
    }
    this.entries.push({ writer: w, rec, ops, drops: [] });
    this.learn(w);
    Collect.expire(this.text, device.writer, device.pin);
    this.shadow.run((text) => Collect.expire(text, device.writer, device.pin));
    if (seq % COLLECT === 0) this.#collect();
    if (Race.#mixed(0x10adn, seq) % 5n === 0n) this.shadow.reopen(seq);
  }

  /**
   * Collection at the floor every device's pin holds: the tombstones it has passed dropped by an
   * entry of their own, then the dropped runs it has passed purged at the head (and its shadow).
   */
  #collect(): void {
    let floor = Number.MAX_SAFE_INTEGER;
    const held: Id[] = [];
    const gaps: Gap[] = [];
    const order = this.text.order;
    for (const device of this.devices) {
      floor = Math.min(floor, device.pin);
      for (const rec of device.inflight)
        for (const form of rec.edits) {
          if (form.kind !== "text") continue;
          const edit = form.edit;
          if (edit.kind === "insert") {
            if (edit.left !== undefined) held.push(edit.left);
            if (edit.right !== undefined) held.push(edit.right);
            // The tombstones after its left, up to the next visible item, where its placement's
            // derived right origin can lie.
            const from = edit.left === undefined ? 0 : (order.locate(edit.left)?.total ?? -1) + 1;
            gaps.push([from, order.seekVisible(order.visibleBefore(from))?.total ?? order.total]);
          } else held.push(edit.range.first, edit.range.last);
        }
    }
    const drops = Collector.drops(this.text, floor, held, gaps);
    if (drops.length > 0) {
      const seq = this.entries.length + 1;
      Collector.drop(this.text.order, drops, seq);
      this.shadow.run((text) => Collector.drop(text.order, drops, seq));
      this.entries.push({ writer: -1, rec: { writer: -1, base: 0, edits: [] }, ops: [], drops });
      this.dropped += drops.length;
    }
    this.purged += Collector.purge(this.text, floor);
    this.shadow.run((text) => Collector.purge(text, floor));
  }

  /** A seeded draw for placement `seq`. */
  static #mixed(seed: bigint, seq: number): bigint {
    const wide = (1n << 64n) - 1n;
    let mixed = ((seed ^ BigInt(seq)) * 0x9e37_79b9_7f4a_7c15n) & wide;
    mixed ^= mixed >> 29n;
    return mixed;
  }

  /** Whether the head's root is read after placement `seq`. */
  #reads(seq: number): boolean {
    const roots = this.roots;
    if (roots.kind === "every") return true;
    if (roots.kind === "end") return false;
    return Race.#mixed(roots.seed, seq) % 7n === 0n;
  }

  /** Device `w` applies every entry up to the head: its own by placing them, as the head did. */
  learn(w: number): void {
    const device = this.#device(w);
    while (device.known < this.entries.length) {
      const seq = device.known + 1;
      const entry = this.entries[seq - 1];
      if (entry === undefined) break;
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
      device.known = seq;
    }
    Collect.expire(device.text, device.writer, device.pin);
  }

  /** Place every record still in flight, writer by writer in turn, then let every device learn. */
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
  }

  static #same(a: readonly OpForm[], b: readonly OpForm[]): boolean {
    return (
      a.length === b.length &&
      a.every((op, at) => {
        const other = b[at];
        return (
          other !== undefined &&
          Hex.encode(new Op([], op).encode()) === Hex.encode(new Op([], other).encode())
        );
      })
    );
  }

  #device(w: number): Device {
    const device = this.devices[w];
    if (device === undefined) throw new EmbeddedInvariantError(`v2 race: no device ${w}`);
    return device;
  }

  /**
   * Replay the trace at `path` with the head's root read as `roots` says. With `hold`, the first
   * device types its first transaction and nothing more, its record in flight until the end, so
   * its pin holds the floor every collection reads.
   */
  static run(
    path: string,
    writers: number,
    k: number,
    roots: Roots,
    rich: boolean,
    reclaims: number,
    hold = false,
  ): Race {
    const loaded = JSON.parse(readFileSync(path, "utf8")) as { readonly txns: readonly Txn[] };
    const race = new Race(writers, k, roots, rich, reclaims);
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
    const race = Race.run(path, writers, k, { kind: "end" }, false, 0, true);
    return {
      records: race.entries.length,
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
   * Replay the trace at `path` with roots read as `roots` say: the roots read, and what its shadow
   * parted from the head on and loaded. Only these outlive the replay, so one race's trees are held
   * at a time.
   */
  static #observe(
    path: string,
    writers: number,
    k: number,
    roots: Roots,
    rich: boolean,
    reclaims: number,
  ): Reads {
    const race = Race.run(path, writers, k, roots, rich, reclaims);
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
   * Replay the trace at `path` and answer its line; `rich` types it into a rich text, and a device
   * is reclaimed every `reclaims` transactions (never at 0).
   */
  static replay(
    path: string,
    writers: number,
    k: number,
    rich: boolean,
    reclaims = 0,
  ): Record<string, unknown> {
    // A root read after every placement, at batch ends, or once at the end is one root: the view
    // spliced by every placement since the last read.
    const every = Race.#observe(path, writers, k, { kind: "every" }, rich, reclaims);
    const batches = Race.#observe(
      path,
      writers,
      k,
      { kind: "batches", seed: 0x5eedn },
      rich,
      reclaims,
    );
    const started = performance.now();
    const race = Race.run(path, writers, k, { kind: "end" }, rich, reclaims);
    const ms = performance.now() - started;
    const roots = new Fnv();
    for (const [, root] of every.read) roots.bytes(Hex.decode(root) ?? []);
    const sampled = new Map(every.read);
    let rootsParted = batches.read.filter(([seq, root]) => sampled.get(seq) !== root).length;
    const digest = new Fnv();
    const edits = new Fnv();
    let ops = 0;
    for (const entry of race.entries) {
      for (const op of entry.ops) {
        digest.bytes(new Op([], op).encode());
        ops += 1;
      }
      digest.bytes([0xff]);
      for (const [first, len] of entry.drops) {
        digest.bytes(first.bytes);
        digest.bytes([len >>> 24, (len >>> 16) & 0xff, (len >>> 8) & 0xff, len & 0xff]);
      }
      for (const edit of entry.rec.edits)
        edits.bytes(Bytes.encode((out) => new Edit([], edit).write(out)));
      edits.bytes([0xff]);
    }
    const head = rich ? Race.#value(race.text.value()) : race.text.render();
    const root = Hex.encode(race.text.root(new Hashes()));
    if (every.read.at(-1)?.[1] !== root) rootsParted += 1;
    // The head's pages, persisted once at its seq.
    const store = new Memory();
    store.stamp(race.entries.length);
    const tops = race.text.persist(store, new Hashes());
    const keys: Key[] = [];
    if (tops.order !== undefined) keys.push(tops.order.key);
    if (tops.view?.node.kind === "page") keys.push(tops.view.node.key);
    if (tops.marks?.node.kind === "page") keys.push(tops.marks.node.key);
    const pages = new Fnv();
    for (const page of Race.pages(store, keys)) pages.bytes(page.encode());
    let converged = 0;
    for (const device of race.devices) {
      const reached = rich ? Race.#value(device.text.value()) : device.text.render();
      if (reached === head && Hex.encode(device.text.root(new Hashes())) === root) converged += 1;
    }
    const text = new Fnv();
    text.bytes(rich ? (Hex.decode(head) ?? []) : new TextEncoder().encode(head));
    let lazy = race.lazy + every.lazy + batches.lazy;
    const shadowed = race.shadow.run((shadow) => shadow.value());
    if ((rich ? Race.#value(shadowed) : shadowed) !== head) lazy += 1;
    return {
      trace: path,
      writers,
      k,
      records: race.entries.length,
      ops,
      digest: digest.value,
      edits: edits.value,
      text: text.value,
      root,
      roots: roots.value,
      rootsRead: every.read.length + batches.read.length,
      rootsParted,
      pages: pages.value,
      parted: race.parted,
      dropped: race.dropped,
      purged: race.purged,
      reclaimed: race.reclaimed,
      lazy,
      loads: race.shadow.loads + every.loads + batches.loads,
      converged: `${converged}/${writers}`,
      ms,
    };
  }
}
