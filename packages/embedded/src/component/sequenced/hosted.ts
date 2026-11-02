import type { Value } from "convex/values";

import { Hasher } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import { Domain } from "../../lib/domain";
import { Writer } from "../../sequence/id";
import { resolvedBytes } from "../../sequence/op";
import { Mint } from "../../sequence/v2/mint";
import type { Kind } from "../../sequence/schema";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import type { Based } from "./answers";
import { Base } from "./base";
import { Batch } from "./batch";
import { Bytes } from "./bytes";
import { decodeRoots } from "../../sequence/v2/roots";
import { Compile } from "./compile";
import { Composite } from "./composite";
import { Branch } from "./branch";
import type { Fresh, Head, Placing } from "./fields";
import type { Handles } from "./handles";
import { Ids } from "./ids";
import { Store } from "./store";
import { Standing } from "./standing";
import { Texts } from "./texts";
import { Windows } from "./windows";
import { Unhosted, type Unnamed } from "./unhosted";
import type { First } from "../../../../../docs/spec/storage/component/versions.md";
import type { Carried } from "../../../../../docs/spec/storage/component/heads.md";
import type { Cost } from "../../../../../docs/spec/sync/reset.md";

/**
 * The writes of mutations no device ran (internal, scheduled, cron): each field's hosted writer
 * authors the run's compile against `B`, the head, as a record of its own, merged as authored and
 * placed by the field's sequencer in the mutation's own transaction, so a query run after it reads
 * it, as Convex's do. The writer is the deployment's (namespace `0x02`), one a field, apart from
 * the writer Head outcomes mint under; its counter and clock are its admission row's, which
 * serializes two hosted writes of one field under OCC, and its placement (`Batch.hosted`) meets a
 * sequencer batch only on what both move: the field's head row, tree and rendered value.
 */
export class Hosted {
  readonly writer: Writer;

  constructor(
    private readonly field: string,
    private readonly kind: Kind | undefined,
  ) {
    const author = new Hasher(Domain.AUTHOR).text("hosted").text(field).finish();
    const bytes = new Uint8Array(17);
    bytes[0] = 0x02;
    bytes.set(author.subarray(0, 16), 1);
    this.writer = new Writer(bytes);
  }

  async #admission(db: QueryCtx["db"]) {
    return await db
      .query("admissions")
      .withIndex("by_writer", (q) => q.eq("writer", this.writer.hex))
      .unique();
  }

  /**
   * The token of a hosted `B`, which no client hands over: `sequencer.write` takes it only from
   * `sequencer.hosted`, in the mutation's own transaction, so it is not sealed. Not empty, which
   * names a field with no head yet (`Base.empty`).
   */
  static readonly TOKEN = "hosted";

  /**
   * `B` on `doc`, the field's head as its row's read found it, which holds every hosted write
   * committed before; empty at seq 0 before a head.
   * A text's is its value as the head renders it and nothing else: its write compiles on the head
   * where it is placed (`Batch.compiled`), so no order is read here.
   */
  async read(db: QueryCtx["db"], base: Base, doc: Head | null): Promise<Based> {
    if (doc === null) return Base.empty(this.kind);
    if (doc.field !== this.field)
      throw new EmbeddedInvariantError("sequencer: a row's field filed under another's name");
    if (doc.roots !== undefined && Texts.of(this.kind) !== undefined) {
      const roots = decodeRoots(Bytes.of(doc.roots));
      const held = {
        base: doc.seq,
        needs: doc.seq,
        head: Hosted.#handed(doc),
        token: Hosted.TOKEN,
      };
      if (Texts.of(this.kind) !== "rich") {
        const value = await Texts.value(
          db,
          this.field,
          doc.seq,
          roots,
          false,
          new Store(db, this.field, "", doc.seq, undefined, Store.carried(doc)),
        );
        return { ...held, text: typeof value === "string" ? value : "" };
      }
      const store = new Store(db, this.field, "", doc.seq, undefined, Store.carried(doc));
      const descent = await Branch.open(
        store,
        roots,
        { overrides: [], marks: [] },
        true,
        new Ids(store, doc.seq),
        new Standing(db, this.field, doc.seq),
      );
      const marks = (await Branch.rendered(descent)) ?? [];
      return { ...held, text: descent.text.render(), marks };
    }
    const read = await base.read(this.field, this.kind, this.writer.bytes, doc.seq, new Map());
    return { ...read, head: Hosted.#handed(doc), token: Hosted.TOKEN };
  }

  /** {@link Carried}: a head handed through the application leaves its carried pages behind. */
  static #handed(this: void, doc: Head): Head {
    return { ...doc, carried: undefined };
  }

  /** Move the writer's admission past `counter` and the scalars it minted. */
  async #admit(
    db: MutationCtx["db"],
    admission: Doc<"admissions"> | null,
    counter: number,
    clock: number,
  ): Promise<void> {
    const fields = { readyThrough: counter, clock };
    if (admission === null) await db.insert("admissions", { writer: this.writer.hex, ...fields });
    else await db.patch(admission._id, fields);
  }

  /**
   * Place the run's write `written`, compiled against `read`, at the head, or as the first version
   * of `start`, a field with no head ({@link First}): nothing when it changes nothing. A `fresh`
   * field, one a row this transaction inserted names, has no admission row to read. Answers
   * whether it placed a record.
   */
  async write(
    ctx: MutationCtx,
    read: Based,
    written: Value,
    start: Fresh | undefined,
    fresh: boolean,
    handles: Handles | undefined,
    unnamed?: readonly Unnamed[],
  ): Promise<boolean> {
    const head = read.head;
    const id = head === undefined ? null : ctx.db.normalizeId("heads", head._id);
    const doc = start ?? (head === undefined || id === null ? null : { ...head, _id: id });
    if (doc === null) throw new EmbeddedInvariantError("sequencer: a hosted write of no field");
    const admission = fresh ? null : await this.#admission(ctx.db);
    const counter = (admission?.readyThrough ?? -1) + 1;
    const clock = admission?.clock ?? 0;
    if (read.text !== undefined) {
      // A text compiles where it is placed, on the head itself: the hosted read loads its value
      // alone, never its order.
      const minted = await new Batch(ctx, handles).compiled(
        doc,
        this.writer,
        counter,
        clock,
        read,
        written,
      );
      if (minted === undefined) return false;
      await this.#admit(ctx.db, admission, counter, clock + minted);
      return true;
    }
    const cut = Windows.cut(this.kind, read, await this.#named(ctx, read, written, unnamed));
    const write = { field: this.field, kind: this.kind, base: read, ...cut };
    const mint = new Mint(this.writer, clock);
    // The placement takes the pages the compile read.
    const { edits, pages } = await Compile.field(ctx, write, this.writer, mint, read.value);
    const changes = resolvedBytes(edits);
    Compile.logged(false, edits, changes);
    if (edits.length === 0) return false;
    await this.#admit(ctx.db, admission, counter, mint.clock);
    await new Batch(ctx, handles).hosted(
      doc,
      this.#record(counter, read.base, clock, changes),
      pages,
    );
    return true;
  }

  async #named(
    ctx: QueryCtx,
    read: Based,
    written: Value,
    unnamed: readonly Unnamed[] | undefined,
  ): Promise<Value> {
    if (unnamed === undefined || this.kind === undefined || read.state === undefined)
      return written;
    const { reach } = await Composite.open(
      ctx.db,
      this.field,
      this.kind,
      Bytes.of(read.state),
      true,
    );
    return await Unhosted.of(ctx, reach, this.kind, undefined, written, unnamed);
  }

  /**
   * Place a record this writer authored as edits of its own (`changes`, minting `minted` ids from
   * `clock`) at the head `doc`, or as the field's first when no row holds it: a restore's write,
   * sized to fit when it was planned (`Plan`): a field with no head has no admission row
   * ({@link Cost}). Answers the placements a signal ran again.
   */
  async place(
    ctx: MutationCtx,
    doc: Head | Fresh,
    changes: Uint8Array,
    clock: number,
    minted: number,
    handles: Handles | undefined,
  ): Promise<number> {
    const admission = doc._id === undefined ? null : await this.#admission(ctx.db);
    if (admission !== null && admission.clock !== clock)
      throw new EmbeddedInvariantError("sequencer: a planned write off its writer's clock");
    const counter = (admission?.readyThrough ?? -1) + 1;
    await this.#admit(ctx.db, admission, counter, clock + minted);
    return await new Batch(ctx, handles).hosted(
      doc,
      this.#record(counter, doc.seq, clock, changes),
    );
  }

  #record(counter: number, base: number, clock: number, changes: Uint8Array): Placing {
    return {
      field: this.field,
      writer: Bytes.buffer(this.writer.bytes),
      hex: this.writer.hex,
      counter,
      base,
      clock,
      merged: true,
      changes: Bytes.buffer(changes),
      pin: base,
    };
  }
}
