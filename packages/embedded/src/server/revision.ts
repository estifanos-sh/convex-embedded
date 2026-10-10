import type { FunctionReference, GenericDataModel, GenericMutationCtx } from "convex/server";
import { hostedError } from "../lib/error";

import { revisionAddress } from "../lib/hash";
import { Value } from "../runtime/value";
import { record } from "../lib/record";
import type { Capture } from "./capture";
import { componentPath } from "./hosted";
import type { Installation } from "./installation";
import { assertReplicated, mutationCall, projectRevision } from "./query";
import type { ReplayRequest } from "./replay";

type Checkpoint = ReplayRequest["revisionCheckpoints"][number];
type MutationRef = FunctionReference<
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
 * The revision calls a replicated mutation makes through `ctx.runMutation`: a create or retain is
 * named by the replay's next checkpoint ordinal, so device and deployment hold it under one id,
 * and a restore of a refused write takes the revision its replay carried.
 */
export class RevisionCapture {
  private readonly checkpoints = new Map<number, Checkpoint>();
  private nextCheckpointOrdinal = 0;

  constructor(
    private readonly capture: Capture,
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly replay: ReplayRequest | null,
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

  readonly runMutation = mutationCall<GenericDataModel>(async (ref, args) => {
    const path = componentPath(ref);
    if (path === undefined) {
      assertReplicated(this.installation.manifest, ref, "mutation");
      throw hostedError(
        "EMBEDDED_UNSUPPORTED",
        "Embedded replicated mutations cannot call nested app mutations until their writes can join the parent replay capture.",
      );
    }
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
      const revId = await this.addressed(operation, requested);
      const { value: _value, ...rest } = args;
      return this.project(
        await this.invoked(
          replay && operation === "create" ? this.installation.component.rev.create : ref,
          { ...rest, ...requested, revId, ...(replay ? { replay } : {}) },
        ),
      );
    }
    if (operation !== "restore") return await this.invoked(ref, args);
    const carried = this.carried(args);
    if (carried !== undefined) {
      // The device restored a refused write it holds: the deployment marks its own copy active
      // when it keeps one, and a write it denied it never held.
      if ((await this.inspect(this.installation.component.rev.get, args)) !== null)
        await this.invoked(ref, args);
      return this.project(carried);
    }
    const selected = record(
      this.project(await this.inspect(this.installation.component.rev.get, args)),
    );
    if (selected === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Revision not found.");
    if (selected.origin === "rejected") return this.project(await this.invoked(ref, args));
    const displaced = await this.current(args);
    if (!same(displaced, this.row(selected))) {
      const replay = this.replayed();
      const revId = await this.addressed("retain", displaced);
      await this.invoked(this.installation.component.rev.retain, {
        ...displaced,
        origin: "displaced",
        revId,
        ...(replay ? { replay } : {}),
      });
    }
    return this.project(await this.invoked(ref, args));
  });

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
   * The content address a create or retain names its revision by: the one a replay's checkpoint
   * carries, which its device derived and the replay keeps whatever its own run snapshots, so the
   * revision is one row on every replica; else the row and its values as every replica names
   * them, hashed.
   */
  private async addressed(operation: "create" | "retain", row: RevisionRow): Promise<string> {
    const checkpoint = this.captured(operation, row);
    if (checkpoint !== undefined) {
      if (!("revId" in checkpoint))
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `Revision checkpoint ${checkpoint.ordinal} names no revision.`,
        );
      return checkpoint.revId;
    }
    const named = await this.capture.lineages.row(row.table, row.rowId, row.value);
    return await revisionAddress({
      table: row.table,
      lineage: named.id,
      deleted: row.deleted,
      value: named.value,
    });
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
