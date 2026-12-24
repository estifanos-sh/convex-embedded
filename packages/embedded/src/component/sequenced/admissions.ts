import type { Doc, Id, MutationCtx } from "../server";
import { internal } from "../_generated/api";
import { hostedError } from "../../lib/error";
import type { Writer } from "../../sequence/writer";
import { Contract } from "../contract";
import type { Admitted, Logged } from "../chunked/log";
import type { Fields, Patch } from "../chunked/store";
import type { Admission } from "./answers";
import { Capabilities } from "./capabilities";
import { type Skip, type Skipped, Skips } from "./skips";
import { Receipts } from "./receipts";
import { type Claimed, Replicas } from "./replicas";
import { Secret } from "./secret";
import type { Stood } from "../stamp";
import type {
  Admission as AdmissionLaw,
  Retired,
} from "../../../../../docs/spec/mutations/admission.yaml";
import type { Held, Runs } from "../../../../../docs/spec/mutations/replay.yaml";
import type { Convex } from "../../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Hold, Snapshot as SnapshotLaw } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Held} */
export type Settled = Omit<NonNullable<Admission>, "_id">;

/** docs/spec/sync/peers.yaml, Verified */
export type Signer = NonNullable<Doc<"admissions">["signer"]>;

/** {@link SnapshotLaw} */
export interface Viewed {
  readonly admission: Doc<"admissions"> | null;
  readonly stood: Stood;
}

/** {@link Hold} */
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

/** {@link AdmissionLaw}, {@link Runs}, {@link Held}, {@link Hold} */
export class Admissions implements Admitted<Logged> {
  #replicas: Replicas | undefined;
  #from = 0;
  #row: Row | undefined;
  #capabilities: Promise<Capabilities> | undefined;
  readonly #receipts = new Map<string, Receipts>();
  readonly #raised = new Map<string, Partial<Record<Skipped, number>>>();

  constructor(
    private readonly ctx: MutationCtx,
    private readonly held: Admission | undefined,
    private readonly viewed?: Viewed,
  ) {
    if (held !== undefined && held !== null)
      this.#row = { kind: "handed", id: held._id, writer: held.writer, owed: {} };
    else if (viewed?.admission !== undefined && viewed.admission !== null)
      this.found(viewed.admission);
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

  /** {@link SnapshotLaw}, {@link Hold} */
  static async view(
    this: void,
    ctx: MutationCtx,
    writer: string,
    carried?: Doc<"admissions">,
  ): Promise<Viewed> {
    return {
      admission: carried ?? (await Replicas.row(ctx.db, writer)),
      stood: (await Contract.open(ctx.db)).row,
    };
  }

  /** docs/spec/fields/ids.yaml, Prefix */
  async prefix(writer: Writer): Promise<string | undefined> {
    const row = await this.#merged(writer.hex);
    if (row !== null) return row.prefix;
    const holder = await this.ctx.db
      .query("admissions")
      .withIndex("by_prefix_and_root", (q) => q.eq("prefix", writer.prefix))
      .first();
    return holder === null ? writer.prefix : undefined;
  }

  /** docs/spec/mutations/admission.yaml, Marked */
  raise(writer: string, name: Skipped, counter: number): void {
    const raised = this.#raised.get(writer) ?? {};
    this.#raised.set(writer, { ...raised, [name]: Math.max(raised[name] ?? counter, counter) });
  }

  /** docs/spec/mutations/admission.yaml, Marked */
  async marks(writer: string): Promise<Record<Skipped, Skip> | undefined> {
    const row = await this.#merged(writer);
    return row === null ? undefined : { ...row, ...this.#risen(row, writer) };
  }

  #risen(row: Record<Skipped, Skip>, writer: string): Partial<Record<Skipped, Skip>> {
    const { minted, amendable } = this.#raised.get(writer) ?? {};
    return {
      ...(minted === undefined || Skips.covers(row.minted, minted)
        ? {}
        : { minted: { kind: "through", counter: minted } }),
      ...(amendable === undefined || Skips.covers(row.amendable, amendable)
        ? {}
        : { amendable: { kind: "through", counter: amendable } }),
    };
  }

  get from(): number {
    return this.#from;
  }

  /** {@link Held}, {@link Hold} */
  get admission(): Settled | null {
    if (this.#replicas !== undefined) return this.#replicas.admission;
    if (this.held !== undefined) {
      if (this.held === null) return null;
      const { _id: _, ...row } = this.held;
      return row;
    }
    if (this.viewed?.admission === undefined || this.viewed.admission === null) return null;
    const { _id: _, _creationTime: __, ...row } = this.viewed.admission;
    return row;
  }

  capabilities(): Promise<Capabilities> {
    const stood = this.#stood;
    this.#capabilities ??= (
      stood === undefined ? Secret.find(this.ctx.db) : Promise.resolve(stood)
    ).then((secret) => new Capabilities(secret));
    return this.#capabilities;
  }

  async secret(): Promise<Secret> {
    return this.#stood ?? (await Secret.open(this.ctx.db));
  }

  get #stood(): Secret | undefined {
    return Secret.decode(this.viewed?.stood ?? null);
  }

  /** {@link Retired} {@link Convex} */
  async retire(writer: string, retired: number, acked: number): Promise<number> {
    const receipts = await this.receipts(writer);
    const { through, owed, bounds } = await receipts.retire(
      retired,
      acked,
      (await this.#merged(writer)) ?? {},
      ((await this.marks(writer)) ?? Skips.NONE).amendable,
    );
    this.settle(bounds);
    if (owed && (await this.#merged(writer))?.collection === "idle") {
      this.settle({ collection: "started" });
      await this.ctx.scheduler.runAfter(0, internal.steps.retire, {
        writer,
        at: { kind: "forwards", after: retired },
      });
    }
    return through;
  }

  /** {@link Held}; docs/spec/mutations/admission.yaml, Slot */
  async receipts(writer: string): Promise<Receipts> {
    const held = this.#receipts.get(writer);
    if (held !== undefined) return held;
    const row = await this.#merged(writer);
    const receipts = new Receipts(this.ctx.db, writer, row?.slot);
    this.#receipts.set(writer, receipts);
    return receipts;
  }

  /** {@link Hold} */
  found(doc: Doc<"admissions">): void {
    const { _id, _creationTime: _, ...row } = doc;
    this.#row = { kind: "whole", id: _id, row, owed: {} };
  }

  /** docs/spec/sync/peers.yaml, Verified */
  get signer(): Signer | undefined {
    const row = this.#row;
    if (row === undefined || row.kind === "handed") return undefined;
    return row.kind === "new" ? row.row.signer : (row.owed.signer ?? row.row.signer);
  }

  /** {@link Held} */
  insert(row: Fields<"admissions">): void {
    this.#row = { kind: "new", row };
  }

  /** {@link Hold} */
  admitted(writer: string): Promise<Logged | null> {
    return this.#merged(writer);
  }

  async #merged(writer: string): Promise<Fields<"admissions"> | null> {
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

  /** {@link Hold} */
  async owe(writer: string, _row: Logged | null, held: Patch<"admissions">): Promise<void> {
    if ((await this.#held(writer)) === undefined)
      this.insert({
        writer,
        clock: 0,
        readyThrough: 0,
        collection: "idle",
        ...Skips.NONE,
        ...held,
      });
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

  /** {@link Held}; docs/spec/mutations/admission.yaml, Resend */
  async file(): Promise<void> {
    for (const [writer, receipts] of this.#receipts) {
      const row = await this.#merged(writer);
      const closed = await receipts.close(row, row?.acked ?? -1);
      if (closed !== undefined)
        this.settle({
          slot: closed.slot,
          ...(closed.retireAt === undefined ? {} : { retireAt: closed.retireAt }),
        });
    }
  }

  /** {@link Hold} */
  async close(): Promise<void> {
    const writer = this.#writer;
    if (writer !== undefined && this.#raised.has(writer)) {
      const held = await this.#merged(writer);
      if (held !== null) this.settle(this.#risen(held, writer));
      this.#raised.delete(writer);
    }
    const row = this.#row;
    if (row?.kind === "new") {
      const { claimed } = await new Skips(this.ctx.db).open(row.row.writer);
      const opened = { ...row.row, claimed };
      const id = await this.ctx.db.insert("admissions", opened);
      this.#row = { kind: "whole", id, row: opened, owed: {} };
    } else if (row !== undefined && Object.keys(row.owed).length > 0) {
      await this.ctx.db.patch("admissions", row.id, row.owed);
      this.#row =
        row.kind === "whole"
          ? { ...row, row: { ...row.row, ...row.owed }, owed: {} }
          : { ...row, owed: {} };
    }
  }
}
