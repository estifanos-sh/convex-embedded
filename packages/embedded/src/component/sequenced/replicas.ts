import { ConvexError } from "convex/values";

import { Value } from "../../client/value";
import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import { Writer } from "../../sequence/writer";
import { ReplicaName } from "../replicaname";
import { Stamp, type Stood } from "../stamp";
import { Contract } from "../contract";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import type {
  Admission,
  Answered,
  AnsweredEffects,
  Committed,
  Effects,
  HeldVerdicts,
  Keyed,
  Receipt,
  Refused,
  Settled,
} from "./answers";
import { LETTER } from "./judged";
import { Paged } from "../../server/paged";
import { Hex } from "../../lib/digest";
import { Ancestry, type Move } from "./ancestry";
import { type Envelope, claimDigest } from "./claim";
import { Receipts } from "./receipts";
import { Secret } from "./secret";
import type { Admissions, Settled as SettledRow, Viewed } from "./admissions";
import { type Admit, type Admitted as Decided, Outcome } from "../outcome";
import { hostedError } from "../../lib/error";
import type { internal } from "../_generated/api";
import { Reference } from "../../lib/reference";
import type {
  Asked,
  Clock,
  Counter,
  Gap,
  Reminted,
  Resend,
  Retired,
} from "../../../../../docs/spec/mutations/admission.yaml";
import type { Oversized } from "../../../../../docs/spec/mutations/settlement.yaml";
import type {
  Admission as AdmissionLaw,
  Bound,
  Writer as WriterLaw,
} from "../../../../../docs/spec/mutations/admission.yaml";
import type { Admitted, Held } from "../../../../../docs/spec/mutations/replay.yaml";
import type { Pushed as PushedLaw } from "../../../../../docs/spec/sync/reset.md";
import type { Moved } from "../../../../../docs/spec/sync/peers.yaml";
import type { Answered as AnsweredPush, Lost } from "../../../../../docs/spec/sync/push.yaml";
import type { Sealed, Taken } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Diverged } from "../../../../../docs/spec/sync/drift.yaml";

export interface Claimed {
  readonly writer: ArrayBuffer;
  readonly root: string;
  readonly acked: number;
  readonly identity?: string | undefined;
  readonly epoch: string | null;
  readonly envelope: Envelope;
  readonly clock: number;
  readonly minted: number;
  /** {@link Moved} */
  readonly moved?: Move | undefined;
  readonly rows: readonly ArrayBuffer[];
  /** {@link Reminted} */
  readonly keyed?: Keyed | undefined;
  /** {@link Resend} */
  readonly replayed?: true | undefined;
  /** {@link Gap} */
  readonly first?: true | undefined;
}

/** {@link Retired} */
const RETIRE = Reference.encode<typeof internal.steps.retire>("steps:retire");

/** {@link Bound} */
export type Bond =
  | { readonly kind: "held" }
  | { readonly kind: "heir"; readonly root: string }
  | { readonly kind: "unfiled" }
  | { readonly kind: "unbound" };

/** {@link AdmissionLaw}, {@link WriterLaw} */
type Filed = Pick<Doc<"admissions">, "root" | "identity" | "readyThrough" | "ended">;

export class Replicas {
  private constructor(
    private readonly db: MutationCtx["db"],
    private readonly row: SettledRow | null,
    private readonly writer: Writer,
    private readonly claimed: Claimed,
    private readonly receipt: Receipt | null,
    private readonly owner: Admissions,
    private readonly unbound = false,
  ) {}

  #settled: SettledRow | undefined;

  /** {@link Held} */
  get admission(): SettledRow | null {
    return this.#settled ?? this.row;
  }

  next(claimed: Claimed): Replicas | undefined {
    const settled = this.#settled;
    const held = this.claimed;
    if (
      settled?.readyThrough === undefined ||
      claimed.root !== held.root ||
      claimed.identity !== held.identity ||
      claimed.epoch !== held.epoch ||
      claimed.envelope.replicaId !== held.envelope.replicaId ||
      Hex.encode(new Uint8Array(claimed.writer)) !== this.writer.hex ||
      claimed.envelope.mutationId !== settled.readyThrough + 1
    )
      return undefined;
    return new Replicas(this.db, settled, this.writer, claimed, null, this.owner);
  }

  static async row(this: void, db: QueryCtx["db"], hex: string): Promise<Doc<"admissions"> | null> {
    return await db
      .query("admissions")
      .withIndex("by_writer", (q) => q.eq("writer", hex))
      .unique();
  }

  /** {@link Diverged} */
  static async below(
    this: void,
    db: QueryCtx["db"],
    hex: string,
    through: number,
  ): Promise<boolean> {
    const row = await db
      .query("admissions")
      .withIndex("by_writer_and_ready", (q) => q.eq("writer", hex).lt("readyThrough", through))
      .first();
    return row !== null;
  }

  static async named(
    this: void,
    db: QueryCtx["db"],
    replicaId: string,
  ): Promise<Doc<"admissions"> | null> {
    return await Replicas.row(db, ReplicaName.held(replicaId).writer.hex);
  }

  /** {@link Bound} */
  static async binds(
    this: void,
    db: QueryCtx["db"],
    row: Doc<"admissions"> | null,
    root: string,
    identity: string | undefined,
  ): Promise<boolean> {
    return (await Replicas.bond(db, row, root, identity)).kind !== "unbound";
  }

  /** {@link Bound} */
  static async bond(
    this: void,
    db: QueryCtx["db"],
    row: Doc<"admissions"> | null,
    root: string,
    identity: string | undefined,
  ): Promise<Bond> {
    const held = Replicas.#bound(row, root, identity);
    if (held !== undefined) return { kind: held ? "held" : "unbound" };
    const last = await db
      .query("ancestry")
      .withIndex("by_root", (q) => q.eq("root", root))
      .order("desc")
      .first();
    if (last === null) return { kind: "unfiled" };
    return last.identity === identity ? { kind: "heir", root } : { kind: "unbound" };
  }

  /** {@link AdmissionLaw} {@link Asked} */
  static async admit(
    this: void,
    ctx: MutationCtx,
    asked: {
      replicaId: string;
      identity?: string | undefined;
      root: string;
      epoch: string | null;
      records: readonly { counter: number; seed: string }[];
      caps?: true | undefined;
    },
  ): Promise<{
    bond: Bond;
    answers: Answered[];
    admission: Admission;
    caps?: ArrayBuffer;
  }> {
    const { db } = ctx;
    const writer = ReplicaName.held(asked.replicaId).writer;
    const [, row] = await Promise.all([
      Replicas.#stamped(ctx, asked.epoch),
      Replicas.row(db, writer.hex),
    ]);
    const admission = row === null ? null : Replicas.#held(row);
    const bond = await Replicas.bond(db, row, asked.root, asked.identity);
    if (bond.kind === "unbound")
      return { bond, answers: asked.records.map(() => Replicas.unbound()), admission };
    let previous = -1;
    for (const { counter } of asked.records) {
      if (counter <= previous)
        throw new ConvexError({
          code: "EMBEDDED_INVALID_ARGUMENT",
          message: "A push asks its records' answers in increasing counter order, each once.",
        });
      previous = counter;
    }
    const readyThrough = row?.readyThrough ?? -1;
    const receipts = new Receipts(db, writer.hex, row?.slot);
    const found: (Receipt | null)[] = [];
    for (const { counter } of asked.records)
      found.push(counter <= readyThrough ? await receipts.find(counter, row?.acked) : null);
    const answers = asked.records.map(({ counter, seed }, at): Answered => {
      const receipt = found[at];
      const admit = Replicas.#admit(
        counter,
        readyThrough,
        receipt,
        (held) =>
          Hex.encode(new Uint8Array(held.seed)) === Hex.encode(new TextEncoder().encode(seed))
            ? "receipted"
            : "taken",
        { sealed: row?.ended !== undefined },
      );
      return (
        Replicas.#answered(Outcome.admit({ kind: "asked" }, admit), readyThrough) ?? Replicas.#ran()
      );
    });
    const caps =
      asked.caps === true && answers.some((answer) => (answer.effects?.inserts ?? "").length > 0)
        ? (await Secret.open(db)).caps.slice().buffer
        : undefined;
    return {
      bond,
      answers,
      admission,
      ...(caps === undefined ? {} : { caps }),
    };
  }

  /** {@link Sealed} {@link Retired} */
  static async seal(
    this: void,
    ctx: Pick<MutationCtx, "db" | "scheduler">,
    { identity, root, retired }: { identity?: string; root: string; retired: readonly string[] },
  ): Promise<void> {
    const { db, scheduler } = ctx;
    for (const replicaId of retired) {
      const writer = ReplicaName.held(replicaId).writer.hex;
      const row = await Replicas.row(db, writer);
      if (row === null) {
        await db.insert("admissions", {
          writer,
          ...(identity === undefined ? {} : { identity }),
          root,
          clock: 0,
          ended: "sealed",
          collection: "started",
        });
        // docs/spec/storage/outbox.md, Twice
        await scheduler.runAfter(0, RETIRE, { writer, at: { kind: "forwards", after: -1 } });
        continue;
      }
      if (row.ended !== undefined || row.root !== root || row.identity !== identity) continue;
      await db.patch("admissions", row._id, {
        ...Replicas.#ended(row, "sealed"),
        collection: "started",
      });
      if (row.collection === "idle")
        await scheduler.runAfter(0, RETIRE, {
          writer,
          at: { kind: "forwards", after: row.retiredThrough ?? -1 },
        });
    }
  }

  /** docs/spec/sync/retention.yaml, Retired */
  static async retire(this: void, db: MutationCtx["db"], writer: string): Promise<void> {
    const row = await Replicas.row(db, writer);
    if (row === null)
      await db.insert("admissions", { writer, clock: 0, ended: "retired", collection: "idle" });
    else await db.patch("admissions", row._id, Replicas.#ended(row, "retired"));
  }

  /** {@link Sealed} {@link Retired} */
  static #ended(
    this: void,
    row: Doc<"admissions">,
    ended: "sealed" | "retired",
  ): Partial<Doc<"admissions">> {
    const last = row.readyThrough;
    const acked = last === undefined ? row.acked : Math.max(row.acked ?? last, last);
    return { ended, ...(acked === undefined ? {} : { acked }), slot: undefined };
  }

  /** docs/spec/sync/pages.yaml, Unreturned; docs/spec/mutations/admission.yaml, Bound */
  static filed(
    this: void,
    row: Filed | null,
    root: string,
    identity: string | undefined,
    bond: Bond | undefined,
  ): string | undefined {
    if (row === null) return bond?.kind === "heir" ? bond.root : undefined;
    return row.readyThrough === undefined ||
      row.ended === "retired" ||
      Replicas.#bound(row, root, identity) !== true
      ? undefined
      : row.root;
  }

  /** docs/spec/sync/pages.yaml, Unreturned */
  static async inherit(
    this: void,
    db: MutationCtx["db"],
    writer: string,
    root: string,
    identity: string | undefined,
    fresh: boolean,
  ): Promise<boolean> {
    const heir = await db
      .query("heirs")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .unique();
    if (heir !== null) return heir.root === root && heir.identity === identity;
    if (fresh)
      await db.insert("heirs", { writer, root, ...(identity === undefined ? {} : { identity }) });
    return true;
  }

  /** {@link Bound} */
  static #bound(
    this: void,
    row: Filed | null,
    root: string,
    identity: string | undefined,
  ): boolean | undefined {
    // docs/spec/sync/retention.yaml, Retired
    if (row === null || (row.ended === "retired" && row.root === undefined)) return undefined;
    return row.identity === identity && row.root === root;
  }

  /** {@link Held} */
  static #held(this: void, row: Doc<"admissions">): NonNullable<Admission> {
    const {
      _creationTime: _created,
      prefix: _prefix,
      collection: _collection,
      deployed: _deployed,
      logged: _logged,
      signer: _signer,
      ...held
    } = row;
    return held;
  }

  /** {@link Bound} */
  static unbound(this: void): Answered {
    return { outcome: Outcome.told({ kind: "unbound" }), readyThrough: -1 };
  }

  /** {@link Counter} {@link Gap} {@link Resend} {@link Clock} {@link Taken} {@link Sealed} */
  static #admit(
    this: void,
    counter: number,
    readyThrough: number,
    receipt: Receipt | null | undefined,
    held: (receipt: Receipt) => "receipted" | "other" | "taken",
    { behind = false, sealed = false, settled = false } = {},
  ): Admit<Receipt> {
    if (counter > readyThrough && sealed) return { kind: "sealed" };
    if (counter > readyThrough + 1 && !settled) return { kind: "past" };
    if (counter > readyThrough) return { kind: behind ? "behind" : "next" };
    if (receipt === null || receipt === undefined) return { kind: "retired" };
    const kind = held(receipt);
    return kind === "receipted" ? { kind, receipt } : { kind };
  }

  static #answered(
    this: void,
    admitted: Decided<Receipt>,
    readyThrough: number,
    clock = 0,
    keyed?: Keyed,
  ): Answered | undefined {
    switch (admitted.kind) {
      case "answer":
        return { outcome: admitted.answer, readyThrough };
      case "receipted":
        return Replicas.#resent(admitted.receipt, readyThrough, keyed);
      case "clocked":
        return { outcome: "clock", readyThrough, clock };
      case "admitted":
        return undefined;
      case "refuse":
        return Replicas.#ran();
    }
  }

  static #ran(this: void): never {
    throw hostedError("EMBEDDED_INVARIANT", "A record its admission answers was admitted to run.");
  }

  /** {@link Admitted} */
  static unadmitted(
    this: void,
    counter: number,
  ): ConvexError<{ code: "EMBEDDED_INVALID_ARGUMENT"; message: string; unadmitted: number }> {
    return new ConvexError({
      code: "EMBEDDED_INVALID_ARGUMENT",
      message: "a record its replica's admission row answers is not run",
      unadmitted: counter,
    });
  }

  /** {@link Admitted} {@link Held} */
  static async open(
    this: void,
    ctx: MutationCtx,
    claimed: Claimed,
    owner: Admissions,
    held: SettledRow | null | undefined,
    viewed?: Viewed,
  ): Promise<Replicas> {
    const { db } = ctx;
    const { envelope } = claimed;
    const writer = new Writer(new Uint8Array(claimed.writer));
    if (ReplicaName.held(envelope.replicaId).writer.hex !== writer.hex)
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: "a push's writer is not the one its replica id derives",
      });
    let row = held ?? null;
    let bound = true;
    if (held === undefined) {
      const [, found] = await Promise.all([
        Replicas.#stamped(ctx, claimed.epoch, viewed?.stood),
        // docs/spec/mutations/admission.yaml, Bound
        viewed === undefined ? Replicas.row(db, writer.hex) : viewed.admission,
      ]);
      row = found === null ? null : Replicas.#held(found);
      if (found !== null) owner.found(found);
      bound = await Replicas.binds(db, found, claimed.root, claimed.identity);
    }
    if (row !== null && row.writer !== writer.hex)
      throw new ConvexError({
        code: "EMBEDDED_INVARIANT",
        message: "a settle is handed another writer's admission row",
      });
    const counter = envelope.mutationId;
    const receipt =
      !bound || row === null || counter > (row.readyThrough ?? -1)
        ? null
        : await (await owner.receipts(row.writer)).find(counter, row.acked);
    return new Replicas(db, row, writer, claimed, receipt, owner, !bound);
  }

  /** {@link PushedLaw} */
  static async #stamped(ctx: MutationCtx, epoch: string | null, stood?: Stood): Promise<void> {
    if (stood !== undefined && Contract.current(stood)) return Stamp.pushed(stood, epoch);
    await Stamp.admitted(ctx, epoch);
  }

  /** {@link Resend} {@link Counter} {@link Clock} */
  answer(): Answered | undefined {
    if (this.unbound) return Replicas.unbound();
    const readyThrough = this.row?.readyThrough ?? -1;
    const { envelope, clock, rows, replayed, first } = this.claimed;
    const held = this.row?.clock ?? 0;
    const admit = Replicas.#admit(
      envelope.mutationId,
      readyThrough,
      this.receipt,
      (receipt) =>
        Hex.encode(new Uint8Array(receipt.seed)) !== Hex.encode(new Uint8Array(envelope.randomSeed))
          ? "taken"
          : replayed === true || receipt.claim === claimDigest(envelope, rows)
            ? "receipted"
            : "other",
      {
        behind: clock < held,
        sealed: this.row?.ended !== undefined,
        settled: replayed === true && first === true,
      },
    );
    return Replicas.#answered(
      Outcome.admit({ kind: "pushed" }, admit),
      readyThrough,
      held,
      this.claimed.keyed,
    );
  }

  /** docs/spec/sync/keys.yaml, Borne */
  get exact(): Receipt | undefined {
    const { receipt, unbound } = this;
    const { envelope, rows } = this.claimed;
    return unbound ||
      receipt === null ||
      receipt === undefined ||
      Hex.encode(new Uint8Array(receipt.seed)) !==
        Hex.encode(new Uint8Array(envelope.randomSeed)) ||
      receipt.claim !== claimDigest(envelope, rows)
      ? undefined
      : receipt;
  }

  /** {@link Lost} */
  static #resent(this: void, receipt: Receipt, readyThrough: number, keyed?: Keyed): Answered {
    const answered = Replicas.#receipted(receipt, readyThrough, keyed);
    if (typeof receipt.at !== "bigint")
      throw hostedError("EMBEDDED_INVARIANT", "A receipt read back holds no commit timestamp.");
    return { ...answered, at: receipt.at };
  }

  /** {@link Resend}, {@link Reminted} */
  static #receipted(this: void, receipt: Receipt, readyThrough: number, keyed?: Keyed): Answered {
    const held =
      receipt.held === undefined || receipt.keyed === undefined
        ? receipt.held
        : Replicas.#reminted(receipt.held, receipt.keyed, keyed);
    return {
      outcome: receipt.outcome,
      readyThrough,
      ...Replicas.#effects(receipt.effects),
      ...(receipt.error === undefined ? {} : { error: receipt.error }),
      ...(receipt.fields === undefined ? {} : { fields: receipt.fields }),
      ...(held === undefined ? {} : { held }),
      ...(receipt.bare === undefined ? {} : { bare: receipt.bare }),
    };
  }

  /** {@link Reminted} */
  static #reminted(
    this: void,
    held: HeldVerdicts,
    kept: Keyed,
    sent: Keyed | undefined,
  ): HeldVerdicts {
    const ours = Paged.decode(kept);
    const theirs = Paged.decode(sent ?? []);
    const rows = (entries: typeof ours, at: number) =>
      entries
        .filter((entry) => entry.at === at)
        .map(({ address, row }) => `${address.join("\u0000")}:${Hex.encode(row)}`)
        .join(",");
    let each = "";
    const places = new Set<number>();
    for (let at = 0; at < held.each.length; at += 1) {
      const letter = held.each.charAt(at);
      const moved = letter === LETTER.applied && rows(ours, at) !== rows(theirs, at);
      if (moved) places.add(at);
      each += moved ? LETTER.reminted : letter;
    }
    if (places.size === 0) return held;
    return {
      ...held,
      each,
      keyed: Paged.encode(ours.filter(({ at }) => places.has(at))),
    };
  }

  /** {@link AnsweredPush} */
  static #effects(this: void, effects: Effects | undefined): { effects?: AnsweredEffects } {
    if (effects === undefined) return {};
    const answered: AnsweredEffects = {
      ...(effects.inserts.length === 0 ? {} : { inserts: effects.inserts }),
      ...(effects.schedules.length === 0 ? {} : { schedules: effects.schedules }),
      ...(effects.uploads.length === 0 ? {} : { uploads: effects.uploads }),
      ...(effects.revisions.length === 0 ? {} : { revisions: effects.revisions }),
    };
    return Object.keys(answered).length === 0 ? {} : { effects: answered };
  }

  async settle(
    outcome: Settled,
    effects?: Effects,
    error?: Refused,
    fields: readonly Committed[] = [],
    verdicts?: HeldVerdicts,
  ): Promise<Answered> {
    const { envelope, rows, keyed, clock, minted, acked, identity, root } = this.claimed;
    const counter = envelope.mutationId;
    const receipt: Receipt = {
      counter,
      at: this.db.vars.commitTs,
      claim: claimDigest(envelope, rows),
      seed: envelope.randomSeed,
      outcome,
      ...(effects === undefined ? {} : { effects }),
      ...(error === undefined ? {} : { error }),
      ...(fields.length === 0 ? {} : { fields: [...fields] }),
      ...(verdicts === undefined || verdicts.each.length === 0 ? {} : { held: verdicts }),
      ...(keyed === undefined ? {} : { keyed }),
    };
    const hex = this.writer.hex;
    const kept = error?.data === undefined ? receipt : Replicas.#bounded(hex, receipt);
    const after = this.row?.acked ?? -1;
    const retires = acked > after;
    const retired = this.row?.retiredThrough ?? -1;
    const through =
      this.row === null ? retired : await this.owner.retire(hex, retired, Math.max(after, acked));
    const held = {
      readyThrough: counter,
      clock: Math.max(clock + minted, this.row?.clock ?? 0),
      ...(retires ? { acked } : {}),
      ...(through > retired ? { retiredThrough: through } : {}),
    };
    if (this.row === null) {
      const inserted = {
        writer: hex,
        ...(identity === undefined ? {} : { identity }),
        root,
        prefix: this.writer.prefix,
        readyThrough: held.readyThrough,
        clock: held.clock,
        collection: "idle" as const,
        ...(retires ? { acked } : {}),
      };
      this.owner.insert(inserted);
      this.#settled = inserted;
      await new Ancestry(this.db).file(root, this.writer, identity, this.claimed);
    } else {
      this.owner.settle(held);
      this.#settled = { ...this.row, ...held };
    }
    (await this.owner.receipts(hex)).file(kept);
    return Replicas.#receipted(kept, counter);
  }

  /** {@link Oversized} */
  static #bounded(this: void, hex: string, receipt: Receipt): Receipt {
    const { bytes, nesting } = Value.measure(Receipts.alone(hex, receipt));
    const crossed =
      Value.nested(nesting) ?? DocumentSize.refusal(bytes + DocumentSize.id(LIMITS.longestId));
    if (crossed === undefined) return receipt;
    const { error: _, ...rest } = receipt;
    return {
      ...rest,
      outcome: Outcome.ran({ kind: "oversized" }),
      error: { code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", reason: crossed },
    };
  }
}
