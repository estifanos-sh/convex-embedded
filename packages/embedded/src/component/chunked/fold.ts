/**
 * The fold of a chunked field (build2.md §6, build3.md §1 and §3, build4.md §4, §8, §9, build5.md
 * §2 and §4): in one transaction it adopts an outside write first, then applies its slice's
 * records in cursor and counter order, each judged alone; a record that cannot apply on its own
 * cause is flipped, its ops and its correction removed together, and the rest stand at their keys
 * ("a flip is a later write of the field"). It deletes each wholly folded row, a document its
 * slice's range read holds in the transaction's cache, and inserts one marker a row that flipped a
 * device's record, so an applied record is always in an unfolded row past the cursor, the head, or
 * a marker. Its slice's writers' dictionary entries are read together, one batch of reads (wfold.md
 * 6b). It writes a fresh version whenever the chunk state changed or the row's entry is not the
 * control's.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Writer as Bytes } from "../../lib/writer";
import type { Op } from "../../sequence/chunk/op";
import type { Router } from "../../sequence/chunk/router";
import type { Doc, Id } from "../server";
import { Field, type Judged } from "./field";
import { Records } from "./records";
import { type Store, stored } from "./store";
import { type Cursor, UNFOLDED, type Version, Versions } from "./version";
import type { Collected, Settled, Wedged } from "../../../../../docs/spec/fields/log.yaml";

/** Why a fold flips a record, and the code its marker carries (build4.md §4, build5.md §4.3). */
export const FLIPS = {
  /** An insert at a key the head holds. */
  held: "EMBEDDED_INVARIANT",
  /** Keyed against a first state the field did not start from (build4.md §8, Unlanded). */
  seed: "EMBEDDED_REJECTED",
  /** Its row's field was collected after it committed (build4.md §9). */
  collected: "EMBEDDED_REJECTED",
  /** The value, or the row's document, would pass 1 MiB. */
  bound: "EMBEDDED_INADMISSIBLE",
} as const;
export type Flip = keyof typeof FLIPS;

/** {@link Settled}: the most rows one slice reads. */
export const ROWS = 1024;

export interface Asked {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  /** The row's collaborative value as the application row holds it; absent when the row is
   * gone. */
  readonly value?: string;
  /** The UTF-8 bytes of the row's other fields: the document bound is the value plus them. */
  readonly rest: number;
  /** The row's `embedded` entry for the field. */
  readonly entry?: Version;
  /** The job that runs this fold, which becomes the field's owner when it folds (hybrid.md §3). */
  readonly job?: string;
}

export type Answer =
  | { readonly kind: "idle" }
  | {
      readonly kind: "folded";
      readonly value: string;
      readonly version: Version;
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
      await this.store.delete("chunkHeads", control._id);
    }
    const rows = await this.store.rows(asked.field, UNFOLDED, this.store.snapshot, ROWS);
    for (const row of rows) {
      const records = Records.decode(row.records).records;
      await this.#mark(
        row,
        records.map((record) => ({ counter: record.counter, code: FLIPS.collected })),
      );
      await this.store.delete("chunkRows", row._id);
    }
    return { kind: "collected", flipped: this.#flips, more: rows.length >= ROWS };
  }

  /** Starts an unstarted field from its row's value (build4.md §8). */
  async #start(asked: Asked, value: string): Promise<Doc<"chunkHeads">> {
    const id: Id<"chunkHeads"> = await this.store.insert("chunkHeads", Field.first(asked, value));
    const control = await this.store.head(asked.field);
    if (control === null || control._id !== id)
      throw new EmbeddedInvariantError("chunked: a started field's control unread");
    return control;
  }

  async run(asked: Asked): Promise<Answer> {
    let control = await this.store.head(asked.field);
    if (control === null) {
      if (asked.value === undefined) return await this.#orphans(asked, null);
      if ((await this.store.oldest(asked.field, UNFOLDED)) === null) return { kind: "idle" };
      control = await this.#start(asked, asked.value);
    }
    const field = await Field.open(this.store, asked.field, false);
    if (field === undefined) throw new EmbeddedInvariantError("chunked: a control unread");
    if (asked.value === undefined) return await this.#orphans(asked, control);
    const before = field.router.clone();
    const given = { n: control.writers };
    const adopter = field.adopter(asked.value);
    let changed = false;
    if (adopter !== undefined) {
      await this.#index(field, adopter.hex, given);
      await field.adopted(asked.value);
      changed = true;
    }
    const narrowed = control.narrowed;
    const limit = narrowed ?? Number.MAX_SAFE_INTEGER;
    const rows = await this.store.rows(asked.field, control.cursor, this.store.snapshot, ROWS);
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
      const decoded = Records.decode(row.records);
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
        const ops: Op[] = [...record.ops, ...(record.correction ?? [])];
        let flip: Flip | undefined;
        if (narrowed === 0) flip = "bound";
        else if (row.seed !== undefined && row.seed !== control.seed) flip = "seed";
        else {
          await field.need(ops, own);
          const judged: Judged = field.judge(ops, own);
          if (judged.held) flip = "held";
          else if (judged.bytes > bound) flip = "bound";
          else field.apply(ops, own, judged);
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
    if (!changed && Versions.equal(asked.entry, control.version)) return { kind: "idle" };
    const doubled =
      narrowed === undefined || narrowed === 0 || applied < limit ? undefined : 2 * narrowed;
    const counter = control.version.counter + 1;
    const folded = field.finish(counter);
    const written = new Set(folded.chunks.map((chunk) => chunk.inc));
    const value =
      adopter === undefined ? field.splice(asked.value, before, written) : await field.render();
    const version: Version = { counter, nonce: this.store.nonce() };
    await this.#write(control, folded.router, folded.chunks, folded.maps);
    await this.store.patch("chunkHeads", control._id, {
      version,
      digest: Versions.digest(value),
      router: stored(Field.router(folded.router)),
      head: this.#headBytes(field, folded.router),
      next: field.next,
      writers: given.n,
      bytes: field.bytes,
      cursor,
      narrowed: doubled,
      wedge: undefined,
      ...(asked.job === undefined ? {} : { job: asked.job, bound: this.store.commit }),
    });
    return { kind: "folded", value, version, records: applied, flipped: this.#flips, more };
  }

  /** {@link Asked}'s slice narrowed after a failed fold: half the records the last one tried, or,
   * where no record ends the failure (a flip that failed, or a slice of none), {@link Wedged}
   * under `code`, the deployment's wedge pair, answered `null`. */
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
        const records = Records.decode(row.records);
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
    const narrowed = Math.floor(tried / 2);
    await this.store.patch("chunkHeads", control._id, { narrowed });
    return narrowed;
  }

  #headBytes(field: Field, router: Router): ArrayBuffer {
    const inc = router.first;
    const chunk = inc === undefined ? undefined : field.chunk(inc);
    if (chunk === undefined) throw new EmbeddedInvariantError("chunked: a head chunk unheld");
    return stored(chunk.encode());
  }

  /** The chunks and maps a fold wrote: the head chunk goes into the control, every other chunk
   * into its own document, and a chunk a re-key replaced is deleted. */
  async #write(
    control: Doc<"chunkHeads">,
    router: Router,
    chunks: readonly { readonly inc: number; encode(): Uint8Array }[],
    maps: readonly { readonly inc: number; write(out: Bytes): void }[],
  ): Promise<void> {
    const head = router.first;
    for (const chunk of chunks) {
      if (chunk.inc === head) continue;
      const held = await this.store.body(control.field, chunk.inc);
      const bytes = stored(chunk.encode());
      if (held === null)
        await this.store.insert("chunkBodies", {
          field: control.field,
          inc: chunk.inc,
          chunk: bytes,
        });
      else await this.store.patch("chunkBodies", held._id, { chunk: bytes });
    }
    for (const map of maps) {
      const out = new Bytes();
      map.write(out);
      await this.store.insert("chunkMaps", {
        field: control.field,
        inc: map.inc,
        map: stored(out.finish()),
      });
      const replaced = await this.store.body(control.field, map.inc);
      if (replaced !== null) await this.store.delete("chunkBodies", replaced._id);
    }
  }
}
