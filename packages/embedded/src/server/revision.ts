import type { FunctionReference, GenericDataModel, GenericMutationCtx } from "convex/server";
import { hostedError } from "../lib/error";

import { revisionAddress } from "../lib/hash";
import { Value } from "../runtime/value";
import { record } from "../lib/record";
import type { Capture } from "./capture";
import type { Installation } from "./installation";
import { projectRevision } from "./query";
import type { Ledger, Pushed } from "./batch";

type Checkpoint = Pushed["revisionCheckpoints"][number];
/** What a replay carries of the revisions its device's run made. */
type Replayed = {
  readonly revisionCheckpoints: readonly Checkpoint[];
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
 * restore's retain decision takes the replay's next checkpoint, so the settlement can name the
 * revision the run made for it, and a restore of a refused write takes the revision its replay
 * carried.
 */
export class RevisionCapture {
  private readonly checkpoints = new Map<number, Checkpoint>();
  private nextCheckpointOrdinal = 0;
  readonly #named: Array<{ ordinal: number; revId: string }> = [];

  constructor(
    private readonly capture: Capture,
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly replay: Replayed | null,
  ) {
    for (const checkpoint of replay?.revisionCheckpoints ?? []) {
      if (this.checkpoints.has(checkpoint.ordinal)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `Duplicate revision checkpoint ordinal ${checkpoint.ordinal}.`,
        );
      }
      this.checkpoints.set(checkpoint.ordinal, checkpoint);
    }
  }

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
      const replay = this.replayed();
      const slot = this.captured(operation, requested);
      const revId = await this.addressed(requested);
      if (slot !== undefined) this.#named.push({ ordinal: slot.ordinal, revId });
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
    const replay = this.replayed();
    const slot = this.captured("retain", displaced);
    const carried = this.carried(args);
    const target =
      carried ??
      record(this.project(await this.inspect(this.installation.component.rev.get, args)));
    if (target === undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Revision not found.");
    if (!same(displaced, this.row(target))) {
      const revId = await this.addressed(displaced);
      if (slot !== undefined) this.#named.push({ ordinal: slot.ordinal, revId });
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

  /**
   * The revision a replay carried for this restore, taken as its next checkpoint when that is a
   * restore of this row's revision.
   */
  private carried(args: Record<string, unknown>): Record<string, unknown> | undefined {
    const next = this.checkpoints.get(this.nextCheckpointOrdinal);
    if (next?.operation !== "restore") return undefined;
    if (next.revision.revId !== args.revId)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Revision checkpoint ${next.ordinal} restores another revision.`,
      );
    this.captured("restore", {
      table: String(args.table),
      rowId: String(args.rowId),
      deleted: next.revision.deleted,
    });
    return { ...next.revision, table: args.table, rowId: args.rowId };
  }

  /** Where the replay's checkpoints stand, and the revisions named so far. */
  get ledger(): Pick<Ledger, "checkpoint" | "named"> {
    return { checkpoint: this.nextCheckpointOrdinal, named: [...this.#named] };
  }

  /** Takes up where a nested call that joined this run left the checkpoints. */
  take({ checkpoint, named }: Pick<Ledger, "checkpoint" | "named">): void {
    for (let ordinal = this.nextCheckpointOrdinal; ordinal < checkpoint; ordinal += 1)
      this.checkpoints.delete(ordinal);
    this.nextCheckpointOrdinal = checkpoint;
    this.#named.splice(0, this.#named.length, ...named);
  }

  finish(): void {
    if (this.checkpoints.size > 0) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Mutation carried unconsumed revision checkpoints.",
      );
    }
  }

  private project(result: unknown): unknown {
    return projectRevision(this.installation.placements, this.installation.tableNames, result);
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
   * The identity the replay gives its next revision: the device named it by the mutation and the
   * checkpoint's ordinal, so both sides hold one revision under one id.
   */
  private replayed(): { createdAt: number; mutationId: string; ordinal: number } | undefined {
    return this.replay
      ? {
          createdAt: this.replay.mutationTime,
          mutationId: this.replay.mutationId,
          ordinal: this.nextCheckpointOrdinal,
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
  named(): ReadonlyArray<{ ordinal: number; revId: string }> {
    return this.#named;
  }

  /** Takes the replay's next revision checkpoint, which must name this operation on this row. */
  private captured(
    operation: Checkpoint["operation"],
    revision: RevisionRow,
  ): Checkpoint | undefined {
    if (!this.replay) return undefined;
    const ordinal = this.nextCheckpointOrdinal++;
    const checkpoint = this.checkpoints.get(ordinal);
    if (!checkpoint)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Missing revision checkpoint ordinal ${ordinal}.`,
      );
    this.checkpoints.delete(ordinal);
    if (checkpoint.operation !== operation) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Revision checkpoint ${ordinal} has the wrong operation.`,
      );
    }
    if (checkpoint.table !== revision.table || checkpoint.rowId !== revision.rowId) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Revision checkpoint ${ordinal} targets the wrong row.`,
      );
    }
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
