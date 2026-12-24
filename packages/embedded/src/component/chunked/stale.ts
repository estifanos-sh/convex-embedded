import { Rows } from "../../lib/rows";
import type { Doc, MutationCtx } from "../server";
import { Meter } from "../meter";
import { Room } from "../room";
import { type Folded, Holder } from "./holder";
import { Check } from "./check";
import { Contract } from "../contract";
import { Folds } from "./folds";
import { Frames } from "../frames";
import { FurtherReads } from "./further";
import { Log } from "./log";
import { ConvexStore } from "./store";
import type { Address } from "../../sequence/chunk/fold";
import { type Version, sameVersion } from "./version";
import type {
  Booked,
  Ask,
  Checked,
  Entered,
  Holds,
  Kept,
  Marked,
  Place,
  Row,
  Source,
  Stored,
} from "./source";

import { hostedError } from "../../lib/error";
import { Paged } from "../../server/paged";
import type { Kind } from "../../sequence/schema";
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";
import type { Ranged } from "../../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Cut } from "../../../../../docs/spec/fields/merge.yaml";
import type { Patch } from "../../../../../docs/spec/mutations/revisions.yaml";

/** {@link Hold} */
interface Rowed {
  readonly each: Holds;
  readonly row: Row;
}

/** {@link Hold} */
export class Stale implements Source {
  readonly #store: ConvexStore;

  constructor(
    private readonly ctx: MutationCtx,
    private readonly rows: ReadonlyMap<string, Row>,
    private readonly kinds: Rows<Kind>,
    private readonly room: Room,
    places: readonly Place[],
  ) {
    this.#store = new ConvexStore(ctx, new Map(places.map(({ field, rowId }) => [field, rowId])));
  }

  get now(): bigint {
    return this.ctx.meta.getSnapshotTs();
  }

  /** {@link Hold} */
  async check(asking: Ask): Promise<Checked> {
    const check = new Check(this.#store);
    const writer = await check.writer(asking.writer);
    const { row: stood } = await Contract.open(this.ctx.db);
    const fields: Checked["fields"][number][] = [];
    for (const { field, table, name, ops, unstarted } of asking.fields) {
      const { value, digest, entry, bytes } = this.#row(field);
      const snap = await check.field({
        field,
        kind: this.#kind(table, name),
        writer: asking.writer,
        whole: asking.whole,
        digest,
        ops,
        ...(unstarted === undefined ? {} : { unstarted }),
      });
      fields.push({ value, digest, ...(entry === undefined ? {} : { entry }), bytes, snap });
    }
    return { writer, stood, at: this.now, fields };
  }

  stored(field: string): Stored {
    const { value, digest, entry, bytes } = this.#row(field);
    return { value, digest, ...(entry === undefined ? {} : { entry }), bytes };
  }

  gone(field: string): boolean {
    return this.#row(field).gone !== undefined;
  }

  async bodies(
    field: string,
    incs: number[],
    version: Version,
    address?: Address,
  ): Promise<readonly Doc<"chunkBodies">[] | undefined> {
    return await new FurtherReads(this.#store).bodies(field, incs, version, address);
  }

  /** {@link Patch} */
  async kept(
    field: string,
    version: Version,
    seed: string | undefined,
  ): Promise<Uint8Array[] | undefined> {
    const head = await this.#store.head(field);
    if (head === null || (seed === undefined && sameVersion(head.version, version))) return [];
    const docs = await this.#store.folds(field, seed === undefined ? version.counter : -1);
    const at = seed === undefined ? version : Folds.rendered(docs, head, seed);
    if (at === undefined) return undefined;
    if (sameVersion(head.version, at)) return [];
    const past = seed === undefined ? docs : docs.filter((doc) => doc.counter > at.counter);
    return Folds.reached(past, at, head.version)?.map(({ records }) => records);
  }

  /** {@link Hold} {@link Cut} */
  async hold(
    fields: readonly Holds[],
    keep: { bytes: number; documents: number },
  ): Promise<readonly Entered[]> {
    const owed = { bytesWritten: keep.bytes, documentsWritten: keep.documents };
    const standing: Rowed[] = [];
    for (const each of fields) {
      const row = this.#row(each.place.field);
      if (row.gone === undefined) standing.push({ each, row });
    }
    const entered: Entered[] = [];
    if (standing.length === 0) return entered;
    const live = Stale.#byRow(standing);
    const { answers, taken, reserve } = await new Holder(this.#store, new Frames(this.ctx.db)).run(
      Paged.encode(live.map(({ each, row }) => Stale.#asked(each, row))),
      owed,
    );
    await this.#entered(live, answers, taken, entered);
    await new Meter(this.ctx).hold(Meter.plus(reserve, owed));
    return entered;
  }

  static #byRow(this: void, holding: readonly Rowed[]): Rowed[] {
    const rows = new Rows<Rowed[]>();
    for (const one of holding) {
      const { table, rowId } = one.each.place;
      rows.group(table, rowId, one);
    }
    return [...rows.entries()].flatMap(([, , each]) => each);
  }

  /** {@link Hold} */
  async #entered(
    page: readonly Rowed[],
    answers: Folded["answers"],
    taken: Folded["taken"],
    entered: Entered[],
  ): Promise<void> {
    for (const [at, answer] of answers.entries()) {
      const one = page[at];
      if (one === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "a hold answered past its ask");
      const { each, row } = one;
      if (row.room !== undefined) await this.room.folded(each.place, taken[at] ?? [], row.room);
      const { folded } = answer;
      if (folded.kind !== "folded" || !folded.entered) continue;
      const { table, rowId, name } = each.place;
      entered.push({
        table,
        rowId,
        name,
        ...(folded.shown && folded.value !== undefined ? { value: folded.value } : {}),
        version: folded.version,
        present: row.present,
        kind: each.kind,
      });
    }
  }

  /** {@link Hold}, {@link Ranged} */
  async mark(marks: Marked, verdicts: readonly Kept[], admitted: Booked): Promise<void> {
    await (await admitted.receipts(marks.writer)).hold(verdicts);
    await new Log(this.#store, admitted).mark({
      ...marks,
      forget: marks.forget.flatMap((id) => {
        const marker = this.ctx.db.normalizeId("chunkMarkers", id);
        return marker === null ? [] : [marker];
      }),
    });
    await admitted.file();
    await admitted.close();
  }

  async refuse(error: unknown): Promise<Error | undefined> {
    return await new Meter(this.ctx).refuse(error);
  }

  kind(table: string, name: string): Kind | undefined {
    return this.kinds.get(table, name);
  }

  #row(field: string): Row {
    const row = this.rows.get(field);
    if (row === undefined) throw hostedError("EMBEDDED_INVARIANT", "a held field's row unhanded");
    return row;
  }

  #kind(table: string, name: string): Kind {
    const kind = this.kind(table, name);
    if (kind === undefined) throw hostedError("EMBEDDED_INVARIANT", `${table}.${name} is held`);
    return kind;
  }

  static #asked(this: void, each: Holds, row: Row) {
    const { place, kind, own, start, named, read, digest, viewed, leaves } = each;
    return {
      ...place,
      kind,
      value: row.value,
      digest,
      ...(read === row.value || digest === row.digest
        ? {}
        : {
            read,
            ...(viewed === undefined ? {} : { viewed }),
            ...(leaves === undefined || row.digest === leaves ? {} : { moved: true as const }),
          }),
      rest: row.rest,
      ...(row.entry === undefined ? {} : { entry: row.entry }),
      own: [own],
      ...(start.kind === "unstarted" ? { unstarted: true as const } : {}),
      ...(named === undefined ? {} : { named }),
      framed: row.framed,
      ...(row.room === undefined ? {} : { room: row.room }),
    };
  }
}
