import type { Value } from "convex/values";

import { Hasher } from "../../lib/digest";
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
import { Branch } from "./branch";
import { Fields } from "./fields";
import { Ids } from "./ids";
import { Store } from "./store";
import { Texts } from "./texts";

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
   * `B`: the head, which holds every hosted write committed before; empty at seq 0 before a head.
   * A text's is its value as the head renders it and nothing else: its write compiles on the head
   * where it is placed (`Batch.compiled`), so no order is read here.
   */
  async read(db: QueryCtx["db"], base: Base): Promise<Based> {
    const doc = await new Fields(db).row(this.field);
    if (doc === null) return Base.empty(this.kind);
    if (doc.roots !== undefined && Texts.of(this.kind) !== undefined) {
      const roots = decodeRoots(Bytes.of(doc.roots));
      let unsealed: Omit<Based, "token">;
      if (Texts.of(this.kind) === "rich") {
        // A rich text's marks render by the order's ranks: the order pages each mark's ends
        // stand in are read.
        const descent = await Branch.open(
          new Store(db, this.field, "", doc.seq),
          roots,
          { overrides: [], marks: [] },
          true,
          new Ids(db, this.field, doc.seq),
        );
        unsealed = {
          base: doc.seq,
          text: descent.text.render(),
          marks: (await descent.run((text) => Branch.marks(text))) ?? [],
          needs: doc.seq,
        };
      } else {
        const value = await Texts.value(db, this.field, doc.seq, roots, false);
        unsealed = { base: doc.seq, text: typeof value === "string" ? value : "", needs: doc.seq };
      }
      return { ...unsealed, token: base.seal(this.writer.bytes, this.field, unsealed) };
    }
    return await base.read(
      this.field,
      this.kind,
      this.writer.bytes,
      doc.seq,
      [],
      new Map(),
      false,
      undefined,
      true,
    );
  }

  /** Move the writer's admission past `counter` and the scalars it minted. */
  async #admit(
    db: MutationCtx["db"],
    admission: Doc<"admissions"> | null,
    counter: number,
    clock: number,
  ): Promise<void> {
    const fields = { readyThrough: counter, clock, receipts: [] };
    if (admission === null) await db.insert("admissions", { writer: this.writer.hex, ...fields });
    else await db.patch(admission._id, fields);
  }

  /**
   * Place the run's write `written`, compiled against `read`, at the head: nothing when it changes
   * nothing. A `fresh` field, one this transaction started, has no admission row to read.
   */
  async write(
    ctx: MutationCtx,
    base: Base,
    read: Based,
    written: Value,
    fresh: boolean,
  ): Promise<void> {
    base.verify(this.writer.bytes, this.field, read);
    const admission = fresh ? null : await this.#admission(ctx.db);
    const counter = (admission?.readyThrough ?? -1) + 1;
    const clock = admission?.clock ?? 0;
    const write = { field: this.field, kind: this.kind, base: read, written };
    let changes: Uint8Array;
    let count: number;
    let mints: number;
    if (read.text !== undefined) {
      // A text compiles where it is placed, on the head itself: the hosted read loads its value
      // alone, never its order.
      const minted = await new Batch(ctx).compiled(
        this.field,
        this.writer,
        counter,
        clock,
        read,
        written,
      );
      if (minted === undefined) return;
      await this.#admit(ctx.db, admission, counter, clock + minted);
      return;
    } else {
      const mint = new Mint(this.writer, clock);
      const edits = await Compile.field(ctx.db, write, this.writer, mint);
      Compile.logged(false, edits);
      changes = resolvedBytes(edits);
      count = edits.length;
      mints = mint.clock - clock;
    }
    if (count === 0) return;
    await this.#admit(ctx.db, admission, counter, clock + mints);
    await new Batch(ctx).hosted(this.field, {
      field: this.field,
      writer: Bytes.buffer(this.writer.bytes),
      hex: this.writer.hex,
      counter,
      base: read.base,
      clock,
      merged: true,
      changes: Bytes.buffer(changes),
      pin: read.base,
    });
  }
}
