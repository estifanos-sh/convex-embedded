import type { FunctionReference, GenericDataModel, GenericMutationCtx } from "convex/server";
import { hostedError } from "../lib/error";

import { revisionAddress } from "../lib/hash";
import { Value } from "../client/value";
import { record } from "../lib/record";
import type { Capture } from "./capture";
import type { Installation } from "./installation";
import { projectRevision } from "./query";
import { type Checkpoint, Pending } from "../component/viewed";
import type { Made } from "../../../../docs/spec/mutations/revisions.yaml";

/**
 * What a replay carries of the revisions its device's run made: the pending checkpoint a call
 * seeks, taken from the replay itself or, once the run handed its join, from the join.
 */
type Replayed = {
  readonly take: (sought: Pending) => Promise<Checkpoint | undefined>;
  readonly mutationTime: number;
  readonly mutationId: string;
};
export type MutationRef = FunctionReference<
  "mutation",
  "public" | "internal",
  Record<string, unknown>,
  unknown,
  string | undefined
>;
type Ctx = Pick<GenericMutationCtx<GenericDataModel>, "runMutation" | "runQuery">;

/** One row as a revision holds it: its value, collaborative fields included, or its absence. */
type RevisionRow = {
  table: string;
  rowId: string;
  deleted: boolean;
  value?: Record<string, unknown>;
};

/**
 * The revision calls a replicated mutation makes through `ctx.runMutation`: each create and each
 * restore's retain decision takes the replay's pending checkpoint of its operation and row, so the
 * settlement can name the revision the run made for it, and a restore of a refused write takes the
 * revision its replay carried.
 */
export class RevisionCapture {
  /**
   * The revision named for each checkpoint since the run's last nested call, in the order named
   * across the run and its nested calls; the run's join holds the rest until the run takes them.
   */
  readonly #named = new Map<number, { ordinal: number; revId: string }>();
  #nextNamed = 0;

  constructor(
    private readonly capture: Capture,
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly replay: Replayed | null,
  ) {}

  // The component's typed references narrow their arguments; a revision request forwards the
  // application's, so both hosted calls take the loose signature here.
  private readonly inspect: (
    ref: FunctionReference<"query", "public" | "internal", Record<string, unknown>, unknown>,
    args: Record<string, unknown>,
  ) => Promise<unknown> = (ref, args) => this.ctx.runQuery(ref, args);

  private readonly invoked = async (ref: MutationRef, args: Record<string, unknown>) => {
    try {
      return await this.ctx.runMutation(ref, args);
    } finally {
      this.capture.clearMaterialized();
    }
  };

  /** A call of the embedded component's mutation at `path`, `ref`. */
  async call(path: string, ref: MutationRef, args: Record<string, unknown>): Promise<unknown> {
    const operation = /\/rev\/(\w+)$/.exec(path)?.[1];
    if (operation === "create" || operation === "retain") {
      const requested = this.row(args);
      if (operation === "create" && !same(await this.current(args), requested)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "rev.create must match the document visible in the current transaction.",
        );
      }
      const slot = await this.captured(operation, requested);
      const replay = this.replayed(slot);
      const revId = await this.addressed(requested);
      if (slot !== undefined) this.#name(slot.ordinal, revId);
      const { value: _value, ...rest } = args;
      return this.project(
        await this.invoked(
          replay && operation === "create" ? this.installation.component.rev.create : ref,
          { ...rest, ...requested, revId, ...(replay ? { replay } : {}) },
        ),
      );
    }
    if (operation !== "restore") return await this.invoked(ref, args);
    // Every restore keeps the row it overwrites when the two differ, a refused write's included,
    // so a restore is itself undone by restoring that copy. A replay names that decision first,
    // then the refused revision it carries.
    const displaced = await this.current(args);
    const slot = await this.captured("retain", displaced);
    const replay = this.replayed(slot);
    const carried = await this.carried(args);
    const target =
      carried ??
      record(this.project(await this.inspect(this.installation.component.rev.get, args)));
    if (target === undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Revision not found.");
    if (!same(displaced, this.row(target))) {
      const revId = await this.addressed(displaced);
      if (slot !== undefined) this.#name(slot.ordinal, revId);
      await this.invoked(this.installation.component.rev.retain, {
        ...displaced,
        origin: "displaced",
        revId,
        ...(replay ? { replay } : {}),
      });
    }
    // The device restored a refused write, which the deployment never holds.
    return this.project(carried ?? (await this.invoked(ref, args)));
  }

  /** The revision a replay carried for this restore: its pending restore of this row's revision. */
  private async carried(
    args: Record<string, unknown>,
  ): Promise<Record<string, unknown> | undefined> {
    const taken = await this.captured(
      "restore",
      { table: String(args.table), rowId: String(args.rowId), deleted: false },
      String(args.revId),
    );
    return taken?.operation === "restore"
      ? { ...taken.revision, table: args.table, rowId: args.rowId }
      : undefined;
  }

  #name(ordinal: number, revId: string): void {
    this.#named.set(this.#nextNamed++, { ordinal, revId });
  }

  /** How far the run's named revisions have counted. */
  get counters(): { named: number } {
    return { named: this.#nextNamed };
  }

  /** The revisions named since the run's last nested call, by the order they were named in. */
  flush(): Array<{ ordinal: number; id: string; checkpoint: number }> {
    return [...this.#named].map(([at, { ordinal, revId }]) => ({
      ordinal: at,
      id: revId,
      checkpoint: ordinal,
    }));
  }

  /** From a nested call on, the join holds what was named. */
  hold({ named }: { named: number }): void {
    this.#named.clear();
    this.#nextNamed = named;
  }

  /** Takes back the revisions the join held as named. */
  absorb(named: ReadonlyArray<{ ordinal: number; id: string; checkpoint: number }>): void {
    for (const { ordinal, id, checkpoint } of named)
      this.#named.set(ordinal, { ordinal: checkpoint, revId: id });
  }

  private project(result: unknown): unknown {
    return projectRevision(this.installation.tableNames, result);
  }

  private row(args: Record<string, unknown>): RevisionRow {
    const table = String(args.table);
    if (!this.installation.tableNames.includes(table)) {
      throw hostedError(
        "EMBEDDED_UNSUPPORTED",
        `Replicated functions cannot access revisions for non-replicated table ${table}.`,
      );
    }
    const deleted = args.deleted === true;
    return {
      table,
      rowId: String(args.rowId),
      deleted,
      ...(deleted ? {} : { value: record(args.value) }),
    };
  }

  /** The row as this transaction sees it, in the shape a revision of it would hold. */
  private async current(args: Record<string, unknown>): Promise<RevisionRow> {
    const table = String(args.table);
    const rowId = String(args.rowId);
    const current = await this.capture.visible(table, rowId);
    if (current === null) return { table, rowId, deleted: true };
    const { _id, _creationTime, ...value } = current;
    return this.row({ table, rowId, deleted: false, value });
  }

  /**
   * The identity the replay gives the revision a call makes: the device named it by the mutation
   * and the checkpoint's ordinal, so both sides hold one revision under one id.
   */
  private replayed(
    slot: Checkpoint | undefined,
  ): { createdAt: number; mutationId: string; ordinal: number } | undefined {
    return this.replay
      ? {
          createdAt: this.replay.mutationTime,
          mutationId: this.replay.mutationId,
          ordinal: slot?.ordinal ?? this.#nextNamed,
        }
      : undefined;
  }

  /**
   * The content address a create or retain names its revision by: the row and its values as every
   * replica names them, hashed by the deployment from what its own run holds, never taken from a
   * replay, so no device names a revision by what it does not hold.
   */
  private async addressed(row: RevisionRow): Promise<string> {
    const named = await this.capture.lineages.row(row.table, row.rowId, row.value);
    return revisionAddress({
      table: row.table,
      lineage: named.id,
      deleted: row.deleted,
      value: named.value,
    });
  }

  /**
   * The revision the run made for each create and retain checkpoint of the replay, which the
   * settlement answers: a device whose own copy the run did not make drops it, as the run wins.
   */
  named(): Array<{ ordinal: number; revId: string }> {
    return [...this.#named].sort(([a], [b]) => a - b).map(([, named]) => named);
  }

  /** {@link Made}: the replay's pending checkpoint naming this operation on this row, taken. */
  private async captured(
    operation: Checkpoint["operation"],
    { table, rowId }: RevisionRow,
    revId?: string,
  ): Promise<Checkpoint | undefined> {
    if (this.replay === null) return undefined;
    const place = operation === "restore" ? undefined : this.capture.ledger.place(table, rowId);
    const checkpoint = await this.replay.take(
      new Pending({
        operation,
        table,
        rowId,
        ...(place === undefined ? {} : { place }),
        ...(revId === undefined ? {} : { revId }),
      }),
    );
    if (checkpoint !== undefined && checkpoint.rowId !== rowId)
      this.capture.lineages.inserted(table, rowId, checkpoint.rowId);
    return checkpoint;
  }
}

function same(left: RevisionRow, right: RevisionRow): boolean {
  return (
    left.table === right.table &&
    left.rowId === right.rowId &&
    left.deleted === right.deleted &&
    (left.deleted || Value.equal(left.value, right.value))
  );
}
