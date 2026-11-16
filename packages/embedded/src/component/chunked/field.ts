/**
 * A started field as one reader holds it: its control (the root container's head chunk, router
 * and owner chain, build3.md §8), the chunks and re-key maps it read, and the writer dictionary's
 * count. Every reader of a field (the check, a hosted run, the chunk answer, the fold) reads its
 * state through {@link Field.adopted}, `adopt(control version, row value)`: the chunks when the row
 * value's digest is the control's, and otherwise those chunks with `diff(render → value)` applied
 * under a writer derived from both, so every reader in an outside write's window holds the same
 * keys and the field's next fold writes them (build5.md §2.2).
 */
import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Chunk } from "../../sequence/chunk/codec";
import { Fold, type Bound, type Folded } from "../../sequence/chunk/fold";
import { Author, type El, type Inc, Key, type Run, Runs } from "../../sequence/chunk/key";
import type { Writer } from "../../sequence/id";
import { KeyMap, KeyMaps } from "../../sequence/chunk/map";
import type { Op } from "../../sequence/chunk/op";
import { Router } from "../../sequence/chunk/router";
import { Scalars, Seg, type Span, Text } from "../../sequence/chunk/text";
import type { Kind } from "../../sequence/schema";
import type { Doc } from "../server";
import { Authors } from "./authors";
import { type Fields, type Reads, stored } from "./store";
import { UNFOLDED, Versions } from "./version";
import type { Paged } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Paged}: a chunk is written again past 4 KB (build2.md §5), or past its run bound. */
export const BOUND: Bound = { bytes: 4096, chars: 4096, runs: Fold.RUNS };

/** The index a reader gives a writer the field has not indexed yet: past every index a head holds,
 * as `own` sorts (`sequence/chunk/key.ts`, Who), and the same for every reader. */
export const PENDING = 2 ** 30;

const TEXT: Kind = { kind: "text" };

const incOf = (run: Run): Inc => {
  const first = run[0];
  if (first?.kind !== "inc") throw new EmbeddedInvariantError("chunked: a key with no incarnation");
  return first.inc;
};

const utf8 = (text: string): number => {
  let n = 0;
  for (let at = 0; at < text.length; at++) {
    const unit = text.charCodeAt(at);
    if (unit < 0x80) n += 1;
    else if (unit < 0x800) n += 2;
    else if (unit >= 0xd800 && unit <= 0xdbff) {
      n += 4;
      at += 1;
    } else n += 3;
  }
  return n;
};

/** What judging a record before it applies found (build4.md §4, build5.md §4.3). */
export interface Judged {
  /** An insert at a key the state holds. */
  readonly held: boolean;
  /** The value's UTF-8 bytes once applied. */
  readonly bytes: number;
}

/** A control as a reader holds it: stored, or an unstarted field's first state in memory. */
export type Control = Fields<"chunkHeads">;

/** Where a field's value renders: its row and field name. */
export interface Place {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
}

export class Field {
  readonly #chunks = new Map<Inc, Chunk>();
  readonly #maps = new KeyMaps();
  readonly #mapped = new Set<Inc>();
  #fold: Fold;
  /** The next incarnation, past every one a re-key made. */
  next: number;
  /** Chunks read, for the counted gates. */
  reads = 0;
  bytes: number;

  private constructor(
    readonly control: Control,
    readonly router: Router,
    private readonly store: Reads,
    readonly copy: boolean,
  ) {
    const head = router.first;
    if (head !== undefined)
      this.#chunks.set(head, Chunk.decode(new Uint8Array(control.head), head));
    this.#fold = this.#open();
    this.bytes = control.bytes;
    this.next = control.next;
  }

  #open(): Fold {
    return new Fold("text", this.router, this.#maps, {
      read: (inc) => {
        const chunk = this.#chunks.get(inc);
        if (chunk === undefined)
          throw new EmbeddedInvariantError(`chunked: incarnation ${inc} read before it was loaded`);
        return this.copy ? chunk.clone() : chunk;
      },
    });
  }

  /** The field's control and head, or none for an unstarted field. `copy`: a reader that only
   * renders works on copies, so the chunks it read stay as stored. */
  static async open(store: Reads, field: string, copy: boolean): Promise<Field | undefined> {
    const control = await store.head(field);
    if (control === null) return undefined;
    const router = Router.read(new Reader(new Uint8Array(control.router)));
    return new Field(control, router, store, copy);
  }

  /** The first state of an unstarted field: its value as one chunk of incarnation 1, the
   * incarnation's own run, a pure function of the value (build4.md §8). */
  static seed(this: void, value: string): { router: Router; chunk: Chunk } {
    const segs = value.length === 0 ? [] : [Seg.of([{ kind: "inc", inc: 1 }], 0, value)];
    const chunk = new Chunk(1, new Text(segs));
    return { router: new Router([{ inc: 1, version: 0, chars: chunk.text.chars }]), chunk };
  }

  static digestSeed(this: void, value: string): string {
    return Versions.digest(Field.seed(value).chunk.encode());
  }

  /** The control an unstarted field's first fold writes (build4.md §8). */
  static first(this: void, place: Place, value: string): Control {
    const { router, chunk } = Field.seed(value);
    return {
      field: place.field,
      table: place.table,
      rowId: place.rowId,
      name: place.name,
      version: { counter: 0, nonce: "" },
      digest: Versions.digest(value),
      router: stored(Field.router(router)),
      head: stored(chunk.encode()),
      next: 2,
      writers: 0,
      bytes: utf8(value),
      seed: Field.digestSeed(value),
      cursor: UNFOLDED,
    };
  }

  /** An unstarted field as its first state stands, which a device keys against until a fold
   * starts it. */
  static seeded(this: void, store: Reads, place: Place, value: string): Field {
    const control = Field.first(place, value);
    return new Field(
      control,
      Router.read(new Reader(new Uint8Array(control.router))),
      store,
      false,
    );
  }

  get field(): string {
    return this.control.field;
  }

  /** A chunk of the field, read once. */
  async load(inc: Inc): Promise<Chunk> {
    const held = this.#chunks.get(inc);
    if (held !== undefined) return held;
    const doc = await this.store.body(this.field, inc);
    if (doc === null)
      throw new EmbeddedInvariantError(`chunked: the router names incarnation ${inc} unstored`);
    const chunk = Chunk.decode(new Uint8Array(doc.chunk), inc);
    this.reads += 1;
    this.#chunks.set(inc, chunk);
    return chunk;
  }

  /** The maps a span's stale incarnation goes through, read once each. */
  async #map(inc: Inc): Promise<void> {
    if (this.router.holds(inc) || this.#mapped.has(inc)) return;
    this.#mapped.add(inc);
    const doc = await this.store.map(this.field, inc);
    if (doc === null) return;
    const map = KeyMap.read(new Reader(new Uint8Array(doc.map)));
    this.#maps.insert(map);
    for (const entry of map.entries) await this.#map(entry.inc);
  }

  /** Loads what `ops` reach: the maps their stale keys go through and the chunks they land in. */
  async need(ops: readonly Op[], own: number): Promise<void> {
    for (const op of ops)
      for (const span of op.spans) {
        await this.#map(incOf(span.run));
        for (const piece of this.#fold.current(span, own)) await this.load(incOf(piece.run));
      }
  }

  /** Whether every chunk `ops` reach is one this state holds: ops keyed against a later state
   * name an incarnation a stale snapshot has not stored yet. */
  async knows(ops: readonly Op[], own: number): Promise<boolean> {
    for (const op of ops)
      for (const span of op.spans) {
        await this.#map(incOf(span.run));
        for (const piece of this.#fold.current(span, own))
          if (!this.router.holds(incOf(piece.run))) return false;
      }
    return true;
  }

  /** Every chunk, in router order. */
  async all(): Promise<Chunk[]> {
    const out: Chunk[] = [];
    for (const entry of this.router.entries) out.push(await this.load(entry.inc));
    return out;
  }

  /** The field's value, rendered from every chunk. */
  async render(): Promise<string> {
    const value = Fold.render(TEXT, Fold.alone(this.router, await this.all()));
    if (typeof value !== "string")
      throw new EmbeddedInvariantError("chunked: a text field that renders no string");
    return value;
  }

  /** {@link Field.adopted}'s writer, when the value is not the chunks'. */
  adopter(value: string): Writer | undefined {
    const digest = Versions.digest(value);
    return digest === this.control.digest
      ? undefined
      : Authors.adopt(this.field, this.control.version, digest);
  }

  /** `adopt(control version, row value)`: the ops that take the chunks to `value`, applied, or
   * none when they agree. The adoption's writer takes the next dictionary index, which the fold
   * that writes it gives first. */
  async adopted(value: string): Promise<Op[]> {
    if (this.adopter(value) === undefined) return [];
    const chunks = await this.all();
    const author = Author.device(this.control.writers);
    const ops = Fold.diff(
      TEXT,
      Fold.alone(this.router, chunks),
      value,
      author,
      { next: 0 },
      0,
    ).flatMap((edited) => edited.ops);
    for (const op of ops) this.step(op, this.control.writers);
    this.bytes = utf8(value);
    return ops;
  }

  /** Whether `piece`'s first char, or any char of it a segment after holds, stands already. */
  #holds(text: Text, piece: Span): boolean {
    const index = text.upper(this.router, Key.char(piece.run, piece.off)) - 1;
    const seg = text.segs[index];
    if (
      seg !== undefined &&
      Runs.equal(seg.run, piece.run) &&
      piece.off >= seg.off &&
      piece.off < seg.end
    )
      return true;
    const next = text.segs[index + 1];
    return (
      next !== undefined &&
      Runs.equal(next.run, piece.run) &&
      next.off > piece.off &&
      next.off < piece.off + piece.len
    );
  }

  /** The UTF-8 bytes of the chars of `piece` the state holds. */
  #covered(text: Text, piece: Span): number {
    let bytes = 0;
    for (const seg of text.segs) {
      const lo = Math.max(seg.off, piece.off);
      const hi = Math.min(seg.end, piece.off + piece.len);
      if (lo < hi && Runs.equal(seg.run, piece.run))
        bytes += utf8(seg.part(lo - seg.off, hi - seg.off).text);
    }
    return bytes;
  }

  /** A record's ops judged on the state before they apply: no op is applied. */
  judge(ops: readonly Op[], own: number): Judged {
    let held = false;
    let bytes = this.bytes;
    for (const op of ops)
      for (const span of op.spans)
        for (const piece of this.#fold.current(span, own)) {
          const text = this.#fold.chunk(incOf(piece.run)).text;
          if (op.kind === "insert") {
            if (this.#holds(text, piece)) held = true;
          } else if (op.kind === "delete") bytes -= this.#covered(text, piece);
        }
    for (const op of ops) if (op.kind === "insert") bytes += utf8(op.text);
    return { held, bytes };
  }

  /** One op of the writer of index `own`, in commit order. */
  step(op: Op, own: number): void {
    this.#fold.step(op, own);
  }

  /** A record's ops applied, its bytes the ones {@link judge} found. */
  apply(ops: readonly Op[], own: number, judged: Judged): void {
    for (const op of ops) this.step(op, own);
    this.bytes = judged.bytes;
  }

  /** Writes back every chunk the fold touched, re-keying past {@link BOUND}, at `version`. */
  finish(version: number): Folded {
    const next = { inc: this.next };
    const folded = this.#fold.finish(BOUND, next, version);
    this.next = next.inc;
    for (const chunk of folded.chunks) this.#chunks.set(chunk.inc, chunk);
    this.#fold = this.#open();
    return folded;
  }

  /** The value, spliced from `old` (the row's value, which the chunks rendered as the router
   * `before` stood) and the chunks a fold wrote, so a fold reads no untouched chunk. */
  splice(old: string, before: Router, written: ReadonlySet<Inc>): string {
    const at = new Map<Inc, [number, number]>();
    let offset = 0;
    for (const entry of before.entries) {
      at.set(entry.inc, [offset, entry.chars]);
      offset += entry.chars;
    }
    let out = "";
    for (const entry of this.router.entries) {
      const chunk = this.#chunks.get(entry.inc);
      if (written.has(entry.inc) || at.get(entry.inc) === undefined) {
        if (chunk === undefined)
          throw new EmbeddedInvariantError(`chunked: incarnation ${entry.inc} written unheld`);
        out += chunk.text.render();
        continue;
      }
      const [from, chars] = at.get(entry.inc) ?? [0, 0];
      const a = Scalars.unit(old, from);
      out += old.slice(a, a + Scalars.unit(old.slice(a), chars));
    }
    return out;
  }

  /** The value as `S` stands, the router unchanged since the field opened: each chunk read
   * rendered, every other one sliced from `value`, which the chunks rendered as the control
   * stands. */
  spliced(value: string): string {
    let out = "";
    let unit = 0;
    for (const entry of this.router.entries) {
      const units = Scalars.unit(value.slice(unit), entry.chars);
      const chunk = this.#chunks.get(entry.inc);
      out += chunk === undefined ? value.slice(unit, unit + units) : chunk.text.render();
      unit += units;
    }
    return out;
  }

  /** The chunks that cover chars `from` to `to` of {@link spliced}'s value, each with the char it
   * starts at, and the char past the last. */
  #covering(from: number, to: number): { entries: { inc: Inc; at: number }[]; past: number } {
    let at = 0;
    const entries: { inc: Inc; at: number }[] = [];
    for (const entry of this.router.entries) {
      const chars = this.#chunks.get(entry.inc)?.text.chars ?? entry.chars;
      const next = at + chars;
      const covers = next > from && at < Math.max(to, from + 1);
      const empty = chars === 0 && at >= from && at <= to;
      if (covers || empty) entries.push({ inc: entry.inc, at });
      at = next;
    }
    return { entries, past: at };
  }

  /** The chunks covering chars `from` to `to` that this reader has not read. */
  unread(from: number, to: number): Inc[] {
    return this.#covering(from, to)
      .entries.map((entry) => entry.inc)
      .filter((inc) => !this.#chunks.has(inc));
  }

  /** Reads each of `incs` its store holds: the ones it does not hold. */
  async gather(incs: readonly Inc[]): Promise<Inc[]> {
    const out: Inc[] = [];
    for (const inc of incs) {
      const doc = await this.store.body(this.field, inc);
      if (doc === null) out.push(inc);
      else this.hold(doc);
    }
    return out;
  }

  /** A chunk read past the reader's own reads, on a snapshot at the control's version. */
  hold(doc: Doc<"chunkBodies">): void {
    if (this.#chunks.has(doc.inc)) return;
    this.#chunks.set(doc.inc, Chunk.decode(new Uint8Array(doc.chunk), doc.inc));
    this.reads += 1;
  }

  /** The chunks read that cover chars `from` to `to` of {@link spliced}'s value, as one text, with
   * the chars they start and end at; none when one of them was not read. */
  window(from: number, to: number): { chunks: Chunk[]; start: number; end: number } | undefined {
    const covering = this.#covering(from, to);
    const chunks: Chunk[] = [];
    let end = covering.past;
    for (const entry of covering.entries) {
      const chunk = this.#chunks.get(entry.inc);
      if (chunk === undefined) return undefined;
      chunks.push(chunk);
      end = entry.at + chunk.text.chars;
    }
    const first = covering.entries[0];
    return { chunks, start: first?.at ?? covering.past, end };
  }

  chunk(inc: Inc): Chunk | undefined {
    return this.#chunks.get(inc);
  }

  /** Ops minted on a state that resolved the writer of index `own`, spelled as its row logs
   * them: that writer's elements as `own`, which the fold resolves to its index. */
  static spell(this: void, ops: readonly Op[], own: number): Op[] {
    const unresolve = (run: Run): Run =>
      run.map((element): El =>
        element.kind === "at" && element.author.who === own
          ? { ...element, author: new Author("own", element.author.minter) }
          : element,
      );
    return ops.map((op) => ({
      ...op,
      spans: op.spans.map((span) => ({ ...span, run: unresolve(span.run) })),
    }));
  }

  static router(this: void, router: Router): Uint8Array {
    const out = new Bytes();
    router.write(out);
    return out.finish();
  }
}
