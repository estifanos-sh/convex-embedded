/**
 * The fold of a chunked field (build2.md §6, build3.md §1 and §3, build4.md §4, §8, §9, build5.md
 * §2 and §4): in one transaction it adopts an outside write first, finished under the bound on its
 * own so a device's seed of it is the state its records fold over ({@link Born}), then applies its
 * slice's records in cursor and counter order, each judged alone; a record that cannot apply on its own
 * cause is flipped, its ops and its correction removed together, and the rest stand at their keys
 * ("a flip is a later write of the field"). It deletes each wholly folded row, a document its
 * slice's range read holds in the transaction's cache, and inserts one marker a row that flipped a
 * device's record, so an applied record is always in an unfolded row past the cursor, the head, or
 * a marker. Its slice's writers' dictionary entries are read together, one batch of reads (wfold.md
 * 6b). It writes a fresh version whenever the chunk state changed or the row's entry is not the
 * one the control last wrote there, and the row's value and entry only when one of them moved
 * ({@link Versioned}).
 */
import { ConvexError, type Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Writer as Bytes } from "../../lib/writer";
import type { Edited } from "../../sequence/chunk/fold";
import type { Op } from "../../sequence/chunk/op";
import { CHAIN, PRINCIPAL, Rank } from "../../sequence/chunk/rank";
import type { Kind } from "../../sequence/schema";
import { Hex } from "../../lib/digest";
import type { Doc, Id } from "../server";
import { Field, type Judged, type Written } from "./field";
import { type Logged, Records } from "./records";
import { type Store, stored } from "./store";
import { type Cursor, UNFOLDED, type Version, sameVersion, digest } from "./version";
import type {
  Collected,
  Holding,
  Isolated,
  Settled,
  Wedged,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Born, Last, Versioned } from "../../../../../docs/spec/fields/merge.yaml";
import type { Framed, Front as FrontRule } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Front } from "../../sequence/chunk/slots";

/** Why a fold flips a record, and the code its marker carries (build4.md §4, build5.md §4.3). */
export const FLIPS = {
  /** An insert at a key the head holds. */
  held: "EMBEDDED_INVARIANT",
  /** Keyed against a first state the field did not start from (build4.md §8, Unlanded). */
  seed: "EMBEDDED_REJECTED",
  /** Its row's field was collected after it committed (build4.md §9), or a framed op of it met a
   * keyed chunk its principal's mark there at or past its stamp ({@link FrontRule}). */
  collected: "EMBEDDED_REJECTED",
  /** The value, or the row's document, would pass 1 MiB. */
  bound: "EMBEDDED_INADMISSIBLE",
  /** Its fold refused it: a tree past its depth, or an entry past the chunk bound (Depth). */
  limit: "EMBEDDED_INADMISSIBLE",
  /** Its fold, a slice of it alone, broke an engine invariant ({@link Isolated}). */
  invariant: "EMBEDDED_INVARIANT",
} as const;
export type Flip = keyof typeof FLIPS;

/** {@link Settled}: the most rows one slice reads. */
export const ROWS = 1024;

/** The last commit timestamp a row can carry: a row the transaction itself inserted holds the
 * commit placeholder, which sorts at the int64 maximum, past it. */
const END = 2n ** 63n - 2n;

/** A principal's partition key: this prefix, then the hex of its digest (`server/principal.ts`). */
const PREFIX = "ik_";

export interface Asked {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  /** The field's declared kind. */
  readonly kind: Kind;
  /** The row's collaborative value as the application row holds it; absent when the row is
   * gone. */
  readonly value?: Value;
  /** The bytes the row holds beside its value's, as Convex measures a document: the document bound
   * is the value plus them. */
  readonly rest: number;
  /** The row's `embedded` entry for the field. */
  readonly entry?: Version;
  /** The job that runs this fold, which becomes the field's owner when it folds (hybrid.md §3). */
  readonly job?: string;
  /** The rows the push this fold runs in logged, folded after the slice ({@link Holding}). */
  readonly own?: readonly Id<"chunkRows">[];
}

export type Answer =
  | { readonly kind: "idle" }
  | {
      readonly kind: "folded";
      readonly value: Value;
      readonly version: Version;
      /** Whether the row takes `value` and `version`: its value moved, or its entry did. */
      readonly shown: boolean;
      readonly records: number;
      readonly flipped: number;
      readonly more: boolean;
    }
  /** `more`: rows past the slice are left, which the handed link collects. */
  | { readonly kind: "collected"; readonly flipped: number; readonly more: boolean };

interface Flipped {
  readonly counter: number;
  readonly code: string;
}

const cursorPast = (row: Doc<"chunkRows">): Cursor => ({
  ts: typeof row.ts === "bigint" ? row.ts : 0n,
  seq: row.seq,
});

export class Folding {
  #flips = 0;
  /** Each writer's index, or none where the dictionary has none, read once a fold however many of
   * its rows the slice holds. */
  readonly #named = new Map<string, number | undefined>();

  constructor(private readonly store: Store) {}

  /** The dictionary entries of the writers not read yet, read together. */
  async #read(field: string, writers: Iterable<string>): Promise<void> {
    const unread = [...new Set(writers)].filter((writer) => !this.#named.has(writer));
    const named = await Promise.all(unread.map((writer) => this.store.name(field, writer)));
    for (const [at, writer] of unread.entries()) this.#named.set(writer, named[at]?.index);
  }

  /** The writer dictionary's index of `writer`, given now if it has none. */
  async #index(field: Field, writer: string, given: { n: number }): Promise<number> {
    await this.#read(field.field, [writer]);
    const held = this.#named.get(writer);
    if (held !== undefined) return held;
    const index = given.n++;
    await this.store.insert("chunkNames", { field: field.field, writer, index });
    this.#named.set(writer, index);
    return index;
  }

  async #mark(row: Doc<"chunkRows">, flipped: readonly Flipped[]): Promise<void> {
    if (flipped.length === 0) return;
    this.#flips += flipped.length;
    if (row.hosted !== undefined) {
      console.log("embedded-flipped", row.field, JSON.stringify(flipped));
      return;
    }
    await this.store.insert("chunkMarkers", {
      writer: row.writer,
      field: row.field,
      flipped: [...flipped],
    });
  }

  /** {@link Collected} (build4.md §9): the field of a deleted row is collected, and every row it
   * still holds flips whole, a marker each, so a device's pending record ends refused. */
  async #orphans(asked: Asked, control: Doc<"chunkHeads"> | null): Promise<Answer> {
    if (control !== null) {
      for (const doc of await this.store.bodies(asked.field))
        await this.store.delete("chunkBodies", doc._id);
      for (const doc of await this.store.maps(asked.field))
        await this.store.delete("chunkMaps", doc._id);
      for (const doc of await this.store.names(asked.field))
        await this.store.delete("chunkNames", doc._id);
      for (const doc of await this.store.states(asked.field))
        await this.store.delete("chunkApplied", doc._id);
      await this.store.delete("chunkHeads", control._id);
    }
    const rows = await this.store.rows(asked.field, UNFOLDED, this.store.snapshot, ROWS);
    for (const row of rows) {
      const records = Records.decode(row.records, row.writer).records;
      await this.#mark(
        row,
        records.map((record) => ({ counter: record.counter, code: FLIPS.collected })),
      );
      await this.store.delete("chunkRows", row._id);
    }
    return { kind: "collected", flipped: this.#flips, more: rows.length >= ROWS };
  }

  /** Starts an unstarted field from its row's value (build4.md §8). */
  async #start(asked: Asked, value: Value): Promise<Doc<"chunkHeads">> {
    const first = Field.first(asked, asked.kind, value);
    const id: Id<"chunkHeads"> = await this.store.insert("chunkHeads", first.control);
    for (const body of first.bodies)
      await this.store.insert("chunkBodies", {
        field: asked.field,
        inc: body.inc,
        chunk: stored(body.chunk),
      });
    for (const { inc, map } of first.maps)
      await this.store.insert("chunkMaps", { field: asked.field, inc, map: stored(map) });
    const control = await this.store.head(asked.field);
    if (control === null || control._id !== id)
      throw new EmbeddedInvariantError("chunked: a started field's control unread");
    return control;
  }

  /** `read`: the field's control as this transaction read it, read here when not given; one read
   * before a failed isolated fold still stands, for that fold rolled back. `refused`: the flip the
   * slice's one record takes unapplied, its isolated fold having failed on it ({@link Isolated}). */
  async run(asked: Asked, read?: Doc<"chunkHeads"> | null, refused?: Flip): Promise<Answer> {
    let control = read === undefined ? await this.store.head(asked.field) : read;
    if (control === null) {
      if (asked.value === undefined) return await this.#orphans(asked, null);
      if ((await this.store.oldest(asked.field, UNFOLDED)) === null) return { kind: "idle" };
      control = await this.#start(asked, asked.value);
    }
    const field = await Field.open(this.store, asked.field, asked.kind);
    if (field === undefined) throw new EmbeddedInvariantError("chunked: a control unread");
    if (asked.value === undefined) return await this.#orphans(asked, control);
    const given = { n: control.writers };
    const adopter = await field.adopter(asked.value);
    const counter = control.version.counter + 1;
    let changed = false;
    if (adopter !== undefined) {
      await this.#index(field, adopter.hex, given);
      await field.adopted(asked.value);
      await this.#write(field, field.finish(counter));
      changed = true;
    }
    const narrowed = control.narrowed;
    const limit = narrowed ?? Number.MAX_SAFE_INTEGER;
    const own: Doc<"chunkRows">[] = [];
    for (const id of asked.own ?? []) {
      const row = await this.store.row(id);
      if (row !== null) own.push(row);
    }
    const ordered = own.some((row) => !Folding.#commutes(field.kind, row));
    const rows = await this.store.rows(
      asked.field,
      control.cursor,
      ordered ? END : this.store.snapshot,
      ROWS,
    );
    await this.#read(
      asked.field,
      rows.map((row) => row.writer),
    );
    let cursor: Cursor = control.cursor;
    let applied = 0;
    let more = rows.length >= ROWS;
    const bound = LIMITS.documentBytes - asked.rest;
    for (const row of rows) {
      const own = await this.#index(field, row.writer, given);
      const decoded = Records.decode(row.records, row.writer);
      const records = decoded.records;
      const resumed = row.ts === control.cursor.ts && row.seq === control.cursor.seq + 1;
      const through = (resumed ? control.cursor.through : undefined) ?? Number.NEGATIVE_INFINITY;
      const flipped: Flipped[] = [];
      let last: number | undefined;
      for (const record of records) {
        if (record.counter <= through) continue;
        if (applied >= Math.max(limit, 1)) break;
        applied += 1;
        last = record.counter;
        const ops: Edited[] = [...record.ops, ...(record.correction ?? [])];
        let flip: Flip | undefined;
        if (refused !== undefined) flip = refused;
        else if (narrowed === 0) flip = "bound";
        else if (row.seed !== undefined && row.seed !== control.seed) flip = "seed";
        else {
          await field.need(ops, own);
          const judged: Judged = await field.judge(ops, own);
          if (judged.held) flip = "held";
          else if (judged.bytes > bound) flip = "bound";
          else {
            const refused = await field.apply(ops, own, judged, Folding.#rank(row, record));
            if (refused !== undefined)
              flip = refused instanceof ConvexError ? "collected" : "limit";
          }
        }
        if (flip !== undefined) flipped.push({ counter: record.counter, code: FLIPS[flip] });
        changed = true;
      }
      await this.#mark(row, flipped);
      const whole = last === undefined || last >= decoded.last;
      if (whole && last !== undefined) {
        await this.store.delete("chunkRows", row._id);
        cursor = cursorPast(row);
      } else if (last !== undefined) {
        cursor = { ...cursorPast(row), seq: row.seq - 1, through: last };
        await this.store.patch("chunkRows", row._id, { through: last });
        more = true;
        break;
      } else {
        more = true;
        break;
      }
    }
    if (!more && narrowed === undefined)
      for (const row of own) {
        await this.#own(field, row, given, bound, control.seed);
        changed = true;
      }
    const outside = !sameVersion(asked.entry, control.row);
    if (!changed && !outside) return { kind: "idle" };
    const doubled =
      narrowed === undefined || narrowed === 0 || applied < limit ? undefined : 2 * narrowed;
    const value = await field.value(asked.value);
    const drained = !more && !ordered;
    const folded = field.finish(counter, drained ? await this.#fronts([...rows, ...own]) : []);
    const version: Version = { counter, nonce: this.store.nonce() };
    const shown = outside || digest(value) !== digest(asked.value);
    await this.#write(field, folded);
    const [root, ...nested] = field.parts.map((part) => part.container);
    if (root === undefined) throw new EmbeddedInvariantError("chunked: a field with no root");
    const directory = root.shelves;
    await this.store.patch("chunkHeads", control._id, {
      version,
      ...(shown ? { row: version } : {}),
      digest: digest(value),
      router: stored(root.routed()),
      head: this.#headBytes(field),
      directory: directory === undefined ? undefined : stored(directory),
      nested:
        nested.length === 0
          ? undefined
          : nested.map((container, at) => {
              const shelves = container.shelves;
              return {
                address: [...(field.parts[at + 1]?.address ?? [])],
                router: stored(container.routed()),
                ...(shelves === undefined ? {} : { directory: stored(shelves) }),
              };
            }),
      next: field.next,
      writers: given.n,
      bytes: field.bytes,
      cursor,
      narrowed: doubled,
      wedge: undefined,
      ...(asked.job === undefined ? {} : { job: asked.job, bound: this.store.commit }),
    });
    return { kind: "folded", value, version, shown, records: applied, flipped: this.#flips, more };
  }

  /** {@link Holding}: a row of the push this fold runs in, applied after the slice and deleted,
   * the cursor left at the slice's end. A record the fold would flip throws, so the push logs its
   * call's rows for the settle, which flips it with its marker. */
  async #own(
    field: Field,
    row: Doc<"chunkRows">,
    given: { n: number },
    bound: number,
    seed: string | undefined,
  ): Promise<void> {
    if (row.seed !== undefined && row.seed !== seed) throw new ConvexError({ code: FLIPS.seed });
    const records = Records.decode(row.records, row.writer).records;
    const own = await this.#index(field, row.writer, given);
    for (const record of records) {
      const ops: Edited[] = [...record.ops, ...(record.correction ?? [])];
      await field.need(ops, own);
      const judged = await field.judge(ops, own);
      if (judged.held) throw new ConvexError({ code: FLIPS.held });
      if (judged.bytes > bound) throw new ConvexError({ code: FLIPS.bound });
      const refused = await field.apply(ops, own, judged, Folding.#rank(row, record));
      if (refused !== undefined)
        throw new ConvexError({
          code: refused instanceof ConvexError ? FLIPS.collected : FLIPS.limit,
        });
    }
    await this.store.delete("chunkRows", row._id);
  }

  /** {@link FrontRule}: in a slice that folded every row through its snapshot, the front of each
   * principal whose rows it folded: the least, over the roots registered under it at or below the
   * snapshot, of the greater of the root's base and its writers' lows, read stale. */
  async #fronts(rows: readonly Doc<"chunkRows">[]): Promise<Front[]> {
    const fronts: Front[] = [];
    const seen = new Set<string>();
    for (const row of rows) {
      const identity = row.principal;
      if (identity === undefined || seen.has(identity)) continue;
      seen.add(identity);
      const principal = Hex.decode(identity.slice(PREFIX.length));
      if (principal === undefined || !identity.startsWith(PREFIX)) continue;
      const members = await this.store.members(identity);
      const lows = await this.store.lows(members.map((member) => member.hex));
      const roots = new Map<string, number>();
      for (const [at, member] of members.entries()) {
        const low = Math.max(member.base ?? 0, lows[at] ?? 0);
        if (member.base !== undefined || low > 0)
          roots.set(member.root, Math.max(roots.get(member.root) ?? 0, low));
      }
      let stamp = Number.MAX_SAFE_INTEGER;
      for (const low of roots.values()) stamp = Math.min(stamp, low);
      if (roots.size > 0 && stamp > 0)
        fronts.push({ principal: principal.subarray(0, PRINCIPAL), stamp });
    }
    return fronts;
  }

  /** {@link Framed}: the rank of `record` of `row`, a framed record its principal's device logged;
   * none for any other. */
  static #rank(this: void, row: Doc<"chunkRows">, record: Logged): Rank | undefined {
    if (
      record.stamp === undefined ||
      record.stamp >= Number.MAX_SAFE_INTEGER ||
      row.principal === undefined
    )
      return undefined;
    const principal = Hex.decode(row.principal.slice(PREFIX.length));
    if (principal === undefined || !row.principal.startsWith(PREFIX)) return undefined;
    return new Rank(
      principal.subarray(0, PRINCIPAL),
      record.stamp,
      record.chain ?? new Uint8Array(CHAIN),
    );
  }

  /** Whether every op of `row` folds to one state whatever rows fold before or after it. A row
   * holding another folds after every row committed before it ({@link Last}): its slice reads
   * the log past the snapshot, so a row a concurrent push commits there conflicts this one. */
  static #commutes(this: void, kind: Kind, row: Doc<"chunkRows">): boolean {
    return Records.decode(row.records, row.writer).records.every((record) =>
      [...record.ops, ...(record.correction ?? [])].every((edited) =>
        edited.ops.every((op) => Folding.#commuting(kind, op)),
      ),
    );
  }

  /** Whether `op` of a field of `kind` folds to one state whatever rows fold before or after it:
   * a text's insert or delete, an item or node put or dropped, and a count field's difference. A
   * move, a hang, an item's set, a mark and every other keyed op leave what the last folded wrote,
   * a difference under a map's key included, which an unset of the key takes. */
  static #commuting(this: void, kind: Kind, op: Op): boolean {
    switch (op.kind) {
      case "insert":
      case "delete":
      case "put":
      case "drop":
      case "nest":
        return true;
      case "keyed":
        return kind.kind === "count" && op.edit.kind === "count";
      case "ahead":
        return Folding.#commuting(kind, op.op);
      case "mark":
      case "move":
      case "set":
      case "hang":
        return false;
    }
  }

  /** {@link Isolated}: the invariant an isolated fold's nested call broke, as it crossed it. */
  static broken(this: void, error: unknown): ConvexError<Value> | undefined {
    return error instanceof ConvexError &&
      typeof error.data === "object" &&
      error.data !== null &&
      Reflect.get(error.data, "code") === FLIPS.invariant
      ? error
      : undefined;
  }

  /** {@link Asked}'s slice narrowed after a failed fold: half the records the last one tried, one
   * at least, and after a slice of one, none, which flips its record unapplied; or, where no record
   * ends the failure (a flip that failed, or a slice of none), {@link Wedged} under `code`, the
   * deployment's wedge pair, answered `null`. */
  async narrow(asked: Asked, code: { code: string; digest: string }): Promise<number | null> {
    const field = asked.field;
    let control = await this.store.head(field);
    if (control === null) {
      if (asked.value === undefined) return null;
      control = await this.#start(asked, asked.value);
    }
    let tried = control.narrowed;
    if (tried === undefined) {
      tried = 0;
      const rows = await this.store.rows(field, control.cursor, this.store.snapshot, ROWS);
      for (const row of rows) {
        const records = Records.decode(row.records, row.writer);
        tried += records.last - records.first + 1;
      }
      if (tried === 0) tried = undefined;
    }
    if (tried === undefined || tried === 0) {
      await this.store.patch("chunkHeads", control._id, {
        wedge: { code: code.code, digest: code.digest },
      });
      return null;
    }
    const narrowed = control.narrowed === 1 ? 0 : Math.max(1, Math.floor(tried / 2));
    await this.store.patch("chunkHeads", control._id, { narrowed });
    return narrowed;
  }

  /** The root's head chunk, which its control holds inline: none for a keyed root. */
  #headBytes(field: Field): ArrayBuffer {
    const inc = field.router.first;
    if (inc === undefined) return stored(new Uint8Array());
    const root = field.parts[0]?.container;
    if (root === undefined) throw new EmbeddedInvariantError("chunked: a head chunk unheld");
    return stored(root.bytes(inc));
  }

  /** The documents and maps a fold wrote: the root's head chunk goes into the control, every
   * other chunk, index chunk and keyed chunk into its own document, and a chunk a re-key replaced
   * is deleted. */
  async #write(field: Field, written: readonly Written[]): Promise<void> {
    const head = field.router.first;
    const name = field.field;
    const put = async (number: number, bytes: Uint8Array): Promise<void> => {
      const held = await this.store.body(name, number);
      if (held === null)
        await this.store.insert("chunkBodies", { field: name, inc: number, chunk: stored(bytes) });
      else await this.store.patch("chunkBodies", held._id, { chunk: stored(bytes) });
    };
    for (const { address, folded, container } of written) {
      for (const chunk of folded.chunks)
        if (address.length > 0 || chunk.inc !== head)
          await put(chunk.inc, container.bytes(chunk.inc));
      for (const ids of folded.ids) await put(ids.number, container.bytes(ids.number));
      for (const slots of folded.slots) await put(slots.number, container.bytes(slots.number));
      for (const map of folded.maps) {
        const out = new Bytes();
        map.write(out);
        await this.store.insert("chunkMaps", {
          field: name,
          inc: map.inc,
          map: stored(out.finish()),
        });
        const replaced = await this.store.body(name, map.inc);
        if (replaced !== null) await this.store.delete("chunkBodies", replaced._id);
      }
    }
  }
}
