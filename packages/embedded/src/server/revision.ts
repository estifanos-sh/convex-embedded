import type { FunctionReference, GenericDataModel } from "convex/server";

import { canonicalJson } from "../lib/hash";
import { record } from "../lib/record";
import { projectWireDoc, type EmbeddedSchemaPlacements } from "../schema/define";
import type { WriteCapture } from "./capture";
import { componentPath, referencePath, row } from "./hosted";
import type { Installation, MergeKind } from "./installation";
import { assertReplicatedReference, mutationCall, projectRevision } from "./query";
import type { ReplayRequest } from "./replay";

export type RevisionCheckpoint = {
  ordinal: number;
  operation: "create" | "retain";
  table: string;
  rowId: string;
  snapshots: Array<{
    field: string;
    kind: MergeKind;
    bytes: ArrayBuffer;
    hash: string;
  }>;
};

type RevisionRunMutation = (
  ref: FunctionReference<
    "mutation",
    "public" | "internal",
    Record<string, unknown>,
    unknown,
    string | undefined
  >,
  args: Record<string, unknown>,
) => Promise<unknown>;

type RevisionRunQuery = (
  ref: FunctionReference<
    "query",
    "public" | "internal",
    Record<string, unknown>,
    unknown,
    string | undefined
  >,
  args: Record<string, unknown>,
) => Promise<unknown>;

export type RevisionExpectation = {
  table: string;
  rowId: string;
  deleted: boolean;
  value?: Record<string, unknown>;
};

export class RevisionCapture {
  private readonly expectations: RevisionExpectation[] = [];
  private readonly createReplay: Parameters<RevisionRunMutation>[0];
  private readonly checkpoints = new Map<number, RevisionCheckpoint>();
  private nextCheckpointOrdinal = 0;
  private nextOrdinal = 0;
  private readonly prefix: string;
  private readonly get: Parameters<RevisionRunQuery>[0];
  private readonly retain: Parameters<RevisionRunMutation>[0];

  private readonly tableNames: string[];
  private readonly placements: EmbeddedSchemaPlacements;
  private readonly manifest: Installation["manifest"];

  constructor(
    private readonly capture: WriteCapture,
    private readonly invoke: RevisionRunMutation,
    private readonly inspect: RevisionRunQuery,
    { component, tableNames, placements, manifest }: Installation,
    private readonly replay: ReplayRequest | null,
  ) {
    this.tableNames = tableNames;
    this.placements = placements;
    this.manifest = manifest;
    const path = referencePath(component.rev.create);
    if (!path?.endsWith("/rev/create")) {
      throw new Error("Embedded revision component reference is malformed.");
    }
    this.prefix = path.slice(0, -"/rev/create".length);
    this.get = component.rev.get;
    this.createReplay = component.rev.createReplay;
    this.retain = component.rev.retain;
    for (const checkpoint of replay?.revisionCheckpoints ?? []) {
      if (this.checkpoints.has(checkpoint.ordinal)) {
        throw new Error(`Duplicate revision checkpoint ordinal ${checkpoint.ordinal}.`);
      }
      this.checkpoints.set(checkpoint.ordinal, checkpoint);
    }
  }

  private readonly invoked: RevisionRunMutation = async (ref, args) => {
    try {
      return await this.invoke(ref, args);
    } finally {
      this.capture.clearMaterialized();
    }
  };

  readonly runMutation = mutationCall<GenericDataModel>(async (ref, args) => {
    const operation = this.operation(ref);
    if (operation === "create") {
      const current = await this.current(args);
      const requested = projectRevisionExpectation(
        this.placements,
        this.tableNames,
        revisionExpectation(args),
      );
      if (!sameRevisionValue(current, requested)) {
        throw new Error("rev.create must match the document visible in the current transaction.");
      }
      const ordinal = this.nextOrdinal;
      const replay = this.replay
        ? {
            createdAt: this.replay.mutationTime,
            mutationId: this.replay.mutationId,
            ordinal,
          }
        : undefined;
      this.nextOrdinal += 1;
      const snapshots = this.captured("create", requested);
      const result = await this.invoked(replay ? this.createReplay : ref, {
        ...revisionArgs(args, requested),
        ...(replay ? { replay } : {}),
        ...(snapshots === undefined ? {} : { snapshots }),
      });
      return this.projectResult(result);
    }
    if (operation === "retain") {
      const requested = projectRevisionExpectation(
        this.placements,
        this.tableNames,
        revisionExpectation(args),
      );
      const snapshots = this.captured("retain", requested);
      return this.projectResult(
        await this.invoked(ref, {
          ...revisionArgs(args, requested),
          ...(snapshots === undefined ? {} : { snapshots }),
        }),
      );
    }
    if (operation === undefined) {
      if (componentPath(ref) === undefined) {
        assertReplicatedReference(this.manifest, ref, "mutation");
        throw new Error(
          "Embedded replicated mutations cannot call nested app mutations until their writes can join the parent replay capture.",
        );
      }
      return await this.invoked(ref, args);
    }
    if (operation !== "restore") return await this.invoked(ref, args);

    const displaced = await this.current(args);
    const selected = record(this.projectResult(await this.inspect(this.get, args)));
    if (selected === undefined) throw new Error("Revision not found.");
    const target = revisionExpectation(selected);
    if (!sameRevisionValue(displaced, target)) {
      const snapshots = this.captured("retain", displaced);
      await this.invoked(this.retain, {
        ...displaced,
        origin: "displaced",
        ...(snapshots === undefined ? {} : { snapshots }),
      });
    }
    const result = this.projectResult(await this.invoked(ref, args));
    this.capture.revisionRestore(target);
    this.expectations.push(target);
    return result;
  });

  private projectResult(result: unknown): unknown {
    return projectRevision(this.placements, this.tableNames, result);
  }

  async finish(): Promise<void> {
    if (this.checkpoints.size > 0) {
      throw new Error("Mutation carried unconsumed revision checkpoints.");
    }
    for (const expectation of this.expectations) {
      const current = await this.current(expectation);
      if (!sameRevisionValue(current, expectation)) {
        throw new Error(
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

  private operation(ref: Parameters<RevisionRunMutation>[0]): string | undefined {
    const path = referencePath(ref);
    const prefix = `${this.prefix}/rev/`;
    return path?.startsWith(prefix) ? path.slice(prefix.length) : undefined;
  }

  private async current(args: Record<string, unknown>): Promise<RevisionExpectation> {
    const table = String(args.table);
    const rowId = String(args.rowId);
    const current = await row(this.capture.db, table, rowId);
    return current === null
      ? { table, rowId, deleted: true }
      : projectRevisionExpectation(this.placements, this.tableNames, {
          table,
          rowId,
          deleted: false,
          value: withoutSystemFields(current),
        });
  }

  /** The merge snapshots the replay carried for its next revision checkpoint, in order. */
  private captured(
    operation: RevisionCheckpoint["operation"],
    revision: RevisionExpectation,
  ): RevisionCheckpoint["snapshots"] | undefined {
    if (!this.replay) return undefined;
    const ordinal = this.nextCheckpointOrdinal;
    this.nextCheckpointOrdinal += 1;
    const checkpoint = this.checkpoints.get(ordinal);
    if (!checkpoint) throw new Error(`Missing revision checkpoint ordinal ${ordinal}.`);
    this.checkpoints.delete(ordinal);
    if (checkpoint.operation !== operation) {
      throw new Error(`Revision checkpoint ${ordinal} has the wrong operation.`);
    }
    if (checkpoint.table !== revision.table) {
      throw new Error(`Revision checkpoint ${ordinal} targets the wrong table.`);
    }
    if (checkpoint.rowId !== revision.rowId) {
      throw new Error(`Revision checkpoint ${ordinal} targets the wrong row.`);
    }
    if (revision.deleted && checkpoint.snapshots.length > 0) {
      throw new Error("A deleted revision cannot carry merge checkpoints.");
    }
    if (checkpoint.snapshots.length > 1_024) {
      throw new Error("Revision has too many merge fields.");
    }
    const fields = new Set<string>();
    for (const snapshot of checkpoint.snapshots) {
      if (fields.has(snapshot.field)) {
        throw new Error(`Duplicate revision checkpoint field ${snapshot.field}.`);
      }
      fields.add(snapshot.field);
    }
    return checkpoint.snapshots;
  }
}

export function revisionExpectation(args: Record<string, unknown>): RevisionExpectation {
  return {
    table: String(args.table),
    rowId: String(args.rowId),
    deleted: args.deleted === true,
    ...(args.deleted === true ? {} : { value: record(args.value) }),
  };
}

export function revisionArgs(
  args: Record<string, unknown>,
  revision: RevisionExpectation,
): Record<string, unknown> {
  const projected: Record<string, unknown> = {
    ...args,
    table: revision.table,
    rowId: revision.rowId,
  };
  if (revision.deleted) {
    delete projected.value;
  } else {
    projected.value = revision.value;
  }
  return projected;
}

function withoutSystemFields(document: Record<string, unknown>): Record<string, unknown> {
  const { _id, _creationTime, ...value } = document;
  return value;
}

function sameRevisionValue(left: RevisionExpectation, right: RevisionExpectation): boolean {
  return (
    left.table === right.table &&
    left.rowId === right.rowId &&
    left.deleted === right.deleted &&
    (left.deleted || canonicalJson(left.value) === canonicalJson(right.value))
  );
}

export function projectRevisionExpectation(
  placements: EmbeddedSchemaPlacements,
  tableNames: string[],
  revision: RevisionExpectation,
): RevisionExpectation {
  if (revision.deleted) return revision;
  if (!tableNames.includes(revision.table)) {
    throw new Error(
      `Replicated functions cannot access revisions for non-replicated table ${revision.table}.`,
    );
  }
  return {
    ...revision,
    value: projectWireDoc(placements, revision.table, revision.value ?? {}),
  };
}
