import type { FunctionReference, GenericDataModel, GenericMutationCtx } from "convex/server";
import { hostedError } from "../lib/error";

import { canonicalJson } from "../lib/hash";
import { record } from "../lib/record";
import { projectWireDoc } from "../schema/define";
import type { Capture } from "./capture";
import { componentPath } from "./hosted";
import type { Installation } from "./installation";
import { assertReplicated, mutationCall, projectRevision } from "./query";
import { Revisions } from "../component/revision";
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

/** One row as a revision holds it: its projected plain value, or its absence. */
export type RevisionExpectation = {
  table: string;
  rowId: string;
  deleted: boolean;
  value?: Record<string, unknown>;
};

/**
 * The revision calls a replicated mutation makes through `ctx.runMutation`: a create or retain
 * carries the replay's merge snapshots for that ordinal, and a restore is followed by the plain
 * write it grants.
 */
export class RevisionCapture {
  private readonly expectations: RevisionExpectation[] = [];
  private readonly checkpoints = new Map<number, Checkpoint>();
  private nextCheckpointOrdinal = 0;
  private readonly restored = new Map<
    string,
    { revId: string; snapshots: Checkpoint["snapshots"] }
  >();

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
      const requested = this.projected(this.expectation(args));
      if (operation === "create" && !same(await this.current(args), requested)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "rev.create must match the document visible in the current transaction.",
        );
      }
      const replay = this.replayed();
      const snapshots = this.captured(operation, requested);
      const { value: _value, ...rest } = args;
      return this.project(
        await this.invoked(
          replay && operation === "create" ? this.installation.component.rev.create : ref,
          {
            ...rest,
            ...requested,
            ...(replay ? { replay } : {}),
            ...(snapshots === undefined ? {} : { snapshots }),
          },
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
    if (selected.origin === "conflict" || selected.origin === "rejected")
      return this.project(await this.invoked(ref, args));
    const displaced = await this.current(args);
    const target = this.expectation(selected);
    if (!same(displaced, target)) {
      const replay = this.replayed();
      const snapshots = this.captured("retain", displaced);
      await this.invoked(this.installation.component.rev.retain, {
        ...displaced,
        origin: "displaced",
        ...(replay ? { replay } : {}),
        ...(snapshots === undefined ? {} : { snapshots }),
      });
    }
    const result = this.project(await this.invoked(ref, args));
    this.capture.revisionRestore(target);
    this.expectations.push(target);
    return result;
  });

  /**
   * A `runQuery` that answers a restored refused write's groups from the revision its device
   * carried, and every other read from the deployment.
   */
  readonly runQuery = (
    call: (
      ref: FunctionReference<"query", "public" | "internal", Record<string, unknown>, unknown>,
      args: Record<string, unknown>,
    ) => Promise<unknown>,
  ): typeof call => {
    return async (ref, args) => {
      const groups =
        componentPath(ref)?.endsWith("/rev/restoreRead") === true
          ? this.restored.get(Revisions.subject(String(args.table), String(args.rowId)))
          : undefined;
      return groups !== undefined && groups.revId === args.revId
        ? groups.snapshots
        : await call(ref, args);
    };
  };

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
    const snapshots = this.captured("restore", {
      table: String(args.table),
      rowId: String(args.rowId),
      deleted: next.revision.deleted,
    });
    this.restored.set(Revisions.subject(String(args.table), String(args.rowId)), {
      revId: next.revision.revId,
      snapshots: snapshots ?? [],
    });
    return { ...next.revision, table: args.table, rowId: args.rowId };
  }

  async finish(): Promise<void> {
    if (this.checkpoints.size > 0) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Mutation carried unconsumed revision checkpoints.",
      );
    }
    for (const expectation of this.expectations) {
      if (!same(await this.current(expectation), expectation)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          expectation.deleted
            ? "rev.restore must be followed by the matching document delete."
            : "rev.restore must be followed by the matching document replace.",
        );
      }
    }
  }

  hasRestore(table: string, rowId: string): boolean {
    return this.expectations.some(
      (expectation) => expectation.table === table && expectation.rowId === rowId,
    );
  }

  private project(result: unknown): unknown {
    return projectRevision(this.installation.placements, this.installation.tableNames, result);
  }

  private expectation(args: Record<string, unknown>): RevisionExpectation {
    const deleted = args.deleted === true;
    return {
      table: String(args.table),
      rowId: String(args.rowId),
      deleted,
      ...(deleted ? {} : { value: record(args.value) }),
    };
  }

  private projected(revision: RevisionExpectation): RevisionExpectation {
    if (revision.deleted) return revision;
    if (!this.installation.tableNames.includes(revision.table)) {
      throw hostedError(
        "EMBEDDED_UNSUPPORTED",
        `Replicated functions cannot access revisions for non-replicated table ${revision.table}.`,
      );
    }
    const value = projectWireDoc(
      this.installation.placements,
      revision.table,
      revision.value ?? {},
    );
    return { ...revision, value };
  }

  /** The row as this transaction sees it, in the shape a revision of it would hold. */
  private async current(args: Record<string, unknown>): Promise<RevisionExpectation> {
    const table = String(args.table);
    const rowId = String(args.rowId);
    const current = await this.capture.visible(table, rowId);
    if (current === null) return { table, rowId, deleted: true };
    const { _id, _creationTime, ...value } = current;
    return this.projected({ table, rowId, deleted: false, value });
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

  /** The merge snapshots the replay carried for its next revision checkpoint, in order. */
  private captured(
    operation: Checkpoint["operation"],
    revision: RevisionExpectation,
  ): Checkpoint["snapshots"] | undefined {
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
    if (revision.deleted && operation !== "restore" && checkpoint.snapshots.length > 0) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A deleted revision cannot carry merge checkpoints.",
      );
    }
    if (checkpoint.snapshots.length > 1_024) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Revision has too many merge fields.");
    }
    const fields = new Set<string>();
    for (const snapshot of checkpoint.snapshots) {
      if (fields.has(snapshot.field)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `Duplicate revision checkpoint field ${snapshot.field}.`,
        );
      }
      fields.add(snapshot.field);
    }
    return checkpoint.snapshots;
  }
}

function same(left: RevisionExpectation, right: RevisionExpectation): boolean {
  return (
    left.table === right.table &&
    left.rowId === right.rowId &&
    left.deleted === right.deleted &&
    (left.deleted || canonicalJson(left.value) === canonicalJson(right.value))
  );
}
