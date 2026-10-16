/**
 * Gate G1 for every kind but a text, the TypeScript half of `crates/sequence/examples/kinds/fields.rs`:
 * the v2 field run beside the oracle deployment (`sim.ts`), record for record. The oracle decides
 * each push; the candidate builds the record's `B` from the version at its base and its writer's
 * records folded on, resolves the oracle's settled record on it, places it at the head, and is
 * checked as the Rust half checks it: `B` and the head render the oracle's, its ranked ops are the
 * oracle's, a follower that applies only its ops reaches its root and rendering, its root is the
 * oracle's while ids agree outside a tree, and (G4) a tree's lazy retraction is the oracle's eager
 * set. A v2 move mints its placement's key from the record's clock (D11), so the two engines' ids
 * part at a writer's first move: the candidate keeps each oracle id's v2 id. `trace` holds the line
 * per placement, collection and expiry that both halves print (`kinds v2`).
 */
import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../src/lib/error";
import { Writer as Bytes } from "../../src/lib/writer";
import { Id, type Writer } from "../../src/sequence/id";
import type { Own } from "../../src/sequence/lanes";
import type { Canon, Change, Edit as Positional, Path } from "../../src/sequence/op";
import { Pager } from "../../src/sequence/digest";
import type { Kind } from "../../src/sequence/schema";
import { Values } from "../../src/sequence/values";
import { Field } from "../../src/sequence/v2/field";
import { Frame } from "../../src/sequence/v2/frame";
import { FOLD, Integrate } from "../../src/sequence/v2/integrate";
import { Keyed, type KeyedEdit } from "../../src/sequence/v2/keyed";
import { Mint } from "../../src/sequence/v2/mint";
import { type Edit, Op } from "../../src/sequence/v2/ops";
import { type Order, OrderPage, type Spot } from "../../src/sequence/v2/order";
import { type Key, Memory, type Nodes, type Page } from "../../src/sequence/v2/store";
import { Tag } from "../../src/sequence/v2/tag";
import type { Placed, Placing } from "../../src/sequence/v2/text";
import { Hashes, ViewPage } from "../../src/sequence/v2/view";
import { short } from "./sim";

/**
 * A page store that keeps each page as its bytes decode, and counts the pages whose bytes do not
 * come back the same.
 */
class Coded implements Nodes {
  readonly memory = new Memory();
  differ = 0;

  read(key: Key): Page {
    return this.memory.read(key);
  }

  write(page: Page): Key {
    const bytes = page.encode();
    let read: Page | undefined;
    try {
      read = page.tree === "order" ? OrderPage.decode(bytes) : ViewPage.decode(bytes);
    } catch {
      read = undefined;
    }
    if (read !== undefined && Values.bytes(read.encode(), bytes) === 0)
      return this.memory.write(read);
    this.differ += 1;
    return this.memory.write(page);
  }

  retire(key: Key): void {
    this.memory.retire(key);
  }

  drop(key: Key): void {
    this.memory.drop(key);
  }
}

/** A field's value as its one encoding, or `undefined` when it does not render. */
const rendered = (field: Field): Uint8Array | undefined => {
  try {
    return Values.encode(field.value());
  } catch {
    return undefined;
  }
};

const same = (a: Uint8Array | undefined, b: Uint8Array | undefined): boolean =>
  a === undefined || b === undefined ? a === b : Values.bytes(a, b) === 0;

/** A merged record as the candidate keeps it for later folds. */
interface Folded {
  readonly base: number;
  readonly pin: number;
  readonly seq: number;
  readonly writer: Writer;
  readonly clock: number;
  readonly edits: readonly Edit[];
}

export class Gates {
  placements = 0;
  checked = 0;
  b = 0;
  mismatches = 0;
  renders = 0;
  follower = 0;
  roots = 0;
  parted = 0;
  errors = 0;
  expired = 0;
  drops = 0;
  purges = 0;
  kept = 0;
  /** Pages the reopens wrote, and reopened fields that did not hold what the head did. */
  pages = 0;
  reopens = 0;
  reopenDiffer = 0;
  checks = 0;
  wrong = 0;
  flags = 0;
  eager = 0;
  breaks = 0;
  /**
   * Placements whose ops parted from the oracle's in the documented divergence
   * (`Candidate.#relocated`), after which the history is held to v2's own laws alone.
   */
  exempt = 0;
  readonly firsts = new Map<string, string>();

  fail(kind: string, what: string): void {
    if (!this.firsts.has(kind)) this.firsts.set(kind, what);
  }
}

const message = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

const mapped = (ids: ReadonlyMap<string, Id>, id: Id): Id => ids.get(id.key) ?? id;

const pathOf = (ids: ReadonlyMap<string, Id>, path: Path): Path =>
  path.map((step) => ("item" in step ? { item: mapped(ids, step.item) } : step));

const isObject = (value: Value): value is { [key: string]: Value } =>
  typeof value === "object" &&
  value !== null &&
  !Array.isArray(value) &&
  !(value instanceof ArrayBuffer);

/** `value` with every `_id` it renders read through `ids`. */
function renamed(value: Value, ids: ReadonlyMap<string, Id>): Value {
  if (Array.isArray(value)) return value.map((item) => renamed(item, ids));
  if (!isObject(value)) return value;
  const out: { [key: string]: Value } = {};
  for (const [key, held] of Object.entries(value)) {
    const id = key === "_id" && typeof held === "string" ? Id.parse(held) : undefined;
    out[key] = id === undefined ? renamed(held, ids) : mapped(ids, id).text;
  }
  return out;
}

const keyed = (edit: KeyedEdit): string => Bytes.encode((out) => Keyed.write(edit, out)).join(",");

const pathKey = (path: Path): string =>
  path.map((step) => ("key" in step ? `k:${step.key}` : `i:${step.item.key}`)).join("/");

const valueKey = (value: Value | undefined): string =>
  value === undefined ? "-" : Values.encode(value).join(",");

/** One canonical op as both engines are compared on, where it applied by rank, as a string. */
type Ranked =
  | { readonly kind: "delete"; readonly at: string; len: number }
  | { readonly kind: "other"; readonly text: string };

/** Consecutive deletes at one rank as one, as the old engine's walker emits them. */
function join(out: Ranked[], ranked: Ranked): void {
  const last = out[out.length - 1];
  if (last?.kind === "delete" && ranked.kind === "delete" && last.at === ranked.at) {
    last.len += ranked.len;
    return;
  }
  out.push(ranked);
}

const rankedKey = (out: readonly Ranked[]): string =>
  out
    .map((held) => (held.kind === "delete" ? `delete ${held.at} ${held.len}` : held.text))
    .join("\n");

const hasTree = (kind: Kind): boolean => {
  if (kind.kind === "tree") return true;
  if (kind.kind === "list") return hasTree(kind.item);
  if (kind.kind === "map") return kind.fields.some(([, nested]) => hasTree(nested));
  return false;
};

export class Candidate {
  readonly gates = new Gates();
  /** One line per placement, collection and expiry, when kept. */
  trace: string[] | undefined;
  #field: Field;
  readonly #follower: Field;
  readonly #versions = new Map<number, Field>();
  readonly #folded = new Map<string, Map<number, Folded>>();
  /** Each oracle id's v2 id, and back. */
  readonly #ids = new Map<string, readonly [Id, Id]>();
  readonly #forward = new Map<string, Id>();
  readonly #back = new Map<string, Id>();
  /** What each writer's earlier records' moves minted past the old engine's clock. */
  readonly #offsets = new Map<string, number>();
  #parted = false;
  readonly #tree: boolean;
  /** The head parted from the oracle's in the documented divergence: oracle checks stop. */
  #diverged = false;
  /** Every run a writer's override has relocated at the head, by its writer and first item. */
  readonly #relocations = new Set<string>();
  /** The newest seq placed. */
  #seq = 0;
  /** Each placed row's base, for the drop rule's `low`. */
  readonly #bases: number[] = [];
  readonly #hashes = new Hashes();
  /** The pages the head's reopens wrote, every version kept, each through its codec. */
  readonly #store = new Coded();

  constructor(readonly kind: Kind) {
    this.#field = new Field(kind);
    this.#versions.set(0, this.#field.clone());
    this.#follower = this.#field.clone();
    this.#tree = hasTree(kind);
  }

  /** A record's floor: the lowest base among it and its writer's records its `B` folds. */
  #floor(writer: Writer, base: number, counter: number): number {
    let floor = base;
    for (const [held, folded] of this.#folded.get(writer.hex) ?? [])
      if (held < counter && folded.seq > base) floor = Math.min(floor, folded.base);
    return floor;
  }

  #version(base: number): Field {
    let best: number | undefined;
    for (const seq of this.#versions.keys())
      if (seq <= base && (best === undefined || seq > best)) best = seq;
    const version = best === undefined ? undefined : this.#versions.get(best);
    if (version === undefined)
      throw new EmbeddedInvariantError("sequence: no version at or below the base");
    return version;
  }

  #base(writer: Writer, base: number, counter: number): Field {
    const field = this.#version(base).clone();
    const folded = [...(this.#folded.get(writer.hex) ?? [])]
      .filter(([held]) => held < counter)
      .sort(([a], [b]) => a - b);
    for (const [held, record] of folded) {
      if (record.seq <= base) continue;
      const placing: Placing = {
        writer,
        base: record.base,
        pin: record.pin,
        seq: FOLD + held,
        own: true,
        names: false,
      };
      try {
        field.place(record.edits, placing, new Mint(record.writer, record.clock));
      } catch (error) {
        throw new EmbeddedInvariantError(`fold: ${message(error)}`);
      }
    }
    return field;
  }

  #name(old: Id, fresh: Id): void {
    if (!old.equals(fresh)) this.#parted = true;
    this.#ids.set(old.key, [old, fresh]);
    this.#forward.set(old.key, fresh);
    this.#back.set(fresh.key, old);
  }

  /** The record's changes in v2 ids, and the ids its mint walk gives the oracle's fresh ones. */
  #changes(own: Own, clock: number): readonly [Positional[], number] {
    let old = own.clock;
    let fresh = clock;
    let moves = 0;
    for (const edit of own.edits) {
      const change = edit.change;
      if (change.kind === "insert")
        for (const _ of change.text) {
          this.#name(new Id(own.writer, old), new Id(own.writer, fresh));
          old += 1;
          fresh += 1;
        }
      else if (change.kind === "place")
        for (const _ of change.values) {
          this.#name(new Id(own.writer, old), new Id(own.writer, fresh));
          old += 1;
          fresh += 1;
        }
      else if (change.kind === "move") {
        fresh += 1;
        moves += 1;
      }
    }
    const ids = this.#forward;
    const map = (id: Id | undefined): Id | undefined =>
      id === undefined ? undefined : mapped(ids, id);
    const edits = own.edits.map((edit): Positional => {
      const change = edit.change;
      let out: Change = change;
      if (change.kind === "place") out = { ...change, parent: map(change.parent) };
      else if (change.kind === "retract")
        out = { ...change, parent: map(change.parent), id: mapped(ids, change.id) };
      else if (change.kind === "move")
        out = { ...change, from: map(change.from), to: map(change.to), id: mapped(ids, change.id) };
      return { path: pathOf(ids, edit.path), change: out };
    });
    return [edits, moves];
  }

  /**
   * One push the oracle decided: `own` its settled record, `b` the value its `B` rendered, its
   * entry's seq, ops, root and whether it is a Head, and the oracle's head after it and its
   * retracted items.
   */
  push(
    writer: Writer,
    counter: number,
    base: number,
    own: Own,
    b: Value,
    entry: readonly [number, readonly Canon[], Uint8Array, boolean],
    oracle: readonly [Value, ReadonlySet<string>],
  ): void {
    const [seq, ops, root, headed] = entry;
    const gates = this.gates;
    gates.placements += 1;
    const offset = own.writer.equals(writer) ? (this.#offsets.get(writer.hex) ?? 0) : 0;
    const clock = own.clock + offset;
    const [changes, moves] = this.#changes(own, clock);
    if (own.writer.equals(writer))
      this.#offsets.set(writer.hex, (this.#offsets.get(writer.hex) ?? 0) + moves);
    const floor = this.#floor(writer, base, counter);
    const folding: Placing = {
      writer,
      base,
      pin: floor,
      seq: FOLD + counter,
      own: true,
      names: false,
    };
    let edits: Edit[];
    try {
      const field = this.#base(writer, base, counter);
      edits = field.resolve(changes, folding, new Mint(own.writer, clock));
      gates.checked += 1;
      let rendered: Value | undefined;
      try {
        rendered = renamed(this.#base(writer, base, counter).value(), this.#back);
      } catch {
        rendered = undefined;
      }
      if (!this.#diverged && (rendered === undefined || !Values.equal(rendered, b))) {
        gates.b += 1;
        gates.fail("b", `B of ${counter} at ${base}`);
      }
    } catch (error) {
      // Once parted, the oracle's records stand on its own head, not v2's.
      if (!this.#diverged) {
        gates.errors += 1;
        gates.fail("error", `push ${counter}: resolve: ${message(error)}`);
      }
      edits = [];
    }
    const placing: Placing = { writer, base, pin: floor, seq, own: true, names: true };
    const before = this.#field.clone();
    const listed = this.#listPath();
    if (listed !== undefined)
      for (const sibling of before.list(listed).siblings())
        for (const held of sibling.overrides)
          this.#relocations.add(`${held.writer.hex}:${held.first.key}`);
    let placed: (readonly [Path, Placed])[];
    try {
      placed = this.#field.place(edits, placing, new Mint(own.writer, clock));
    } catch (error) {
      gates.errors += 1;
      gates.fail("error", `place ${counter}: ${message(error)}`);
      placed = [];
    }
    const folds = this.#folded.get(writer.hex) ?? new Map<number, Folded>();
    this.#folded.set(writer.hex, folds);
    folds.set(counter, { base, pin: floor, seq, writer: own.writer, clock, edits });
    const parts = rankedKey(this.#ranked(placed)) !== rankedKey(this.#coalesce(ops));
    if (!this.#diverged && parts && this.#relocated(before, writer, base, floor)) {
      this.#diverged = true;
      gates.exempt += 1;
      gates.fail("exempt", `placement of ${counter} at ${seq}`);
    }
    if (!this.#diverged && parts) {
      gates.mismatches += 1;
      gates.fail("ops", `placement of ${counter} at ${seq}`);
    }
    let rendered: Value | undefined;
    try {
      rendered = renamed(this.#field.value(), this.#back);
    } catch {
      rendered = undefined;
    }
    if (!this.#diverged && (rendered === undefined || !Values.equal(rendered, oracle[0]))) {
      gates.renders += 1;
      gates.fail("render", `head after ${seq}`);
    }
    const owner = headed ? writer : undefined;
    placed.forEach(([path, held], index) => {
      try {
        this.#follower.apply(new Op(path, held.op), new Tag(seq, index), owner);
      } catch (error) {
        gates.errors += 1;
        gates.fail("error", `follower at ${seq}: ${message(error)}`);
      }
    });
    let rooted: Uint8Array | undefined;
    try {
      rooted = this.#field.root(this.#hashes);
    } catch {
      rooted = undefined;
    }
    if (this.trace !== undefined) {
      const bytes = Bytes.encode((out) => {
        for (const [path, held] of placed) new Op(path, held.op).write(out);
      });
      let value: Uint8Array;
      try {
        value = Values.encode(this.#field.value());
      } catch {
        value = new Uint8Array(0);
      }
      this.trace.push(
        `v2 seq=${seq} ops=${short(bytes)} root=${rooted === undefined ? "error" : short(rooted)} value=${short(value)}`,
      );
    }
    let follows: Uint8Array | undefined;
    try {
      follows = this.#follower.root(new Hashes());
    } catch {
      follows = undefined;
    }
    if (rooted === undefined || follows === undefined || Values.bytes(rooted, follows) !== 0) {
      gates.follower += 1;
      gates.fail("follower", `follower root after ${seq}`);
    }
    const value = (field: Field): Uint8Array | undefined => {
      try {
        return Values.encode(field.value());
      } catch {
        return undefined;
      }
    };
    const theirs = value(this.#follower);
    const ours = value(this.#field);
    if (
      theirs === undefined
        ? ours !== undefined
        : ours === undefined || Values.bytes(theirs, ours) !== 0
    ) {
      gates.follower += 1;
      gates.fail("follower", `follower render after ${seq}`);
    }
    if (!this.#parted && !this.#tree && !this.#diverged) {
      gates.roots += 1;
      if (rooted === undefined || Values.bytes(rooted, root) !== 0) {
        gates.parted += 1;
        gates.fail("root", `oracle root after ${seq}`);
      }
    }
    if (this.#tree && seq % 8 === 0 && !this.#diverged) this.#retractions(oracle[1]);
    this.#seq = seq;
    this.#bases.push(base);
    this.#versions.set(seq, this.#field.clone());
  }

  /** The list or tree a schema holds, where it does. */
  #listPath(): Path | undefined {
    return this.kind.kind === "list" || this.kind.kind === "tree" ? [] : this.#treePath();
  }

  #treePath(): Path | undefined {
    if (this.kind.kind === "tree") return [];
    if (this.kind.kind === "map") {
      const found = this.kind.fields.find(([, kind]) => kind.kind === "tree");
      return found === undefined ? undefined : [{ key: found[0] }];
    }
    return undefined;
  }

  /**
   * Drop every placement a move or a law took out that §8.2 allows at the head (its removal at or
   * below the floor and every queued base, and no placement past the floor naming it), then purge
   * every dropped run the floor and its `named` watermark have passed that no override carries or
   * names (FIX 3).
   */
  collect(floor: number): void {
    const path = this.#listPath();
    if (path === undefined) return;
    const head = this.#seq + 1;
    let low = Number.POSITIVE_INFINITY;
    for (const base of this.#bases.slice(floor)) low = Math.min(low, base);
    this.#dropped(head, floor, low);
    let list;
    try {
      list = this.#field.list(path);
    } catch {
      return;
    }
    const drops: (readonly [Id, number])[] = [];
    const purges: (readonly [Id, number])[] = [];
    for (const sibling of list.siblings()) {
      let runs;
      try {
        runs = sibling.order.runs();
      } catch {
        this.gates.errors += 1;
        return;
      }
      const overridden = new Set<string>();
      for (const held of sibling.overrides) {
        overridden.add(held.first.key);
        if (held.under.kind === "after") overridden.add(held.under.id.key);
      }
      for (const run of runs) {
        if (run.named > floor) continue;
        const retracted = run.retracted;
        if ((run.deleted ?? retracted) !== undefined && run.dropped === undefined) {
          let start: number | undefined;
          for (let offset = 0; offset <= run.len; offset++) {
            const removed = Tag.oldest(run.deletedAt(offset), retracted);
            const take =
              offset < run.len &&
              removed !== undefined &&
              removed.seq <= floor &&
              removed.seq <= low;
            if (take && start === undefined) start = offset;
            else if (!take && start !== undefined) {
              drops.push([run.first.add(start), offset - start]);
              start = undefined;
            }
          }
        } else if (run.dropped !== undefined && run.dropped <= floor) {
          let named = false;
          for (let offset = 0; offset < run.len; offset++)
            if (overridden.has(run.first.add(offset).key)) named = true;
          if (!named) purges.push([run.first, run.len]);
        }
      }
    }
    const gates = this.gates;
    const before = [gates.drops, gates.purges, gates.kept] as const;
    for (const [first, len] of drops) {
      try {
        list.dropIds(first, len, head);
      } catch (error) {
        gates.errors += 1;
        gates.fail("error", `drop: ${message(error)}`);
      }
      gates.drops += len;
    }
    for (const [first, len] of purges) {
      try {
        if (list.purge(first, len)) gates.purges += 1;
        else gates.kept += 1;
      } catch (error) {
        gates.errors += 1;
        gates.fail("error", `purge: ${message(error)}`);
      }
    }
    this.trace?.push(
      `v2 collect head=${head} floor=${floor} drops=${gates.drops - before[0]} purges=${gates.purges - before[1]} kept=${gates.kept - before[2]}`,
    );
    this.#versions.set(head, this.#field.clone());
  }

  /** Expire each writer's overrides and FIX 4 marks its pin has reached. */
  expire(pins: readonly (readonly [Writer, number])[]): void {
    const before = this.gates.expired;
    for (const [writer, pin] of pins)
      try {
        this.gates.expired += this.#field.expire(writer, pin);
      } catch (error) {
        this.gates.errors += 1;
        this.gates.fail("error", `expiry: ${message(error)}`);
      }
    this.trace?.push(`v2 expire seq=${this.#seq} gone=${this.gates.expired - before}`);
    this.#versions.set(this.#seq, this.#field.clone());
  }

  /** G4: every item a tree holds against the oracle's eager retracted set. */
  #retractions(eager: ReadonlySet<string>): void {
    const path = this.#treePath();
    if (path === undefined) return;
    let list;
    try {
      list = this.#field.list(path);
    } catch {
      return;
    }
    const gates = this.gates;
    let flags = 0;
    for (const [oldKey, [, fresh]] of this.#ids) {
      let orphan: boolean;
      try {
        orphan = list.orphan(fresh);
      } catch {
        orphan = true;
      }
      if (!list.holds(fresh) || orphan) continue;
      gates.checks += 1;
      try {
        const lazy = list.retracted(fresh);
        if ((lazy !== undefined) !== eager.has(oldKey)) {
          gates.wrong += 1;
          gates.fail("g4", `${oldKey}: lazy ${lazy !== undefined}, eager ${eager.has(oldKey)}`);
        }
      } catch (error) {
        gates.errors += 1;
        gates.fail("error", `retracted: ${message(error)}`);
      }
      try {
        if (list.flagged(fresh)) flags += 1;
      } catch {
        // An item whose newest placement the list cannot read is counted unflagged, as the Rust half counts it.
      }
    }
    gates.flags = Math.max(gates.flags, flags);
    gates.eager = Math.max(gates.eager, eager.size);
    if (flags > eager.size) gates.breaks += 1;
  }

  #parent(path: Path, key: Id): Id | undefined {
    try {
      return this.#field.list(path).holder(key);
    } catch {
      return undefined;
    }
  }

  #ranked(placed: readonly (readonly [Path, Placed])[]): Ranked[] {
    const out: Ranked[] = [];
    for (const [path, held] of placed) {
      const at = pathKey(path);
      const form = held.op;
      let ranked: Ranked;
      if (form.kind === "text" && form.op.kind === "insert")
        ranked = {
          kind: "other",
          text: `insert ${at} ${held.rank} ${form.op.first.key} ${form.op.text}`,
        };
      else if (form.kind === "text")
        ranked = { kind: "delete", at: `${at} ${held.rank}`, len: held.len };
      else if (form.kind === "mark")
        ranked = {
          kind: "other",
          text: `mark ${at} ${held.rank} ${held.len} ${form.op.key} ${valueKey(form.op.value)}`,
        };
      else if (form.kind === "list" && form.op.kind === "place")
        ranked = {
          kind: "other",
          text: `place ${at} ${form.op.parent?.key ?? "-"} ${held.rank} ${form.op.items
            .map(([key, content]) =>
              content.kind === "value"
                ? `${key.key}=${valueKey(content.value)}`
                : `${content.item.key}=-`,
            )
            .join(";")}`,
        };
      else if (form.kind === "list" && form.op.kind === "unplace")
        ranked = {
          kind: "other",
          text: `unplace ${at} ${this.#parent(path, form.op.target)?.key ?? "-"} ${held.rank} ${held.len} ${form.op.retract}`,
        };
      else if (form.kind === "list" && form.op.kind === "retract")
        ranked = {
          kind: "other",
          text: `unplace ${at} ${this.#parent(path, form.op.interval.first)?.key ?? "-"} ${held.rank} ${held.len} true`,
        };
      else if (form.kind === "keyed")
        ranked = { kind: "other", text: `keyed ${at} ${keyed(form.op)}` };
      else continue;
      join(out, ranked);
    }
    return out;
  }

  #coalesce(ops: readonly Canon[]): Ranked[] {
    const ids = this.#forward;
    const out: Ranked[] = [];
    for (const canon of ops) {
      const at = pathKey(pathOf(ids, canon.path));
      const op = canon.op;
      let ranked: Ranked;
      switch (op.kind) {
        case "insert":
          ranked = {
            kind: "other",
            text: `insert ${at} ${op.rank} ${mapped(ids, op.first).key} ${op.text}`,
          };
          break;
        case "delete":
          ranked = { kind: "delete", at: `${at} ${op.rank}`, len: op.len };
          break;
        case "mark":
          ranked = {
            kind: "other",
            text: `mark ${at} ${op.rank} ${op.len} ${op.key} ${valueKey(op.value)}`,
          };
          break;
        case "place":
          ranked = {
            kind: "other",
            text: `place ${at} ${op.parent === undefined ? "-" : mapped(ids, op.parent).key} ${op.rank} ${op.items
              .map(([id, value]) => `${mapped(ids, id).key}=${valueKey(value)}`)
              .join(";")}`,
          };
          break;
        case "unplace":
          ranked = {
            kind: "other",
            text: `unplace ${at} ${op.parent === undefined ? "-" : mapped(ids, op.parent).key} ${op.rank} ${op.len} ${op.retract}`,
          };
          break;
        default:
          ranked = { kind: "other", text: `keyed ${at} ${keyed(op)}` };
      }
      join(out, ranked);
    }
    return out;
  }

  /**
   * Whether `writer`'s branch at floor `pin` reads a concurrent foreign item's right origin off a
   * run of the writer's own that an override relocates or has relocated: the divergence from the
   * old walker documented under "coordinator: authored origins", whose placements the oracle gate
   * exempts.
   */
  #relocated(head: Field, writer: Writer, base: number, pin: number): boolean {
    const path = this.#listPath();
    if (path === undefined) return false;
    let list;
    try {
      list = head.list(path);
    } catch {
      return false;
    }
    return list.siblings().some((sibling) => {
      const frame = Frame.standing(sibling.order, writer, sibling.overrides, pin);
      for (let at = 0; at < frame.total; at++)
        if (shifted(sibling.order, frame, at, writer, base, this.#relocations)) return true;
      return false;
    });
  }

  /**
   * The drops `Field.drops` allows at the head, applied to a copy of it and purged at the head:
   * their ops, the tombstones left, and the frames the copy holds.
   */
  #dropped(head: number, floor: number, low: number): void {
    const trace = this.trace;
    if (trace === undefined) return;
    const copy = this.#field.clone();
    let bytes: Uint8Array;
    let tombstones: number;
    try {
      const ops = copy.drops(floor, low);
      bytes = Bytes.encode((out) => {
        for (const op of ops) op.write(out);
      });
      ops.forEach((op, index) => copy.apply(op, new Tag(head, index), undefined));
      copy.purge(head);
      tombstones = copy.tombstones();
    } catch (error) {
      this.gates.errors += 1;
      this.gates.fail("error", `drops: ${message(error)}`);
      return;
    }
    const [overrides, marks] = copy.frames();
    trace.push(
      `v2 drops head=${head} ops=${short(bytes)} tombstones=${tombstones}/${this.#field.tombstones()} frames=${overrides.length}/${marks.length}`,
    );
  }

  /**
   * The head written to pages (the pages changed since its last reopen, at the head's seq) and
   * opened from them again, as a reopened store opens its field: the reopened field must render,
   * root and hold its lists as the head did, and it carries on as the head.
   */
  reopen(): void {
    const gates = this.gates;
    gates.reopens += 1;
    this.#store.memory.stamp(this.#seq);
    const writes = this.#store.memory.counts[1];
    let tops: Uint8Array;
    try {
      tops = this.#field.persist(this.#store, new Hashes());
    } catch (error) {
      gates.errors += 1;
      gates.fail("error", `persist: ${message(error)}`);
      return;
    }
    const pages = this.#store.memory.counts[1] - writes;
    gates.pages += pages;
    gates.reopenDiffer += this.#store.differ;
    this.#store.differ = 0;
    let opened: Field;
    try {
      opened = Field.open(this.kind, this.#store, tops);
    } catch (error) {
      gates.reopenDiffer += 1;
      gates.fail("reopen", `open at ${this.#seq}: ${message(error)}`);
      return;
    }
    const root = (field: Field): Uint8Array | undefined => {
      try {
        return field.root(new Hashes());
      } catch {
        return undefined;
      }
    };
    const path = this.#listPath();
    const runs = (field: Field): string | undefined => {
      if (path === undefined) return "";
      try {
        return field
          .list(path)
          .siblings()
          .map((sibling) => {
            let held: string;
            try {
              held = Bytes.encode((out) => {
                for (const run of sibling.order.runs()) run.write(out);
              }).join(",");
            } catch {
              held = "error";
            }
            return [sibling.parent?.key ?? "", `${held}|${sibling.overrides.length}`] as const;
          })
          .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
          .map(([parent, held]) => `${parent}:${held}`)
          .join(";");
      } catch {
        return undefined;
      }
    };
    const held =
      same(rendered(opened), rendered(this.#field)) &&
      same(root(opened), root(this.#field)) &&
      runs(opened) === runs(this.#field);
    if (this.trace !== undefined) {
      let projected: string;
      try {
        projected = short(new Pager().root(this.#field.project()));
      } catch {
        projected = "error";
      }
      this.trace.push(
        `v2 reopen seq=${this.#seq} tops=${short(tops)} pages=${pages} projected=${projected} same=${held}`,
      );
    }
    if (held) this.#field = opened;
    else {
      gates.reopenDiffer += 1;
      gates.fail("reopen", `a reopen at ${this.#seq} holds otherwise`);
    }
  }

  /** The gates' counts, as `kinds v2` ends a history's trace. */
  summary(): string {
    const g = this.gates;
    return `v2 end placements=${g.placements} b=${g.checked - g.b}/${g.checked} ops=${g.mismatches} renders=${g.renders} follower=${g.follower} roots=${g.roots - g.parted}/${g.roots} errors=${g.errors} expired=${g.expired} drops=${g.drops} purges=${g.purges} kept=${g.kept} reopens=${g.reopens - g.reopenDiffer}/${g.reopens} g4=${g.checks - g.wrong}/${g.checks} flags=${g.flags}/${g.eager} breaks=${g.breaks} exempt=${g.exempt}`;
  }

  /** Whether a gate failed: what `kinds v2` fails a history on. */
  get failed(): boolean {
    const g = this.gates;
    return (
      g.b +
        g.mismatches +
        g.renders +
        g.follower +
        g.parted +
        g.errors +
        g.wrong +
        g.breaks +
        g.reopenDiffer >
      0
    );
  }
}

/**
 * Whether the item at branch position `at` is a concurrent foreign one whose right origin, read as
 * `Integrate` reads it off the branch or as the shared order does, is a run of `writer`'s own that
 * an override relocates or has relocated (`relocations`): where it stood when the item entered
 * the writer's lane is not where it stands now.
 */
function shifted(
  order: Order,
  frame: Frame,
  at: number,
  writer: Writer,
  base: number,
  relocations: ReadonlySet<string>,
): boolean {
  const spot = frame.seek(order, at);
  if (spot === undefined) return false;
  if (Integrate.known(spot.tag.seq, spot.run.author, base, writer)) return false;
  const total = frame.total;
  let end = frame.end(order, at, spot.depth);
  while (end < total) {
    const next = frame.seek(order, end);
    if (next === undefined || Tag.compare(next.tag, spot.tag) <= 0) break;
    end = frame.end(order, end, next.depth);
  }
  const branch = frame.undropped(order, end);
  const shared = order.seek(spot.total);
  if (shared === undefined) return false;
  let tail = order.end(shared);
  while (tail < order.total) {
    const next = order.seek(tail);
    if (next === undefined || Tag.compare(next.tag, shared.tag) <= 0) break;
    tail = order.end(next);
  }
  const right = order.undropped(tail);
  const own = (held: Spot | undefined): boolean =>
    held !== undefined &&
    held.run.author.equals(writer) &&
    (held.run.under !== undefined || relocations.has(`${writer.hex}:${held.run.first.key}`));
  return own(order.seek(right)) || own(frame.seek(order, branch));
}
