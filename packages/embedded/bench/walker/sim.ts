/**
 * Model A end to end on the v2 field, in one process ({@link Merged}):
 * devices author resolved records on their overlay (their canonical field with their pending
 * records folded on), and a deployment builds each record's `B` (the version at its base with its
 * writer's records past it folded on), runs the handler there, compiles the run's write on `B`,
 * places the record as authored when the compile is its edits byte for byte and the run's own
 * compile as a Head otherwise, expires each writer's overrides at its pin and collects at the
 * floor. Devices apply the feed: their own records and Heads on their branch, every other entry by
 * its ids, each checked against the entry's root. `crates/bench/src/merge/sim.rs` is the
 * same.
 */
import type { Value } from "convex/values";

import { Hasher, Hex } from "../../src/lib/digest";
import { Domain } from "../../src/lib/domain";
import { EmbeddedInadmissibleError, EmbeddedInvariantError } from "../../src/lib/error";
import { Diff } from "../../src/sequence/diff";
import { Writer } from "../../src/sequence/id";
import {
  type Entry,
  type Path,
  type Record,
  resolvedBytes,
  type Write,
} from "../../src/sequence/op";
import type { Kind } from "../../src/sequence/schema";
import { Values } from "../../src/sequence/values";
import { Field } from "../../src/sequence/v2/field";
import { FOLD } from "../../src/sequence/v2/integrate";
import { Mint } from "../../src/sequence/v2/mint";
import { type Edit, Op } from "../../src/sequence/v2/ops";
import { Memory } from "../../src/sequence/v2/store";
import { Tag } from "../../src/sequence/v2/tag";
import type { Placed, Placing } from "../../src/sequence/v2/text";
import { Hashes } from "../../src/sequence/v2/view";
import type { Drop as DropLaw } from "../../../../docs/spec/fields/drops.yaml";
import type { Merged } from "../../../../docs/spec/fields/merge.yaml";

const invariant = (message: string): never => {
  throw new EmbeddedInvariantError(message);
};

/** How a push settled: the record's edits placed as authored, or the run's own compile as a Head. */
export type Outcome = "merge" | "head";

/** The deployment's writer, under which a collection's drops are logged. */
const DEPLOYMENT = new Writer(new Uint8Array(17).fill(2));

/** The one field a harness record writes, and its name there. */
const FIELD = new TextEncoder().encode("field");

/** A placed record as the deployment keeps it for later folds. */
interface Folded {
  readonly counter: number;
  readonly base: number;
  readonly pin: number;
  readonly seq: number;
  readonly minter: Writer;
  readonly clock: number;
  readonly edits: readonly Edit[];
}

/** The Head the deployment wrote for a record, which its writer's device places as its own. */
export interface Written {
  readonly base: number;
  readonly writer: Writer;
  readonly clock: number;
  readonly resolved: readonly Edit[];
}

/** What a run's deployment or a device counted that a check must find zero of. */
export class Tally {
  drops = 0;
  purges = 0;
  errors = 0;
  first: string | undefined;

  fail(what: string): void {
    this.errors += 1;
    this.first ??= what;
  }
}

const root = (field: Field): Uint8Array => field.root(new Hashes());

export class Deployment {
  head: Field;
  seq = 0;
  readonly #versions = new Map<number, Field>();
  /** Each writer's placed records, in counter order. */
  readonly #records = new Map<string, Folded[]>();
  readonly #heads = new Map<number, Written>();
  readonly #pins = new Map<string, number>();
  /** Each entry's base: a drop stands below every base a record past the floor read. */
  readonly #bases = new Map<number, number>();
  /** The pages the head is written to, every version kept. */
  readonly #memory = new Memory();
  readonly tally = new Tally();

  constructor(readonly kind: Kind) {
    this.head = new Field(kind);
    this.#versions.set(0, this.head.clone());
  }

  /**
   * `B` for `writer`'s record `counter` at `base`: the version there with the writer's earlier
   * records placed past it folded on, and the fold index the record itself takes.
   */
  #base(writer: Writer, base: number, counter: number): readonly [Field, number] {
    let at = base;
    while (at >= 0 && !this.#versions.has(at)) at -= 1;
    const field = (this.#versions.get(at) ?? invariant("no version")).clone();
    let index = 0;
    for (const folded of this.#records.get(writer.hex) ?? []) {
      if (folded.counter >= counter) break;
      if (folded.seq <= base) continue;
      index += 1;
      field.place(
        folded.edits,
        { writer, base: folded.base, pin: folded.pin, seq: FOLD + index, own: true, names: false },
        new Mint(folded.minter, folded.clock),
      );
    }
    return [field, index + 1];
  }

  /** The handler's write on `b`, compiled under `minter` from `clock`. */
  static #compile(
    b: Field,
    written: Value,
    placing: Placing,
    minter: Writer,
    clock: number,
  ): Edit[] {
    const changes = Diff.edits(b, written, minter, clock);
    if (changes.length === 0) return [];
    return b.resolve(Mint.renumber(changes, minter, clock), placing, new Mint(minter, clock));
  }

  /** The run's verdict on `B`: whether it merges, and the edits the deployment places. */
  #verdict(
    writer: Writer,
    counter: number,
    [base, pin, clock]: readonly [number, number, number],
    edits: readonly Edit[],
    run: (value: Value) => Value,
  ): readonly [boolean, readonly Edit[]] {
    const [b, index] = this.#base(writer, base, counter);
    let value: Value;
    try {
      value = b.value();
    } catch (error) {
      // The handler's read is refused, so it writes nothing: an empty Head.
      if (error instanceof EmbeddedInadmissibleError) return [false, []];
      throw error;
    }
    const written = run(value);
    const placing: Placing = {
      writer,
      base,
      pin,
      seq: FOLD + index,
      own: true,
      names: false,
    };
    const resolved = Deployment.#compile(b.clone(), written, placing, writer, clock);
    if (Values.bytes(resolvedBytes(resolved), resolvedBytes(edits)) === 0) return [true, resolved];
    return [false, Deployment.#compile(b, written, placing, Writer.head(writer, counter), 0)];
  }

  /** Sequence `record` of `writer`, whose handler `run` writes a value from the `B` it reads. */
  push(
    writer: Writer,
    record: Record,
    pin: number,
    run: (value: Value) => Value,
  ): readonly [Outcome, Entry] {
    const write = field(record);
    const base = write.base;
    if (write.edits.kind !== "resolved") return invariant("a record of positional edits");
    const counter = record.counter;
    const [merged, placed] = this.#verdict(
      writer,
      counter,
      [base, pin, record.clock],
      write.edits.edits,
      run,
    );
    const seq = this.seq + 1;
    const [minter, from] = merged
      ? ([writer, record.clock] as const)
      : ([Writer.head(writer, counter), 0] as const);
    const ops = this.head
      .place(placed, { writer, base, pin, seq, own: true, names: true }, new Mint(minter, from))
      .map(([path, done]) => new Op(path, done.op));
    const entry: Entry = merged
      ? {
          seq,
          writer,
          counter,
          headOf: undefined,
          refused: undefined,
          root: root(this.head),
          resolved: ops,
        }
      : {
          seq,
          writer: minter,
          counter: 0,
          headOf: { writer, counter },
          refused: undefined,
          root: root(this.head),
          resolved: ops,
        };
    if (!merged) this.#heads.set(seq, { base, writer: minter, clock: 0, resolved: placed });
    const held = this.#records.get(writer.hex) ?? [];
    this.#records.set(writer.hex, held);
    held.push({ counter, base, pin, seq, minter, clock: from, edits: placed });
    this.#commit(entry, base);
    return [merged ? "merge" : "head", entry];
  }

  #commit(entry: Entry, base: number): void {
    this.seq = entry.seq;
    this.#bases.set(entry.seq, base);
    this.#versions.set(this.seq, this.head.clone());
  }

  /** The Head the deployment wrote at `seq`, which its writer's device places as its own. */
  written(seq: number): Written | undefined {
    return this.#heads.get(seq);
  }

  /** `writer`'s pin rose to `pin`: its overrides and marks at or below it expire. */
  pin(writer: Writer, pin: number): void {
    this.#pins.set(writer.hex, pin);
    try {
      this.head.expire(writer, pin);
    } catch (error) {
      this.tally.fail(`expiry: ${error instanceof Error ? error.message : String(error)}`);
    }
  }

  #floor(): number {
    return this.#pins.size === 0 ? 0 : Math.min(...this.#pins.values());
  }

  /**
   * Drop every tombstone {@link DropLaw} allows at the head, as an entry, then purge every
   * dropped run the floor and its `named` watermark have passed: the drops' entry, when there are
   * any.
   */
  collect(): Entry | undefined {
    const floor = this.#floor();
    let low = Number.POSITIVE_INFINITY;
    for (const [seq, base] of this.#bases) if (seq > floor) low = Math.min(low, base);
    const drops = this.head.drops(floor, Number.isFinite(low) ? low : Number.MAX_SAFE_INTEGER);
    let logged: Entry | undefined;
    if (drops.length > 0) {
      const seq = this.seq + 1;
      drops.forEach((op, index) => {
        if (op.form.kind === "drop") for (const [, len] of op.form.runs) this.tally.drops += len;
        this.head.apply(op, new Tag(seq, index), undefined);
      });
      logged = {
        seq,
        writer: DEPLOYMENT,
        counter: 0,
        headOf: undefined,
        refused: undefined,
        root: root(this.head),
        resolved: drops,
      };
      this.#commit(logged, this.seq);
    }
    const before = this.head.tombstones();
    this.head.purge(floor);
    this.tally.purges += before - this.head.tombstones();
    this.#versions.set(this.seq, this.head.clone());
    return logged;
  }

  /**
   * The head written as pages and opened again from its tops: its tops' digest, and whether the
   * opened field renders the head and has its root.
   */
  reopen(): readonly [string, boolean] {
    this.#memory.stamp(this.seq);
    const tops = this.head.persist(this.#memory, new Hashes());
    const opened = Field.open(this.kind, this.#memory, tops);
    const same =
      Values.bytes(root(opened), root(this.head)) === 0 &&
      Values.bytes(Values.encode(opened.value()), Values.encode(this.head.value())) === 0;
    return [short(tops), same];
  }
}

/** One of a device's records it holds unresolved: the seq it stands on, its floor, its first clock and its resolved edits. */
interface Pending {
  readonly base: number;
  readonly pin: number;
  readonly clock: number;
  readonly edits: readonly Edit[];
}

export class Device {
  canonical: Field;
  seq = 0;
  readonly #pending = new Map<number, Pending>();
  #counter = 0;
  #clock = 0;
  /** Records the deployment settled Head, whose write the device archives. */
  archived = 0;
  readonly tally = new Tally();

  constructor(
    kind: Kind,
    readonly writer: Writer,
  ) {
    this.canonical = new Field(kind);
  }

  /**
   * What its handlers read: the canonical field with every pending record folded on in counter
   * order. A record whose edits name what the overlay no longer holds stays out.
   */
  overlay(): Field {
    let overlay = this.canonical.clone();
    for (const [counter, held] of [...this.#pending].sort(([a], [b]) => a - b)) {
      const next = overlay.clone();
      try {
        next.place(
          held.edits,
          {
            writer: this.writer,
            base: held.base,
            pin: held.pin,
            seq: FOLD + counter,
            own: true,
            names: false,
          },
          new Mint(this.writer, held.clock),
        );
        overlay = next;
      } catch (error) {
        if (!(error instanceof EmbeddedInvariantError)) throw error;
      }
    }
    return overlay;
  }

  /** The pin its records hold the field at: the lowest floor a pending record folds at, else the seq it holds. */
  get pin(): number {
    let pin = this.seq;
    let any = false;
    for (const held of this.#pending.values()) {
      pin = any ? Math.min(pin, held.pin) : held.pin;
      any = true;
    }
    return pin;
  }

  /** The floor a pending record `counter` stands at: its own. */
  floor(counter: number): number {
    return this.#pending.get(counter)?.pin ?? this.seq;
  }

  get pending(): number {
    return this.#pending.size;
  }

  /**
   * The handler's write of `run` on the overlay, resolved there and kept as a pending record: the
   * record, none when the write leaves the overlay as it is.
   */
  author(run: (value: Value) => Value): Record | undefined {
    const overlay = this.overlay();
    const written = run(overlay.value());
    const changes = Diff.edits(overlay, written, this.writer, this.#clock);
    if (changes.length === 0) return undefined;
    const counter = this.#counter;
    let pin = this.seq;
    for (const held of this.#pending.values()) pin = Math.min(pin, held.pin);
    const mint = new Mint(this.writer, this.#clock);
    const edits = overlay.resolve(
      Mint.renumber(changes, this.writer, this.#clock),
      { writer: this.writer, base: this.seq, pin, seq: FOLD + counter, own: true, names: false },
      mint,
    );
    if (edits.length === 0) return undefined;
    let since = counter;
    for (const key of this.#pending.keys()) since = Math.min(since, key);
    const record: Record = {
      counter,
      clock: this.#clock,
      since,
      fields: [
        {
          field: FIELD,
          base: this.seq,
          cap: undefined,
          edits: { kind: "resolved", edits },
          sig: undefined,
        },
      ],
    };
    this.#pending.set(counter, { base: this.seq, pin, clock: this.#clock, edits });
    this.#counter += 1;
    this.#clock = mint.clock;
    return record;
  }

  /**
   * One canonical entry, in order: this writer's own record or Head placed on its branch, every
   * other entry applied by its ids, the root checked; then its overrides expire at its pin and the
   * runs its pin has passed are purged.
   */
  receive(entry: Entry, written: Written | undefined): void {
    if (entry.seq !== this.seq + 1) invariant("an entry out of order");
    const mine = entry.writer.equals(this.writer) && this.#pending.has(entry.counter);
    const headOf = entry.headOf;
    const headed =
      headOf !== undefined && headOf.writer.equals(this.writer) && this.#pending.has(headOf.counter)
        ? headOf
        : undefined;
    if (mine) {
      const held = this.#pending.get(entry.counter) ?? invariant("a pending record");
      this.#pending.delete(entry.counter);
      const placed = this.canonical.place(
        held.edits,
        {
          writer: this.writer,
          base: held.base,
          pin: held.pin,
          seq: entry.seq,
          own: true,
          names: true,
        },
        new Mint(this.writer, held.clock),
      );
      this.#same(entry, placed);
    } else if (headed !== undefined && written !== undefined) {
      const held = this.#pending.get(headed.counter) ?? invariant("a pending record");
      this.#pending.delete(headed.counter);
      this.archived += 1;
      const placed = this.canonical.place(
        written.resolved,
        {
          writer: headed.writer,
          base: written.base,
          pin: held.pin,
          seq: entry.seq,
          own: true,
          names: true,
        },
        new Mint(written.writer, written.clock),
      );
      this.#same(entry, placed);
    } else {
      entry.resolved.forEach((op, index) =>
        this.canonical.apply(op, new Tag(entry.seq, index), entry.headOf?.writer),
      );
    }
    this.seq = entry.seq;
    if (entry.root !== undefined && Values.bytes(root(this.canonical), entry.root) !== 0)
      this.tally.fail(`the root after entry ${entry.seq}`);
    const pin = this.pin;
    this.canonical.expire(this.writer, pin);
    this.canonical.purge(pin);
  }

  /** Whether the ops its own placement gave are the entry's. */
  #same(entry: Entry, placed: readonly (readonly [Path, Placed])[]): void {
    const same =
      placed.length === entry.resolved.length &&
      placed.every(([path, done], at) => {
        const op = entry.resolved[at];
        return op !== undefined && Values.bytes(new Op(path, done.op).encode(), op.encode()) === 0;
      });
    if (!same) this.tally.fail(`own record ${entry.seq} placed apart from its entry`);
  }
}

/** A short digest of some bytes, for a trace line. */
export function short(bytes: Uint8Array): string {
  return Hex.encode(new Hasher(Domain.FILE).fixed(bytes).finish().subarray(0, 8));
}

/** The one field a harness record writes. */
export function field(record: Record): Write {
  return record.fields[0] ?? invariant("a record with no field");
}
