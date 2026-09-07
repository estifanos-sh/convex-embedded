// Instrumented, source-free hosted-store oracle. This is test support, not a
// Convex emulator or a production storage adapter.

export type FeedPrefix = {
  throughCommitTs: bigint | null;
  entryCount: bigint;
  prefixDigest: string;
  contextRoot: string;
  stateRoot: string;
  pageDirectoryRoot: string;
  orderDirectoryRoot: string;
};

export type CheckpointRecord = {
  id: string;
  lineage: string;
  epoch: bigint;
  prefix: FeedPrefix & { throughCommitTs: bigint };
};

export type ConfirmedReplicaRecord = {
  id: string;
  replica: string;
  lineage: string;
  epoch: bigint;
  confirmed: (FeedPrefix & { throughCommitTs: bigint }) | null;
  working: FeedPrefix | null;
  publishedContextRoot: string | null;
};

export type FeedRecord = {
  id: string;
  lineage: string;
  epoch: bigint;
  committedAt: bigint;
  entryDigest: string;
};

export type NativeStoreData = {
  checkpoints: readonly CheckpointRecord[];
  confirmedReplicas: readonly ConfirmedReplicaRecord[];
  feedEntries: readonly FeedRecord[];
};

export type NativeStoreRead = {
  lineage: string;
  epoch: bigint;
  suffixBound: number;
  genesis: FeedPrefix & { throughCommitTs: null };
};

export type AccessScope = {
  lineage: string | null;
  epoch: bigint | null;
};

export type RangeAccess = {
  kind: "range";
  purpose: "latestFeed" | "checkpointBase" | "confirmedReplicaBase" | "suffix";
  table: "checkpoints" | "confirmedReplicas" | "feedEntries";
  index:
    | "by_lineage_epoch_through"
    | "by_lineage_epoch_confirmed_through"
    | "by_lineage_epoch_committed_at";
  scope: AccessScope;
  lowerExclusive: bigint | null;
  upperInclusive: bigint | null;
  order: "asc" | "desc";
  take: number;
  returnedIds: readonly string[];
  documentsRead: number;
  bytesRead: number;
};

export type PointAccess = {
  kind: "point";
  table: "fieldHeads";
  key: string;
  result: "hit" | "miss";
  returnedIds: readonly string[];
  documentsRead: number;
  bytesRead: number;
};

export type StoreAccess = PointAccess | RangeAccess;

export type AccessMeters = {
  pointLookups: number;
  indexedRangeLookups: number;
  documentsRead: number;
  bytesRead: number;
  canonicalBytesDecoded: number;
  recordsDecoded: number;
  immutableNodesRead: number;
  immutableNodesWritten: number;
  hashesComputed: number;
  documentsWritten: number;
  documentsDeleted: number;
};

export type SelectedBase = {
  source: "genesis" | "checkpoint" | "confirmedReplica";
  rowId: string | null;
  prefix: FeedPrefix;
};

export type CurrentStoreRead = {
  status: "current";
  upperCommitTs: bigint | null;
  base: SelectedBase;
  materialized: {
    base: FeedPrefix;
    suffix: readonly FeedRecord[];
  };
  accesses: readonly StoreAccess[];
  meters: AccessMeters;
};

export type CatchUpStoreRead = {
  status: "catchUp";
  upperCommitTs: bigint;
  base: SelectedBase;
  accesses: readonly StoreAccess[];
  meters: AccessMeters;
};

export type NativeStoreReadResult = CurrentStoreRead | CatchUpStoreRead;

export type NativeStore = {
  readSourceFree(request: NativeStoreRead): NativeStoreReadResult;
};

export type NativeStoreMutant = "allReplica" | "allHistory" | "sharedHead";

export type AccessIntersection = {
  left: number;
  right: number;
  table: StoreAccess["table"];
};

type StoreMode = "bounded" | NativeStoreMutant;
type CommittedPrefix = FeedPrefix & { throughCommitTs: bigint };
type BaseCandidate = {
  source: "checkpoint" | "confirmedReplica";
  rowId: string;
  prefix: CommittedPrefix;
};

const encodedBytes = (value: unknown): number =>
  new TextEncoder().encode(
    JSON.stringify(value, (_key, part: unknown): unknown =>
      typeof part === "bigint" ? part.toString() : part,
    ),
  ).byteLength;

const rangeAccess = (
  access: Omit<RangeAccess, "documentsRead" | "bytesRead" | "returnedIds">,
  rows: readonly { id: string }[],
): RangeAccess => ({
  ...access,
  returnedIds: rows.map((row) => row.id),
  documentsRead: rows.length,
  bytesRead: rows.reduce((total, row) => total + encodedBytes(row), 0),
});

const compareThrough = (left: bigint | null, right: bigint | null): number => {
  if (left === right) return 0;
  if (left === null) return -1;
  if (right === null) return 1;
  return left < right ? -1 : 1;
};

const prefixesEqual = (left: FeedPrefix, right: FeedPrefix): boolean =>
  left.throughCommitTs === right.throughCommitTs &&
  left.entryCount === right.entryCount &&
  left.prefixDigest === right.prefixDigest &&
  left.contextRoot === right.contextRoot &&
  left.stateRoot === right.stateRoot &&
  left.pageDirectoryRoot === right.pageDirectoryRoot &&
  left.orderDirectoryRoot === right.orderDirectoryRoot;

export const deriveAccessMeters = (accesses: readonly StoreAccess[]): AccessMeters => {
  const documentsRead = accesses.reduce((total, access) => total + access.documentsRead, 0);
  return {
    pointLookups: accesses.filter((access) => access.kind === "point").length,
    indexedRangeLookups: accesses.filter((access) => access.kind === "range").length,
    documentsRead,
    bytesRead: accesses.reduce((total, access) => total + access.bytesRead, 0),
    canonicalBytesDecoded: 0,
    recordsDecoded: documentsRead,
    immutableNodesRead: 0,
    immutableNodesWritten: 0,
    hashesComputed: 0,
    documentsWritten: 0,
    documentsDeleted: 0,
  };
};

export class NativeStoreInvariantError extends Error {
  readonly accesses: readonly StoreAccess[];
  readonly meters: AccessMeters;

  constructor(message: string, accesses: readonly StoreAccess[]) {
    super(message);
    this.name = "NativeStoreInvariantError";
    this.accesses = accesses;
    this.meters = deriveAccessMeters(accesses);
  }
}

const validateRead = (request: NativeStoreRead): void => {
  if (request.lineage.length === 0) throw new Error("lineage must not be empty");
  if (request.epoch < 0n) throw new Error("epoch must be nonnegative");
  if (!Number.isSafeInteger(request.suffixBound) || request.suffixBound < 0)
    throw new Error("suffixBound must be a nonnegative safe integer");
  if (request.suffixBound === Number.MAX_SAFE_INTEGER)
    throw new Error("suffixBound must leave room for the bound-plus-one read");
};

class InstrumentedNativeStore implements NativeStore {
  readonly #data: NativeStoreData;
  readonly #mode: StoreMode;

  constructor(data: NativeStoreData, mode: StoreMode) {
    this.#data = data;
    this.#mode = mode;
  }

  readSourceFree(request: NativeStoreRead): NativeStoreReadResult {
    validateRead(request);
    const accesses: StoreAccess[] = [];

    const latestFeedRows = this.#data.feedEntries
      .filter((row) => row.lineage === request.lineage && row.epoch === request.epoch)
      .sort((left, right) => -compareThrough(left.committedAt, right.committedAt))
      .slice(0, 1);
    accesses.push(
      rangeAccess(
        {
          kind: "range",
          purpose: "latestFeed",
          table: "feedEntries",
          index: "by_lineage_epoch_committed_at",
          scope: { lineage: request.lineage, epoch: request.epoch },
          lowerExclusive: null,
          upperInclusive: null,
          order: "desc",
          take: 1,
        },
        latestFeedRows,
      ),
    );

    const checkpointRows = this.#data.checkpoints
      .filter((row) => row.lineage === request.lineage && row.epoch === request.epoch)
      .sort(
        (left, right) => -compareThrough(left.prefix.throughCommitTs, right.prefix.throughCommitTs),
      )
      .slice(0, 1);
    accesses.push(
      rangeAccess(
        {
          kind: "range",
          purpose: "checkpointBase",
          table: "checkpoints",
          index: "by_lineage_epoch_through",
          scope: { lineage: request.lineage, epoch: request.epoch },
          lowerExclusive: null,
          upperInclusive: null,
          order: "desc",
          take: 1,
        },
        checkpointRows,
      ),
    );

    const allReplicaRows = this.#data.confirmedReplicas
      .filter((row) => row.confirmed !== null)
      .sort(
        (left, right) =>
          -compareThrough(left.confirmed!.throughCommitTs, right.confirmed!.throughCommitTs),
      );
    const replicaRows =
      this.#mode === "allReplica"
        ? allReplicaRows
        : allReplicaRows
            .filter((row) => row.lineage === request.lineage && row.epoch === request.epoch)
            .slice(0, 1);
    accesses.push(
      rangeAccess(
        {
          kind: "range",
          purpose: "confirmedReplicaBase",
          table: "confirmedReplicas",
          index: "by_lineage_epoch_confirmed_through",
          scope:
            this.#mode === "allReplica"
              ? { lineage: null, epoch: null }
              : { lineage: request.lineage, epoch: request.epoch },
          lowerExclusive: null,
          upperInclusive: null,
          order: "desc",
          take: this.#mode === "allReplica" ? this.#data.confirmedReplicas.length + 1 : 1,
        },
        replicaRows,
      ),
    );

    const checkpointCandidate = checkpointRows[0];
    const replicaCandidate = replicaRows.find(
      (row) =>
        row.lineage === request.lineage && row.epoch === request.epoch && row.confirmed !== null,
    );
    const base = this.#selectBase(
      request.genesis,
      checkpointCandidate
        ? {
            source: "checkpoint",
            rowId: checkpointCandidate.id,
            prefix: checkpointCandidate.prefix,
          }
        : null,
      replicaCandidate?.confirmed
        ? {
            source: "confirmedReplica",
            rowId: replicaCandidate.id,
            prefix: replicaCandidate.confirmed,
          }
        : null,
      accesses,
    );

    const baseThrough = base.prefix.throughCommitTs;
    const latestFeedThrough = latestFeedRows[0]?.committedAt ?? null;
    const upperCommitTs =
      compareThrough(latestFeedThrough, baseThrough) >= 0 ? latestFeedThrough : baseThrough;
    if (upperCommitTs === null) {
      return {
        status: "current",
        upperCommitTs: null,
        base,
        materialized: { base: base.prefix, suffix: [] },
        accesses,
        meters: deriveAccessMeters(accesses),
      };
    }

    if (this.#mode === "sharedHead") {
      const head = {
        id: `field-head:${request.lineage}`,
        lineage: request.lineage,
        epoch: request.epoch,
        upperCommitTs,
      };
      accesses.push({
        kind: "point",
        table: "fieldHeads",
        key: request.lineage,
        result: "hit",
        returnedIds: [head.id],
        documentsRead: 1,
        bytesRead: encodedBytes(head),
      });
    }

    const matchingFeed = this.#data.feedEntries
      .filter((row) => row.lineage === request.lineage && row.epoch === request.epoch)
      .sort((left, right) => compareThrough(left.committedAt, right.committedAt));
    const feedRows =
      this.#mode === "allHistory"
        ? matchingFeed
        : matchingFeed
            .filter(
              (row) =>
                (baseThrough === null || row.committedAt > baseThrough) &&
                row.committedAt <= upperCommitTs,
            )
            .slice(0, request.suffixBound + 1);
    accesses.push(
      rangeAccess(
        {
          kind: "range",
          purpose: "suffix",
          table: "feedEntries",
          index: "by_lineage_epoch_committed_at",
          scope: { lineage: request.lineage, epoch: request.epoch },
          lowerExclusive: this.#mode === "allHistory" ? null : baseThrough,
          upperInclusive: this.#mode === "allHistory" ? null : upperCommitTs,
          order: "asc",
          take: this.#mode === "allHistory" ? matchingFeed.length + 1 : request.suffixBound + 1,
        },
        feedRows,
      ),
    );

    const suffix = feedRows.filter(
      (row) =>
        (baseThrough === null || row.committedAt > baseThrough) && row.committedAt <= upperCommitTs,
    );
    const meters = deriveAccessMeters(accesses);
    if (suffix.length > request.suffixBound) {
      return {
        status: "catchUp",
        upperCommitTs,
        base,
        accesses,
        meters,
      };
    }
    return {
      status: "current",
      upperCommitTs,
      base,
      materialized: { base: base.prefix, suffix },
      accesses,
      meters,
    };
  }

  #selectBase(
    genesis: FeedPrefix & { throughCommitTs: null },
    checkpoint: BaseCandidate | null,
    replica: BaseCandidate | null,
    accesses: readonly StoreAccess[],
  ): SelectedBase {
    if (!checkpoint && !replica) return { source: "genesis", rowId: null, prefix: genesis };
    if (!checkpoint) return replica!;
    if (!replica) return checkpoint;
    const order = compareThrough(checkpoint.prefix.throughCommitTs, replica.prefix.throughCommitTs);
    if (order > 0) return checkpoint;
    if (order < 0) return replica;
    if (!prefixesEqual(checkpoint.prefix, replica.prefix)) {
      throw new NativeStoreInvariantError(
        `equal cut ${checkpoint.prefix.throughCommitTs} has mismatched checkpoint and confirmed-replica prefixes`,
        accesses,
      );
    }
    return checkpoint;
  }
}

export const createNativeStore = (data: NativeStoreData): NativeStore =>
  new InstrumentedNativeStore(data, "bounded");

export const createNativeStoreMutant = (
  mutant: NativeStoreMutant,
  data: NativeStoreData,
): NativeStore => new InstrumentedNativeStore(data, mutant);

const scopesIntersect = (left: AccessScope, right: AccessScope): boolean =>
  (left.lineage === null || right.lineage === null || left.lineage === right.lineage) &&
  (left.epoch === null || right.epoch === null || left.epoch === right.epoch);

const spansIntersect = (left: RangeAccess, right: RangeAccess): boolean => {
  if (left.upperInclusive !== null && right.lowerExclusive !== null)
    if (left.upperInclusive <= right.lowerExclusive) return false;
  if (right.upperInclusive !== null && left.lowerExclusive !== null)
    if (right.upperInclusive <= left.lowerExclusive) return false;
  return true;
};

const accessesIntersect = (left: StoreAccess, right: StoreAccess): boolean => {
  if (left.table !== right.table || left.kind !== right.kind) return false;
  if (left.kind === "point" && right.kind === "point") return left.key === right.key;
  if (left.kind === "range" && right.kind === "range")
    return (
      left.index === right.index &&
      scopesIntersect(left.scope, right.scope) &&
      spansIntersect(left, right)
    );
  return false;
};

export const accessIntersections = (
  left: readonly StoreAccess[],
  right: readonly StoreAccess[],
): readonly AccessIntersection[] => {
  const intersections: AccessIntersection[] = [];
  for (const [leftIndex, leftAccess] of left.entries()) {
    for (const [rightIndex, rightAccess] of right.entries()) {
      if (accessesIntersect(leftAccess, rightAccess))
        intersections.push({ left: leftIndex, right: rightIndex, table: leftAccess.table });
    }
  }
  return intersections;
};
