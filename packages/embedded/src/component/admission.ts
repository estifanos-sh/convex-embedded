import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { hostedError } from "../lib/error";
import { Hex } from "../lib/hex";
import type { Stated } from "../lib/write";
import { Writer } from "../sequence/writer";
import { Contract } from "./contract";
import { ReplicaName } from "./replicaname";
import { Admissions } from "./sequenced/admissions";
import { Ancestry, type Move } from "./sequenced/ancestry";
import type { Caller } from "./sequenced/answers";
import { type Claimed, Replicas } from "./sequenced/replicas";
import type { Doc, MutationCtx, QueryCtx } from "./server";
import { Stamp } from "./stamp";
import type { Bound, Partitioned, Session } from "../../../../docs/spec/mutations/admission.yaml";
import type { Moved } from "../../../../docs/spec/sync/peers.yaml";
import type { Sealed } from "../../../../docs/spec/sync/reclaim.yaml";

/** {@link Partitioned} */
interface Presented {
  readonly standing: Stated;
  readonly caller: Caller;
  readonly epoch: string | null;
}

interface Found {
  readonly writer: Writer;
  readonly root: string;
  readonly acked: number;
  readonly row: Doc<"admissions"> | null;
}

type Claim = Pick<Claimed, "counter" | "clock" | "minted" | "moved" | "gap"> & {
  readonly seed: string;
};

/** {@link Bound}, {@link Partitioned} */
export class Admission {
  private constructor(
    private readonly ctx: MutationCtx,
    private readonly found: Found,
    private readonly asked: Presented,
    readonly identity: string | undefined,
    readonly admissions: Admissions,
  ) {}

  static async open(
    this: void,
    ctx: MutationCtx,
    asked: Presented,
  ): Promise<Admission | undefined> {
    const { epoch } = asked;
    const bound = await Admission.bound(ctx, asked);
    if (bound === undefined) return undefined;
    const { found, identity } = bound;
    const { row: stood } = await Contract.open(ctx.db);
    await Stamp.admitted(ctx, epoch, stood);
    const admissions = new Admissions(ctx, undefined, { admission: found.row, stood });
    return new Admission(ctx, found, asked, identity, admissions);
  }

  /** {@link Bound} {@link Partitioned} */
  static async bound(
    this: void,
    ctx: Pick<QueryCtx, "db">,
    { standing, caller }: Pick<Presented, "standing" | "caller">,
  ): Promise<{ found: Found; identity: string | undefined } | undefined> {
    const found = await Admission.#found(ctx, standing);
    if (found === undefined) return undefined;
    const identity = caller.kind === "read" ? caller.identity : found.row?.identity;
    const bound =
      standing.kind === "partition"
        ? standing.partition === (identity ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY)
        : await Replicas.binds(ctx.db, found.row, found.root, caller);
    return bound ? { found, identity } : undefined;
  }

  static async #found(
    this: void,
    { db }: Pick<QueryCtx, "db">,
    standing: Stated,
  ): Promise<Found | undefined> {
    if (standing.kind === "partition") {
      const { writer } = ReplicaName.held(standing.replica);
      const root = standing.root ?? standing.replica;
      return { writer, root, acked: -1, row: await Replicas.row(db, writer.hex) };
    }
    const id = db.normalizeId("admissions", standing.seat);
    const row = id === null ? null : await db.get("admissions", id);
    if (row === null || row.root === undefined) return undefined;
    if (
      standing.replica !== undefined &&
      ReplicaName.held(standing.replica).writer.hex !== row.writer
    )
      return undefined;
    const bytes = Hex.decode(row.writer);
    if (bytes === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "an admission row names no writer");
    return { writer: new Writer(bytes), root: row.root, acked: standing.acked, row };
  }

  get writer(): Writer {
    return this.found.writer;
  }

  get root(): string {
    return this.found.root;
  }

  claimed({ seed, ...claim }: Claim): Claimed {
    return {
      ...claim,
      writer: this.writer.bytes.slice().buffer,
      root: this.root,
      acked: this.found.acked,
      ...(this.identity === undefined ? {} : { identity: this.identity }),
      epoch: this.asked.epoch,
      seed: new TextEncoder().encode(seed).slice().buffer,
    };
  }

  /** {@link Sealed} */
  async retire(retired: readonly string[]): Promise<string[]> {
    const { identity, root } = this;
    const caller = { kind: "read" as const, identity };
    if (retired.length === 0 || !(await Replicas.binds(this.ctx.db, this.found.row, root, caller)))
      return [];
    await Replicas.seal(this.ctx, {
      ...(identity === undefined ? {} : { identity }),
      root,
      retired,
    });
    return [...retired];
  }

  /** {@link Moved} */
  async moved(counter: number, { from, succeeds }: Move): Promise<Move> {
    if (counter !== 0 || !Number.isSafeInteger(from) || from < 0)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A push states a move only with its writer's own push 0, at a counter of the writer it took over.",
      );
    const [row, next] = await Promise.all([
      Replicas.row(this.ctx.db, succeeds),
      Ancestry.next(this.ctx.db, succeeds),
    ]);
    if (
      row?.readyThrough === undefined ||
      row.root !== this.root ||
      row.identity !== this.identity ||
      (next !== undefined && next.writer.hex !== this.writer.hex)
    )
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A push's move names no admitted writer of its root, or one another writer took over.",
      );
    return { from, succeeds };
  }

  /** {@link Session} */
  stamp(): void {
    const { standing, caller } = this.asked;
    if (standing.kind !== "partition" || caller.session === undefined) return;
    const row = this.admissions.admission;
    if (row !== null && row.identity === this.identity && row.session !== caller.session)
      this.admissions.settle({ session: caller.session });
  }
}
