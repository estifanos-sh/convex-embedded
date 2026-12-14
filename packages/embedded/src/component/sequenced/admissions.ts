import type { Doc, Id, MutationCtx } from "../server";
import { internal } from "../_generated/api";
import { hostedError } from "../../lib/error";
import { Paged } from "../../server/paged";
import { Snapshot } from "../chunked/snapshot";
import { Unpushed } from "../chunked/unpushed";
import type { Admitted, Logged } from "../chunked/log";
import type { Fields, Patch } from "../chunked/store";
import type { Admission } from "./answers";
import { Capabilities } from "./capabilities";
import { Receipts } from "./receipts";
import { type Claimed, Replicas } from "./replicas";
import { Secret } from "./secret";
import type { Admission as AdmissionLaw } from "../../../../../docs/spec/mutations/admission.yaml";
import type { Held, Runs } from "../../../../../docs/spec/mutations/replay.yaml";
import type { Behind, Snapshot as SnapshotLaw } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Held} */
export type Settled = Omit<NonNullable<Admission>, "_id">;

/** {@link Behind} */
type Row =
  | { readonly kind: "new"; readonly row: Fields<"admissions"> }
  | {
      readonly kind: "handed";
      readonly id: Id<"admissions">;
      readonly writer: string;
      readonly owed: Patch<"admissions">;
    }
  | {
      readonly kind: "whole";
      readonly id: Id<"admissions">;
      readonly row: Fields<"admissions">;
      readonly owed: Patch<"admissions">;
    };

/** {@link AdmissionLaw}, {@link Runs}, {@link Held}, {@link Behind} */
export class Admissions implements Admitted<Logged> {
  #replicas: Replicas | undefined;
  #from = 0;
  #row: Row | undefined;
  readonly #ids = new Map<string, Id<"admissions">>();
  #capabilities: Promise<Capabilities> | undefined;
  readonly #receipts = new Map<string, Receipts>();

  constructor(
    private readonly ctx: MutationCtx,
    private readonly held: Admission | undefined,
    private readonly viewed?: Doc<"admissions"> | null,
  ) {
    if (held !== undefined && held !== null) {
      this.#ids.set(held.writer, held._id);
      this.#row = { kind: "handed", id: held._id, writer: held.writer, owed: {} };
    } else if (viewed !== undefined && viewed !== null) this.found(viewed);
  }

  async next(claimed: Claimed): Promise<Replicas> {
    const following = this.#replicas?.next(claimed);
    if (following !== undefined) return (this.#replicas = following);
    await this.close();
    this.#from = claimed.envelope.mutationId + 1;
    return (this.#replicas = await Replicas.open(
      this.ctx,
      claimed,
      this,
      this.#replicas === undefined ? this.held : this.#replicas.admission,
      this.#replicas === undefined ? this.viewed : undefined,
    ));
  }

  /** {@link SnapshotLaw}, {@link Behind} */
  static async view(
    this: void,
    ctx: MutationCtx,
    writer: string,
  ): Promise<Doc<"admissions"> | null> {
    const { writer: snap, at } = await ctx.runQuery(
      internal.chunks.view,
      { writer, whole: false, fields: Paged.encode([]) },
      { useStaleSnapshot: true },
    );
    if (at !== ctx.meta.getSnapshotTs()) throw Unpushed.encode({ kind: "unsnapshot" });
    return await new Snapshot(snap).admission(writer);
  }

  get from(): number {
    return this.#from;
  }

  /** {@link Held}, {@link Behind} */
  get admission(): Admission {
    if (this.#replicas !== undefined) return this.stored(this.#replicas.admission);
    if (this.held !== undefined) return this.stored(this.held);
    if (this.viewed === undefined || this.viewed === null) return null;
    const { _id: _, _creationTime: __, ...row } = this.viewed;
    return this.stored(row);
  }

  /** {@link Held} */
  stored(settled: Settled | null): Admission {
    if (settled === null) return null;
    const id = this.#ids.get(settled.writer);
    if (id === undefined) throw hostedError("EMBEDDED_INVARIANT", "an admission row unstored");
    return { ...settled, _id: id };
  }

  capabilities(): Promise<Capabilities> {
    this.#capabilities ??= Secret.find(this.ctx.db).then((secret) => new Capabilities(secret));
    return this.#capabilities;
  }

  /** {@link Held} */
  receipts(writer: string): Receipts {
    let receipts = this.#receipts.get(writer);
    if (receipts === undefined)
      this.#receipts.set(writer, (receipts = new Receipts(this.ctx.db, writer)));
    return receipts;
  }

  /** {@link Behind} */
  found(doc: Doc<"admissions">): void {
    const { _id, _creationTime: _, ...row } = doc;
    this.#ids.set(row.writer, _id);
    this.#row = { kind: "whole", id: _id, row, owed: {} };
  }

  /** {@link Held} */
  insert(row: Fields<"admissions">): void {
    this.#row = { kind: "new", row };
  }

  /** {@link Behind} */
  async admitted(writer: string): Promise<Logged | null> {
    const row = await this.#held(writer);
    switch (row?.kind) {
      case undefined:
        return null;
      case "new":
        return row.row;
      case "whole":
        return { ...row.row, ...row.owed };
      case "handed":
        throw hostedError("EMBEDDED_INVARIANT", "an admission row unread");
    }
  }

  /** {@link Behind} */
  async owe(writer: string, _row: Logged | null, held: Patch<"admissions">): Promise<void> {
    if ((await this.#held(writer)) === undefined)
      this.insert({ writer, clock: 0, readyThrough: 0, ...held });
    else this.settle(held);
  }

  /** {@link Held} */
  settle(held: Patch<"admissions">): void {
    const row = this.#row;
    if (row === undefined) throw hostedError("EMBEDDED_INVARIANT", "an admission owed unheld");
    this.#row =
      row.kind === "new"
        ? { kind: "new", row: { ...row.row, ...held } }
        : { ...row, owed: { ...row.owed, ...held } };
  }

  get #writer(): string | undefined {
    const row = this.#row;
    return row === undefined ? undefined : row.kind === "handed" ? row.writer : row.row.writer;
  }

  async #held(writer: string): Promise<Row | undefined> {
    if (this.#writer !== writer) {
      await this.close();
      const doc = await Replicas.row(this.ctx.db, writer);
      if (doc === null) return (this.#row = undefined);
      this.found(doc);
    }
    const row = this.#row;
    if (row?.kind !== "handed") return row;
    const doc = await this.ctx.db.get("admissions", row.id);
    if (doc === null || doc.writer !== row.writer)
      throw hostedError("EMBEDDED_INVARIANT", "a handed admission row is gone");
    const { _id, _creationTime: _, ...whole } = doc;
    return (this.#row = { kind: "whole", id: _id, row: whole, owed: row.owed });
  }

  /** {@link Held} */
  async file(): Promise<void> {
    for (const receipts of this.#receipts.values()) await receipts.close();
  }

  /** {@link Behind} */
  async close(): Promise<void> {
    const row = this.#row;
    if (row?.kind === "new") {
      const id = await this.ctx.db.insert("admissions", row.row);
      this.#ids.set(row.row.writer, id);
      this.#row = { kind: "whole", id, row: row.row, owed: {} };
    } else if (row !== undefined && Object.keys(row.owed).length > 0) {
      await this.ctx.db.patch("admissions", row.id, row.owed);
      this.#row =
        row.kind === "whole"
          ? { ...row, row: { ...row.row, ...row.owed }, owed: {} }
          : { ...row, owed: {} };
    }
  }
}
