import { createHash } from "node:crypto";

type Dict = Record<string, unknown>;

export type Metrics = {
  members: number;
  bodyBytes: number;
  distinctContainers: number;
};

export type State = {
  outerSettlements: number;
  groups: number;
  actors: number;
  aliases: number;
  tombstones: number;
  ordinaryWrites: number;
  schedules: number;
  uploads: number;
  insertAllocations: number;
  resultPublications: number;
  bodyRows: 0;
};

export type Envelope = {
  id: string;
  lineage: string;
  fullHex: string;
};

type ContextActor = { actor: string; counter: number; height: number };
type Lineage =
  | { label: string; kind: "final"; table: string; hostedRowId: string; field: string }
  | { label: string; kind: "provisional"; digestHex: string };

export type OrderingCase = {
  name: string;
  initialActors: Array<{
    lineage: string;
    epoch: number;
    actor: string;
    counter: number;
    height: number;
  }>;
  initialReceipts: Array<{
    lineage: string;
    epoch: number;
    actors: ContextActor[];
    provenance: "canonicalTail" | "normalizedFacts" | "settlementOnly";
  }>;
  envelopes: Envelope[];
  steps: Array<Record<string, unknown>>;
};

type GroupSeed = {
  lineage: string;
  fullHex: string;
  ownerAuthenticatedAs: string;
  ownerReplayId: string;
  outcome: "applied" | "rejected";
};

type Bundle = {
  id: string;
  replayId: string;
  lineage: string;
  insertAlias?: { alias: string; finalLineage: string };
  ordinaryWrites: number;
  schedules: number;
  uploads: number;
  members: Array<{ fullHex: string }>;
  handler: {
    kind: "success" | "applicationFailure" | "bareError" | "privateAbortCaught" | "semanticFailure";
    reached: number[];
    failing?: number;
    raceAtCommit?: "tombstone" | "aliasToOther";
  };
};

export type TransactionCase = {
  name: string;
  authenticatedAs: string;
  initial: {
    groups: GroupSeed[];
    actors: Array<{ lineage: string; actor: string; authenticatedAs: string }>;
    aliases: Array<{ alias: string; finalLineage: string }>;
    tombstones: string[];
  };
  bundle: Bundle;
  expected: { outcome: string; metrics: Metrics; state: State };
};

type FoldBase = {
  id: string;
  throughCommitTs: string;
  entryCount: string;
  rootHashes: string[];
  aheadMembers: number;
};

type FeedFoldCase = {
  name: string;
  initial: {
    feed: Array<{ id: string; committedAt: string; settlementIds: string[] }>;
    checkpoints: FoldBase[];
    availableRootHashes: string[];
    retainedRevisionBaseIds: string[];
    settlementIds: string[];
  };
  attempts: Array<{
    kind: "ordinary" | "exactRetry";
    fault: "none" | "beforePublication" | "afterPublicationResponseLost";
    checkpoint: FoldBase;
    removalChoice: "feedEntry";
    removeFeedId: string;
    expected: {
      outcome: string;
      readFeedIds: string[];
      removedRecordKinds: Array<"feedEntry">;
      documentsWritten: number;
      documentsDeleted: number;
    };
  }>;
  expectedFinal: {
    feedIds: string[];
    checkpointIds: string[];
    settlementIds: string[];
    laggingInstallBaseId: string;
    revisionRestoreBaseIds: string[];
  };
};

type RepresentationGcCase = {
  name: string;
  lineageKeyHex: string;
  ownerEpoch: string;
  existingLogicalKeys: number;
  firstPushCommitTs: string;
  pushes: number;
  membersPerPush: number;
  logicalKeysPerPush: number;
  removalTraversalLimit: number;
  crashBeforeTraversalBatch: number;
  sameLogicalKeyProbe: {
    logicalKeyIndex: number;
    versions: Array<{ fromCommitTs: string; throughCommitTs: string | null }>;
    retainedCuts: string[];
    retainedKinds: Array<"revision" | "checkpoint">;
    removeCutCommitTs: string;
  };
  pins: Array<{
    id: string;
    kind: "revision" | "activeOrigin";
    cutCommitTs: string;
  }>;
  expected: {
    committedPushes: number;
    coalescedMembers: number;
    intermediateMemberVersions: number;
    rolledBackAttempts: number;
    currentVersions: number;
    retainedHistoricalVersions: number;
    totalVersions: number;
    deletedVersions: number;
    maximumCommittedVersions: number;
    maximumAffectedKeyReadsPerPush: number;
    maximumAffectedKeyDeletesPerPush: number;
    maximumNodeWritesPerPush: number;
    removalTraversalBatches: number;
    maximumRemovalNodeVersionReads: number;
    maximumRemovalCurrentVersionReads: number;
    maximumRemovalCheckpointPinReads: number;
    maximumRemovalRootPinReads: number;
    maximumRemovalCursorReads: number;
    maximumRemovalDocumentsRead: number;
    maximumRemovalDocumentsWritten: number;
    maximumRemovalDeletes: number;
    removalReopens: number;
    maximumRemovalCursorFrames: number;
    wideRemovalNodeChildren: number;
    deepRemovalCursorAccepted: boolean;
    duplicateNodeRefLogicalKeySafe: boolean;
    sameLogicalKeyHistoricalVersions: number;
    sameLogicalKeyVersionReads: number;
    singleOwnerRemovalSafe: boolean;
    checkpointVersionSurvivesSingleOwnerRemoval: boolean;
    removalRootPreservedUntilCompletion: boolean;
    removalPostorder: boolean;
    revisionReadableAfterRemoval: boolean;
    removalOwnerPresentAfterCompletion: boolean;
    activeOriginVersionSurvives: boolean;
    pinRaceRetries: number;
    pinRaceProtected: boolean;
    sameTransactionPostStatePinUsesReplacement: boolean;
    unresolvedCommitTsReads: number;
    sourceBodyReads: number;
    sharedHeadWrites: number;
  };
  mutants: Array<
    | "ignorePins"
    | "noReclamation"
    | "sharedRefcount"
    | "sourceLookup"
    | "partialCrash"
    | "compareUnresolvedCommitTs"
    | "unboundedPinScan"
    | "intermediateMemberVersions"
    | "missConcurrentPin"
    | "retainOldForPostStatePin"
    | "malformedRemovalCursor"
    | "preorderDeletesParent"
    | "cursorDepthOverflow"
    | "byRefRemoval"
    | "collapseHistoricalByLogicalKey"
  >;
};

type ClockPatriciaCase = {
  name: string;
  actorSeedHex: string;
  actorCount: number;
  changedActorsPerReceipt: number;
  expected: {
    oneActorPhysicalNodes: number;
    actorCount: number;
    physicalNodes: number;
    maximumPhysicalPath: number;
    changedActors: number;
    receiptPhysicalReads: number;
    receiptPhysicalWrites: number;
    receiptSemanticHashWorkUpperBound: number;
    semanticRootHash: string;
    reorderedSemanticRootHash: string;
  };
  mutants: Array<"fakeSummary" | "corruptNode" | "corruptDeepNode" | "full129Rows">;
};

export type DurabilityFixture = {
  format: "convex-crdt-durability/v1";
  status: "normative-reference-contract";
  proof: "independent-models-not-real-convex";
  decisions: {
    hostedGroupBodyTable: false;
    hostedPendingGroups: false;
    actorRetirement: "none-in-v1";
    acknowledgementKeying: "complete-intent-identity";
    missingContext: "private-abort-no-writes";
  };
  fixtureLimits: {
    membersPerBundle: number;
    bodyBytesPerBundle: number;
    distinctContainersPerBundle: number;
  };
  lineages: Lineage[];
  orderingCases: OrderingCase[];
  transactionCases: TransactionCase[];
  outerRetryCases: Array<{
    name: string;
    stored: OuterClaim;
    attempt: OuterClaim;
    expected: {
      outcome: "exactRetry" | "fingerprintConflict" | "ownerConflict";
      effectExecutions: 0;
    };
  }>;
  localTransitionCases: Array<{
    name: string;
    terminal: "applied" | "refused";
    crashAfter: "none" | "outcome" | "intent" | "envelopeRemoval";
    expected: { envelope: boolean; outcome: boolean; intent: boolean };
  }>;
  acknowledgementCases: Array<{
    name: string;
    intent: { authenticatedAs: string; replayId: string; fullHex: string };
    host: { authenticatedAs: string; replayId: string; fullHex: string } | null;
    callAuthenticatedAs: string | null;
    response: "valid" | "transportFailure" | "malformed";
    retirementCrash: boolean;
    expected: { outcome: string; hostSettlement: boolean; localIntent: boolean };
  }>;
  feedFoldCases: FeedFoldCase[];
  representationGcCase: RepresentationGcCase;
  clockPatriciaCase: ClockPatriciaCase;
  batchCase: {
    name: string;
    intents: string[];
    responses: Array<{ intent: string; outcome: string }>;
    expectedRemaining: string[];
  };
};

type OuterClaim = {
  authenticatedAs: string;
  replayId: string;
  ordinaryWrites: number;
  members: string[];
};

function record(value: unknown, path: string): Dict {
  if (value === null || typeof value !== "object" || Array.isArray(value))
    throw new TypeError(`${path} must be an object`);
  return value as Dict;
}

function exact(value: Dict, keys: readonly string[], path: string): void {
  const expected = new Set(keys);
  for (const key of Object.keys(value))
    if (!expected.has(key)) throw new TypeError(`${path}.${key} is not allowed`);
  for (const key of keys) if (!(key in value)) throw new TypeError(`${path}.${key} is required`);
}

function array(value: unknown, path: string): unknown[] {
  if (!Array.isArray(value)) throw new TypeError(`${path} must be an array`);
  return value;
}

function string(value: unknown, path: string): string {
  if (typeof value !== "string" || value.length === 0)
    throw new TypeError(`${path} must be a nonempty string`);
  return value;
}

function uint(value: unknown, path: string): number {
  if (!Number.isSafeInteger(value) || Number(value) < 0)
    throw new TypeError(`${path} must be an unsigned safe integer`);
  return Number(value);
}

function bool(value: unknown, path: string): boolean {
  if (typeof value !== "boolean") throw new TypeError(`${path} must be a boolean`);
  return value;
}

function oneOf<const Value extends string>(
  value: unknown,
  values: readonly Value[],
  path: string,
): Value {
  const parsed = string(value, path);
  if (!values.includes(parsed as Value)) throw new TypeError(`${path} has an unknown value`);
  return parsed as Value;
}

function strings(value: unknown, path: string): string[] {
  return array(value, path).map((item, index) => string(item, `${path}[${index}]`));
}

function hex(value: unknown, path: string): string {
  const result = string(value, path);
  if (result.length % 2 !== 0 || !/^[0-9a-f]+$/.test(result))
    throw new TypeError(`${path} must be canonical nonempty hex`);
  return result;
}

type DecodedGroup = {
  fullHex: string;
  byteLength: number;
  groupId: string;
  actor: string;
  counter: bigint;
  epoch: bigint;
  authorContextRoot: string;
  containers: string[];
};

function decodeGroup(fullHex: string): DecodedGroup {
  const bytes = Uint8Array.from(Buffer.from(fullHex, "hex"));
  let cursor = 0;
  const take = (length: number): Uint8Array => {
    if (length > bytes.length - cursor) throw new TypeError("CGRP/v1 truncated");
    const value = bytes.subarray(cursor, cursor + length);
    cursor += length;
    return value;
  };
  const byte = (): number => take(1)[0]!;
  const be = (value: Uint8Array): bigint => {
    let result = 0n;
    for (const part of value) result = (result << 8n) | BigInt(part);
    return result;
  };
  const toHex = (value: Uint8Array): string => Buffer.from(value).toString("hex");
  if (toHex(take(4)) !== "43475250") throw new TypeError("CGRP/v1 magic");
  if (byte() !== 1) throw new TypeError("CGRP/v1 version");
  const declared = Number(be(take(4)));
  if (declared !== bytes.length) throw new TypeError("CGRP/v1 declared length");
  const groupBytes = take(24);
  if (groupBytes.subarray(0, 16).every((part) => part === 0))
    throw new TypeError("CGRP/v1 zero actor");
  const groupId = toHex(groupBytes);
  const actor = toHex(groupBytes.subarray(0, 16));
  const counter = be(groupBytes.subarray(16));
  const epochBytes = take(8);
  const epoch = be(epochBytes);
  const authorContextRoot = toHex(take(32));
  const operationCount = Number(be(take(2)));
  if (operationCount === 0) throw new TypeError("CGRP/v1 empty group");
  const containers: string[] = [];
  for (let ordinal = 0; ordinal < operationCount; ordinal += 1) {
    const tag = byte();
    if (tag === 0) {
      if (byte() > 6) throw new TypeError("CGRP/v1 container kind");
      containers.push(`${groupId}${ordinal.toString(16).padStart(2, "0")}`);
    } else if (tag === 1) {
      const address = byte();
      if (address === 0) containers.push("field");
      else if (address === 1) containers.push(toHex(take(25)));
      else throw new TypeError("CGRP/v1 container address");
      if (byte() !== 0)
        throw new TypeError("durability fixture register value must be canonical null");
    } else {
      throw new TypeError("durability fixture operation tag is outside its strict subset");
    }
  }
  if (cursor !== bytes.length) throw new TypeError("CGRP/v1 trailing bytes");
  return {
    fullHex,
    byteLength: bytes.length,
    groupId,
    actor,
    counter,
    epoch,
    authorContextRoot,
    containers,
  };
}

function validateEnvelope(value: unknown, path: string): void {
  const item = record(value, path);
  exact(item, ["id", "lineage", "fullHex"], path);
  string(item.id, `${path}.id`);
  string(item.lineage, `${path}.lineage`);
  decodeGroup(hex(item.fullHex, `${path}.fullHex`));
}

function validateMember(value: unknown, path: string): void {
  const item = record(value, path);
  exact(item, ["fullHex"], path);
  decodeGroup(hex(item.fullHex, `${path}.fullHex`));
}

function validateFixture(value: unknown): void {
  const root = record(value, "durability");
  exact(
    root,
    [
      "format",
      "status",
      "proof",
      "decisions",
      "fixtureLimits",
      "lineages",
      "orderingCases",
      "transactionCases",
      "outerRetryCases",
      "localTransitionCases",
      "acknowledgementCases",
      "feedFoldCases",
      "representationGcCase",
      "clockPatriciaCase",
      "batchCase",
    ],
    "durability",
  );
  if (root.format !== "convex-crdt-durability/v1") throw new TypeError("durability.format");
  if (root.status !== "normative-reference-contract") throw new TypeError("durability.status");
  if (root.proof !== "independent-models-not-real-convex") throw new TypeError("durability.proof");
  const decisions = record(root.decisions, "durability.decisions");
  exact(
    decisions,
    [
      "hostedGroupBodyTable",
      "hostedPendingGroups",
      "actorRetirement",
      "acknowledgementKeying",
      "missingContext",
    ],
    "durability.decisions",
  );
  if (
    decisions.hostedGroupBodyTable !== false ||
    decisions.hostedPendingGroups !== false ||
    decisions.actorRetirement !== "none-in-v1" ||
    decisions.acknowledgementKeying !== "complete-intent-identity" ||
    decisions.missingContext !== "private-abort-no-writes"
  )
    throw new TypeError("durability decisions changed");
  const limits = record(root.fixtureLimits, "durability.fixtureLimits");
  exact(
    limits,
    ["membersPerBundle", "bodyBytesPerBundle", "distinctContainersPerBundle"],
    "durability.fixtureLimits",
  );
  uint(limits.membersPerBundle, "durability.fixtureLimits.membersPerBundle");
  uint(limits.bodyBytesPerBundle, "durability.fixtureLimits.bodyBytesPerBundle");
  uint(limits.distinctContainersPerBundle, "durability.fixtureLimits.distinctContainersPerBundle");
  for (const [index, raw] of array(root.lineages, "durability.lineages").entries()) {
    const lineage = record(raw, `durability.lineages[${index}]`);
    const kind = oneOf(lineage.kind, ["final", "provisional"], `lineages[${index}].kind`);
    if (kind === "final") {
      exact(lineage, ["label", "kind", "table", "hostedRowId", "field"], `lineages[${index}]`);
      string(lineage.label, "lineage.label");
      string(lineage.table, "lineage.table");
      string(lineage.hostedRowId, "lineage.hostedRowId");
      string(lineage.field, "lineage.field");
    } else {
      exact(lineage, ["label", "kind", "digestHex"], `lineages[${index}]`);
      string(lineage.label, "lineage.label");
      if (hex(lineage.digestHex, "lineage.digestHex").length !== 64)
        throw new TypeError("lineage.digestHex must be 32 bytes");
    }
  }

  for (const [index, raw] of array(root.orderingCases, "durability.orderingCases").entries()) {
    const item = record(raw, `durability.orderingCases[${index}]`);
    exact(
      item,
      ["name", "initialActors", "initialReceipts", "envelopes", "steps"],
      `durability.orderingCases[${index}]`,
    );
    string(item.name, `durability.orderingCases[${index}].name`);
    for (const [actorIndex, actorRaw] of array(item.initialActors, "initialActors").entries()) {
      const actor = record(actorRaw, `initialActors[${actorIndex}]`);
      exact(
        actor,
        ["lineage", "epoch", "actor", "counter", "height"],
        `initialActors[${actorIndex}]`,
      );
      string(actor.lineage, "lineage");
      uint(actor.epoch, "epoch");
      if (hex(actor.actor, "actor").length !== 32) throw new TypeError("actor must be 16 bytes");
      uint(actor.counter, "counter");
      uint(actor.height, "height");
    }
    for (const [receiptIndex, receiptRaw] of array(
      item.initialReceipts,
      "initialReceipts",
    ).entries()) {
      const receipt = record(receiptRaw, `initialReceipts[${receiptIndex}]`);
      exact(
        receipt,
        ["lineage", "epoch", "actors", "provenance"],
        `initialReceipts[${receiptIndex}]`,
      );
      string(receipt.lineage, "lineage");
      uint(receipt.epoch, "epoch");
      for (const [actorIndex, actorRaw] of array(receipt.actors, "actors").entries()) {
        const actor = record(actorRaw, `actors[${actorIndex}]`);
        exact(actor, ["actor", "counter", "height"], `actors[${actorIndex}]`);
        if (hex(actor.actor, "actor").length !== 32) throw new TypeError("actor must be 16 bytes");
        uint(actor.counter, "counter");
        uint(actor.height, "height");
      }
      oneOf(
        receipt.provenance,
        ["canonicalTail", "normalizedFacts", "settlementOnly"],
        "provenance",
      );
    }
    array(item.envelopes, "envelopes").forEach((envelope, envelopeIndex) =>
      validateEnvelope(envelope, `envelopes[${envelopeIndex}]`),
    );
    array(item.steps, "steps").forEach((step, stepIndex) => {
      const path = `steps[${stepIndex}]`;
      const parsed = record(step, path);
      const type = oneOf(
        parsed.type,
        [
          "eligible",
          "submit",
          "offer",
          "installReceipt",
          "installRefusal",
          "schedulerState",
          "hostState",
          "reopen",
        ],
        `${path}.type`,
      );
      if (type === "eligible") {
        exact(parsed, ["type", "expected"], path);
        strings(parsed.expected, `${path}.expected`);
      } else if (type === "submit") {
        exact(parsed, ["type", "envelope", "expected"], path);
        string(parsed.envelope, `${path}.envelope`);
        if (parsed.expected !== "submitted") throw new TypeError(`${path}.expected`);
      } else if (type === "offer") {
        const allowed = new Set(["type", "envelope", "loseResponse", "expected"]);
        for (const key of Object.keys(parsed))
          if (!allowed.has(key)) throw new TypeError(`${path}.${key} is not allowed`);
        string(parsed.envelope, `${path}.envelope`);
        if (parsed.loseResponse !== undefined) bool(parsed.loseResponse, `${path}.loseResponse`);
        oneOf(
          parsed.expected,
          [
            "applied",
            "exactRetry",
            "privateAbortMissingContext",
            "rejectedActorChainFork",
            "rejectedIdentityConflict",
          ],
          `${path}.expected`,
        );
      } else if (type === "installReceipt" || type === "installRefusal") {
        exact(parsed, ["type", "envelope", "expected"], path);
        string(parsed.envelope, `${path}.envelope`);
        if (parsed.expected !== "installed") throw new TypeError(`${path}.expected`);
      } else if (type === "schedulerState") {
        exact(parsed, ["type", "expected"], path);
        const expected = record(parsed.expected, `${path}.expected`);
        exact(expected, ["submitted", "parked", "installed", "blocked"], `${path}.expected`);
        for (const key of ["submitted", "parked", "installed", "blocked"])
          strings(expected[key], `${path}.expected.${key}`);
      } else if (type === "hostState") {
        exact(parsed, ["type", "expected"], path);
        const expected = record(parsed.expected, `${path}.expected`);
        exact(expected, ["settlements", "bodyRows"], `${path}.expected`);
        uint(expected.settlements, `${path}.expected.settlements`);
        if (expected.bodyRows !== 0) throw new TypeError(`${path}.expected.bodyRows`);
      } else {
        exact(parsed, ["type"], path);
      }
    });
  }

  for (const [index, raw] of array(
    root.transactionCases,
    "durability.transactionCases",
  ).entries()) {
    const item = record(raw, `transactionCases[${index}]`);
    exact(
      item,
      ["name", "authenticatedAs", "initial", "bundle", "expected"],
      `transactionCases[${index}]`,
    );
    string(item.name, "name");
    string(item.authenticatedAs, "authenticatedAs");
    const initial = record(item.initial, "initial");
    exact(initial, ["groups", "actors", "aliases", "tombstones"], "initial");
    for (const rawGroup of array(initial.groups, "initial.groups")) {
      const group = record(rawGroup, "initial.group");
      exact(
        group,
        ["lineage", "fullHex", "ownerAuthenticatedAs", "ownerReplayId", "outcome"],
        "initial.group",
      );
      string(group.lineage, "initial.group.lineage");
      decodeGroup(hex(group.fullHex, "initial.group.fullHex"));
      string(group.ownerAuthenticatedAs, "initial.group.ownerAuthenticatedAs");
      string(group.ownerReplayId, "initial.group.ownerReplayId");
      oneOf(group.outcome, ["applied", "rejected"], "initial.group.outcome");
    }
    for (const rawActor of array(initial.actors, "initial.actors")) {
      const actor = record(rawActor, "initial.actor");
      exact(actor, ["lineage", "actor", "authenticatedAs"], "initial.actor");
      string(actor.lineage, "initial.actor.lineage");
      if (hex(actor.actor, "initial.actor.actor").length !== 32)
        throw new TypeError("initial.actor.actor must be 16 bytes");
      string(actor.authenticatedAs, "initial.actor.authenticatedAs");
    }
    for (const rawAlias of array(initial.aliases, "initial.aliases")) {
      const alias = record(rawAlias, "initial.alias");
      exact(alias, ["alias", "finalLineage"], "initial.alias");
      string(alias.alias, "initial.alias.alias");
      string(alias.finalLineage, "initial.alias.finalLineage");
    }
    strings(initial.tombstones, "initial.tombstones");
    const bundle = record(item.bundle, "bundle");
    const required = [
      "id",
      "replayId",
      "lineage",
      "ordinaryWrites",
      "schedules",
      "uploads",
      "members",
      "handler",
    ];
    const allowed = new Set([...required, "insertAlias"]);
    for (const key of Object.keys(bundle))
      if (!allowed.has(key)) throw new TypeError(`bundle.${key} is not allowed`);
    for (const key of required)
      if (!(key in bundle)) throw new TypeError(`bundle.${key} is required`);
    string(bundle.id, "bundle.id");
    string(bundle.replayId, "bundle.replayId");
    string(bundle.lineage, "bundle.lineage");
    uint(bundle.ordinaryWrites, "bundle.ordinaryWrites");
    uint(bundle.schedules, "bundle.schedules");
    uint(bundle.uploads, "bundle.uploads");
    array(bundle.members, "bundle.members").forEach((member, memberIndex) =>
      validateMember(member, `bundle.members[${memberIndex}]`),
    );
    if (bundle.insertAlias !== undefined) {
      const alias = record(bundle.insertAlias, "bundle.insertAlias");
      exact(alias, ["alias", "finalLineage"], "bundle.insertAlias");
      string(alias.alias, "alias");
      string(alias.finalLineage, "finalLineage");
    }
    const handler = record(bundle.handler, "bundle.handler");
    const handlerAllowed = new Set(["kind", "reached", "failing", "raceAtCommit"]);
    for (const key of Object.keys(handler))
      if (!handlerAllowed.has(key)) throw new TypeError(`bundle.handler.${key} is not allowed`);
    oneOf(
      handler.kind,
      ["success", "applicationFailure", "bareError", "privateAbortCaught", "semanticFailure"],
      "handler.kind",
    );
    array(handler.reached, "handler.reached").forEach((entry, entryIndex) =>
      uint(entry, `handler.reached[${entryIndex}]`),
    );
    if (handler.failing !== undefined) uint(handler.failing, "handler.failing");
    if (handler.raceAtCommit !== undefined)
      oneOf(handler.raceAtCommit, ["tombstone", "aliasToOther"], "handler.raceAtCommit");
    if (handler.kind === "semanticFailure" && handler.failing === undefined)
      throw new TypeError("handler.failing is required for semanticFailure");
    const expected = record(item.expected, "expected");
    exact(expected, ["outcome", "metrics", "state"], "expected");
    oneOf(
      expected.outcome,
      [
        "applied",
        "applicationRefused",
        "nonterminalBareError",
        "nonterminalPrivateAbort",
        "rejectedInvalidGroup",
        "rejectedLimitExceeded",
        "rejectedIdentityConflict",
        "rejectedStaleEpochNonpersisted",
      ],
      "expected.outcome",
    );
    const metrics = record(expected.metrics, "expected.metrics");
    exact(metrics, ["members", "bodyBytes", "distinctContainers"], "expected.metrics");
    uint(metrics.members, "expected.metrics.members");
    uint(metrics.bodyBytes, "expected.metrics.bodyBytes");
    uint(metrics.distinctContainers, "expected.metrics.distinctContainers");
    const state = record(expected.state, "expected.state");
    exact(
      state,
      [
        "outerSettlements",
        "groups",
        "actors",
        "aliases",
        "tombstones",
        "ordinaryWrites",
        "schedules",
        "uploads",
        "insertAllocations",
        "resultPublications",
        "bodyRows",
      ],
      "expected.state",
    );
    for (const [key, entry] of Object.entries(state)) {
      const parsed = uint(entry, `expected.state.${key}`);
      if (key === "bodyRows" && parsed !== 0)
        throw new TypeError("expected.state.bodyRows must be zero");
    }
  }

  const validateOuterClaim = (rawClaim: unknown, path: string): void => {
    const claim = record(rawClaim, path);
    exact(claim, ["authenticatedAs", "replayId", "ordinaryWrites", "members"], path);
    string(claim.authenticatedAs, `${path}.authenticatedAs`);
    string(claim.replayId, `${path}.replayId`);
    uint(claim.ordinaryWrites, `${path}.ordinaryWrites`);
    strings(claim.members, `${path}.members`).forEach((member) => decodeGroup(hex(member, path)));
  };
  for (const raw of array(root.outerRetryCases, "outerRetryCases")) {
    const item = record(raw, "outerRetryCase");
    exact(item, ["name", "stored", "attempt", "expected"], "outerRetryCase");
    string(item.name, "outerRetryCase.name");
    validateOuterClaim(item.stored, "outerRetryCase.stored");
    validateOuterClaim(item.attempt, "outerRetryCase.attempt");
    const expected = record(item.expected, "outerRetryCase.expected");
    exact(expected, ["outcome", "effectExecutions"], "outerRetryCase.expected");
    oneOf(
      expected.outcome,
      ["exactRetry", "fingerprintConflict", "ownerConflict"],
      "outerRetryCase.expected.outcome",
    );
    if (expected.effectExecutions !== 0)
      throw new TypeError("outerRetryCase.expected.effectExecutions");
  }

  for (const raw of array(root.localTransitionCases, "localTransitionCases")) {
    const item = record(raw, "localTransitionCase");
    exact(item, ["name", "terminal", "crashAfter", "expected"], "localTransitionCase");
    string(item.name, "name");
    oneOf(item.terminal, ["applied", "refused"], "terminal");
    oneOf(item.crashAfter, ["none", "outcome", "intent", "envelopeRemoval"], "crashAfter");
    const expected = record(item.expected, "expected");
    exact(expected, ["envelope", "outcome", "intent"], "expected");
    bool(expected.envelope, "expected.envelope");
    bool(expected.outcome, "expected.outcome");
    bool(expected.intent, "expected.intent");
  }
  for (const raw of array(root.acknowledgementCases, "acknowledgementCases")) {
    const item = record(raw, "acknowledgementCase");
    exact(
      item,
      ["name", "intent", "host", "callAuthenticatedAs", "response", "retirementCrash", "expected"],
      "acknowledgementCase",
    );
    string(item.name, "name");
    const validateClaim = (rawClaim: unknown, path: string): void => {
      const claim = record(rawClaim, path);
      exact(claim, ["authenticatedAs", "replayId", "fullHex"], path);
      string(claim.authenticatedAs, `${path}.authenticatedAs`);
      string(claim.replayId, `${path}.replayId`);
      decodeGroup(hex(claim.fullHex, `${path}.fullHex`));
    };
    validateClaim(item.intent, "acknowledgementCase.intent");
    if (item.host !== null) validateClaim(item.host, "acknowledgementCase.host");
    if (item.callAuthenticatedAs !== null)
      string(item.callAuthenticatedAs, "acknowledgementCase.callAuthenticatedAs");
    oneOf(item.response, ["valid", "transportFailure", "malformed"], "response");
    bool(item.retirementCrash, "retirementCrash");
    const expected = record(item.expected, "expected");
    exact(expected, ["outcome", "hostSettlement", "localIntent"], "expected");
    oneOf(
      expected.outcome,
      [
        "deleted",
        "absent",
        "fingerprintConflict",
        "ownerConflict",
        "unauthenticated",
        "transportFailure",
        "malformedResponse",
      ],
      "expected.outcome",
    );
    bool(expected.hostSettlement, "expected.hostSettlement");
    bool(expected.localIntent, "expected.localIntent");
  }
  const decimalString = (value: unknown, path: string): string => {
    const parsed = string(value, path);
    if (!/^(0|[1-9][0-9]*)$/.test(parsed)) throw new TypeError(`${path} must be decimal`);
    return parsed;
  };
  const commitTsString = (value: unknown, path: string): string => {
    const parsed = decimalString(value, path);
    const numeric = BigInt(parsed);
    if (numeric === 0n || numeric > 9_223_372_036_854_775_807n)
      throw new TypeError(`${path} must be a positive Convex int64 commitTs`);
    return parsed;
  };
  const validateFoldBase = (value: unknown, path: string): void => {
    const base = record(value, path);
    exact(base, ["id", "throughCommitTs", "entryCount", "rootHashes", "aheadMembers"], path);
    string(base.id, `${path}.id`);
    commitTsString(base.throughCommitTs, `${path}.throughCommitTs`);
    decimalString(base.entryCount, `${path}.entryCount`);
    const roots = strings(base.rootHashes, `${path}.rootHashes`);
    if (roots.length !== 8 || new Set(roots).size !== roots.length)
      throw new TypeError(`${path}.rootHashes must contain eight distinct roots`);
    for (const [index, rootHash] of roots.entries())
      if (hex(rootHash, `${path}.rootHashes[${index}]`).length !== 64)
        throw new TypeError(`${path}.rootHashes[${index}] must be 32 bytes`);
    uint(base.aheadMembers, `${path}.aheadMembers`);
  };
  for (const raw of array(root.feedFoldCases, "feedFoldCases")) {
    const item = record(raw, "feedFoldCase");
    exact(item, ["name", "initial", "attempts", "expectedFinal"], "feedFoldCase");
    string(item.name, "feedFoldCase.name");
    const initial = record(item.initial, "feedFoldCase.initial");
    exact(
      initial,
      ["feed", "checkpoints", "availableRootHashes", "retainedRevisionBaseIds", "settlementIds"],
      "feedFoldCase.initial",
    );
    for (const rawEntry of array(initial.feed, "feedFoldCase.initial.feed")) {
      const entry = record(rawEntry, "feedFoldCase.initial.feed[]");
      exact(entry, ["id", "committedAt", "settlementIds"], "feedFoldCase.initial.feed[]");
      string(entry.id, "feedFoldCase.initial.feed[].id");
      commitTsString(entry.committedAt, "feedFoldCase.initial.feed[].committedAt");
      strings(entry.settlementIds, "feedFoldCase.initial.feed[].settlementIds");
    }
    array(initial.checkpoints, "feedFoldCase.initial.checkpoints").forEach((base, index) =>
      validateFoldBase(base, `feedFoldCase.initial.checkpoints[${index}]`),
    );
    for (const [index, rootHash] of strings(
      initial.availableRootHashes,
      "feedFoldCase.initial.availableRootHashes",
    ).entries())
      if (hex(rootHash, `feedFoldCase.initial.availableRootHashes[${index}]`).length !== 64)
        throw new TypeError("feedFoldCase available root must be 32 bytes");
    strings(initial.retainedRevisionBaseIds, "feedFoldCase.initial.retainedRevisionBaseIds");
    strings(initial.settlementIds, "feedFoldCase.initial.settlementIds");
    for (const rawAttempt of array(item.attempts, "feedFoldCase.attempts")) {
      const attempt = record(rawAttempt, "feedFoldCase.attempt");
      exact(
        attempt,
        ["kind", "fault", "checkpoint", "removalChoice", "removeFeedId", "expected"],
        "feedFoldCase.attempt",
      );
      oneOf(attempt.kind, ["ordinary", "exactRetry"], "feedFoldCase.attempt.kind");
      oneOf(
        attempt.fault,
        ["none", "beforePublication", "afterPublicationResponseLost"],
        "feedFoldCase.attempt.fault",
      );
      validateFoldBase(attempt.checkpoint, "feedFoldCase.attempt.checkpoint");
      if (attempt.removalChoice !== "feedEntry")
        throw new TypeError("feedFoldCase.attempt.removalChoice");
      string(attempt.removeFeedId, "feedFoldCase.attempt.removeFeedId");
      const expected = record(attempt.expected, "feedFoldCase.attempt.expected");
      exact(
        expected,
        ["outcome", "readFeedIds", "removedRecordKinds", "documentsWritten", "documentsDeleted"],
        "feedFoldCase.expected",
      );
      oneOf(
        expected.outcome,
        [
          "committed",
          "crashedBeforePublication",
          "lostResponse",
          "exactRetry",
          "compactionSkipped",
        ],
        "feedFoldCase.expected.outcome",
      );
      strings(expected.readFeedIds, "feedFoldCase.expected.readFeedIds");
      for (const kind of strings(
        expected.removedRecordKinds,
        "feedFoldCase.expected.removedRecordKinds",
      ))
        if (kind !== "feedEntry") throw new TypeError("feedFoldCase removed record kind");
      uint(expected.documentsWritten, "feedFoldCase.expected.documentsWritten");
      uint(expected.documentsDeleted, "feedFoldCase.expected.documentsDeleted");
    }
    const expected = record(item.expectedFinal, "feedFoldCase.expectedFinal");
    exact(
      expected,
      [
        "feedIds",
        "checkpointIds",
        "settlementIds",
        "laggingInstallBaseId",
        "revisionRestoreBaseIds",
      ],
      "feedFoldCase.expectedFinal",
    );
    strings(expected.feedIds, "feedFoldCase.expectedFinal.feedIds");
    strings(expected.checkpointIds, "feedFoldCase.expectedFinal.checkpointIds");
    strings(expected.settlementIds, "feedFoldCase.expectedFinal.settlementIds");
    string(expected.laggingInstallBaseId, "feedFoldCase.expectedFinal.laggingInstallBaseId");
    strings(expected.revisionRestoreBaseIds, "feedFoldCase.expectedFinal.revisionRestoreBaseIds");
  }
  const gc = record(root.representationGcCase, "representationGcCase");
  exact(
    gc,
    [
      "name",
      "lineageKeyHex",
      "ownerEpoch",
      "existingLogicalKeys",
      "firstPushCommitTs",
      "pushes",
      "membersPerPush",
      "logicalKeysPerPush",
      "removalTraversalLimit",
      "crashBeforeTraversalBatch",
      "sameLogicalKeyProbe",
      "pins",
      "expected",
      "mutants",
    ],
    "representationGcCase",
  );
  string(gc.name, "representationGcCase.name");
  if (hex(gc.lineageKeyHex, "representationGcCase.lineageKeyHex").length !== 64)
    throw new TypeError("representationGcCase lineage key must be 32 bytes");
  decimalString(gc.ownerEpoch, "representationGcCase.ownerEpoch");
  uint(gc.existingLogicalKeys, "representationGcCase.existingLogicalKeys");
  commitTsString(gc.firstPushCommitTs, "representationGcCase.firstPushCommitTs");
  uint(gc.pushes, "representationGcCase.pushes");
  uint(gc.membersPerPush, "representationGcCase.membersPerPush");
  uint(gc.logicalKeysPerPush, "representationGcCase.logicalKeysPerPush");
  uint(gc.removalTraversalLimit, "representationGcCase.removalTraversalLimit");
  uint(gc.crashBeforeTraversalBatch, "representationGcCase.crashBeforeTraversalBatch");
  const sameKey = record(gc.sameLogicalKeyProbe, "representationGcCase.sameLogicalKeyProbe");
  exact(
    sameKey,
    ["logicalKeyIndex", "versions", "retainedCuts", "retainedKinds", "removeCutCommitTs"],
    "representationGcCase.sameLogicalKeyProbe",
  );
  uint(sameKey.logicalKeyIndex, "representationGcCase.sameLogicalKeyProbe.logicalKeyIndex");
  for (const [index, rawVersion] of array(
    sameKey.versions,
    "representationGcCase.sameLogicalKeyProbe.versions",
  ).entries()) {
    const version = record(
      rawVersion,
      `representationGcCase.sameLogicalKeyProbe.versions[${index}]`,
    );
    exact(
      version,
      ["fromCommitTs", "throughCommitTs"],
      `representationGcCase.sameLogicalKeyProbe.versions[${index}]`,
    );
    commitTsString(
      version.fromCommitTs,
      `representationGcCase.sameLogicalKeyProbe.versions[${index}].fromCommitTs`,
    );
    if (version.throughCommitTs !== null)
      commitTsString(
        version.throughCommitTs,
        `representationGcCase.sameLogicalKeyProbe.versions[${index}].throughCommitTs`,
      );
  }
  for (const [index, cut] of strings(
    sameKey.retainedCuts,
    "representationGcCase.sameLogicalKeyProbe.retainedCuts",
  ).entries())
    commitTsString(cut, `representationGcCase.sameLogicalKeyProbe.retainedCuts[${index}]`);
  for (const [index, kind] of strings(
    sameKey.retainedKinds,
    "representationGcCase.sameLogicalKeyProbe.retainedKinds",
  ).entries())
    oneOf(
      kind,
      ["revision", "checkpoint"],
      `representationGcCase.sameLogicalKeyProbe.retainedKinds[${index}]`,
    );
  commitTsString(
    sameKey.removeCutCommitTs,
    "representationGcCase.sameLogicalKeyProbe.removeCutCommitTs",
  );
  for (const rawPin of array(gc.pins, "representationGcCase.pins")) {
    const pin = record(rawPin, "representationGcCase.pin");
    exact(pin, ["id", "kind", "cutCommitTs"], "representationGcCase.pin");
    string(pin.id, "representationGcCase.pin.id");
    oneOf(pin.kind, ["revision", "activeOrigin"], "representationGcCase.pin.kind");
    commitTsString(pin.cutCommitTs, "representationGcCase.pin.cutCommitTs");
  }
  const gcExpected = record(gc.expected, "representationGcCase.expected");
  exact(
    gcExpected,
    [
      "committedPushes",
      "coalescedMembers",
      "intermediateMemberVersions",
      "rolledBackAttempts",
      "currentVersions",
      "retainedHistoricalVersions",
      "totalVersions",
      "deletedVersions",
      "maximumCommittedVersions",
      "maximumAffectedKeyReadsPerPush",
      "maximumAffectedKeyDeletesPerPush",
      "maximumNodeWritesPerPush",
      "removalTraversalBatches",
      "maximumRemovalNodeVersionReads",
      "maximumRemovalCurrentVersionReads",
      "maximumRemovalCheckpointPinReads",
      "maximumRemovalRootPinReads",
      "maximumRemovalCursorReads",
      "maximumRemovalDocumentsRead",
      "maximumRemovalDocumentsWritten",
      "maximumRemovalDeletes",
      "removalReopens",
      "maximumRemovalCursorFrames",
      "wideRemovalNodeChildren",
      "deepRemovalCursorAccepted",
      "duplicateNodeRefLogicalKeySafe",
      "sameLogicalKeyHistoricalVersions",
      "sameLogicalKeyVersionReads",
      "singleOwnerRemovalSafe",
      "checkpointVersionSurvivesSingleOwnerRemoval",
      "removalRootPreservedUntilCompletion",
      "removalPostorder",
      "revisionReadableAfterRemoval",
      "removalOwnerPresentAfterCompletion",
      "activeOriginVersionSurvives",
      "pinRaceRetries",
      "pinRaceProtected",
      "sameTransactionPostStatePinUsesReplacement",
      "unresolvedCommitTsReads",
      "sourceBodyReads",
      "sharedHeadWrites",
    ],
    "representationGcCase.expected",
  );
  for (const key of [
    "committedPushes",
    "coalescedMembers",
    "intermediateMemberVersions",
    "rolledBackAttempts",
    "currentVersions",
    "retainedHistoricalVersions",
    "totalVersions",
    "deletedVersions",
    "maximumCommittedVersions",
    "maximumAffectedKeyReadsPerPush",
    "maximumAffectedKeyDeletesPerPush",
    "maximumNodeWritesPerPush",
    "removalTraversalBatches",
    "maximumRemovalNodeVersionReads",
    "maximumRemovalCurrentVersionReads",
    "maximumRemovalCheckpointPinReads",
    "maximumRemovalRootPinReads",
    "maximumRemovalCursorReads",
    "maximumRemovalDocumentsRead",
    "maximumRemovalDocumentsWritten",
    "maximumRemovalDeletes",
    "removalReopens",
    "maximumRemovalCursorFrames",
    "wideRemovalNodeChildren",
    "sameLogicalKeyHistoricalVersions",
    "sameLogicalKeyVersionReads",
    "pinRaceRetries",
    "unresolvedCommitTsReads",
    "sourceBodyReads",
    "sharedHeadWrites",
  ] as const)
    uint(gcExpected[key], `representationGcCase.expected.${key}`);
  for (const key of [
    "revisionReadableAfterRemoval",
    "removalOwnerPresentAfterCompletion",
    "activeOriginVersionSurvives",
    "pinRaceProtected",
    "sameTransactionPostStatePinUsesReplacement",
    "removalRootPreservedUntilCompletion",
    "removalPostorder",
    "deepRemovalCursorAccepted",
    "duplicateNodeRefLogicalKeySafe",
    "singleOwnerRemovalSafe",
    "checkpointVersionSurvivesSingleOwnerRemoval",
  ] as const)
    if (typeof gcExpected[key] !== "boolean")
      throw new TypeError(`representationGcCase.expected.${key}`);
  for (const mutant of strings(gc.mutants, "representationGcCase.mutants"))
    oneOf(
      mutant,
      [
        "ignorePins",
        "noReclamation",
        "sharedRefcount",
        "sourceLookup",
        "partialCrash",
        "compareUnresolvedCommitTs",
        "unboundedPinScan",
        "intermediateMemberVersions",
        "missConcurrentPin",
        "retainOldForPostStatePin",
        "malformedRemovalCursor",
        "preorderDeletesParent",
        "cursorDepthOverflow",
        "byRefRemoval",
        "collapseHistoricalByLogicalKey",
      ],
      "representationGcCase.mutant",
    );

  const patricia = record(root.clockPatriciaCase, "clockPatriciaCase");
  exact(
    patricia,
    ["name", "actorSeedHex", "actorCount", "changedActorsPerReceipt", "expected", "mutants"],
    "clockPatriciaCase",
  );
  string(patricia.name, "clockPatriciaCase.name");
  if (hex(patricia.actorSeedHex, "clockPatriciaCase.actorSeedHex").length !== 64)
    throw new TypeError("clockPatriciaCase seed must be 32 bytes");
  uint(patricia.actorCount, "clockPatriciaCase.actorCount");
  uint(patricia.changedActorsPerReceipt, "clockPatriciaCase.changedActorsPerReceipt");
  const patriciaExpected = record(patricia.expected, "clockPatriciaCase.expected");
  exact(
    patriciaExpected,
    [
      "oneActorPhysicalNodes",
      "actorCount",
      "physicalNodes",
      "maximumPhysicalPath",
      "changedActors",
      "receiptPhysicalReads",
      "receiptPhysicalWrites",
      "receiptSemanticHashWorkUpperBound",
      "semanticRootHash",
      "reorderedSemanticRootHash",
    ],
    "clockPatriciaCase.expected",
  );
  for (const key of [
    "oneActorPhysicalNodes",
    "actorCount",
    "physicalNodes",
    "maximumPhysicalPath",
    "changedActors",
    "receiptPhysicalReads",
    "receiptPhysicalWrites",
    "receiptSemanticHashWorkUpperBound",
  ] as const)
    uint(patriciaExpected[key], `clockPatriciaCase.expected.${key}`);
  for (const key of ["semanticRootHash", "reorderedSemanticRootHash"] as const)
    if (hex(patriciaExpected[key], `clockPatriciaCase.expected.${key}`).length !== 64)
      throw new TypeError("clockPatriciaCase semantic root must be 32 bytes");
  for (const mutant of strings(patricia.mutants, "clockPatriciaCase.mutants"))
    oneOf(
      mutant,
      ["fakeSummary", "corruptNode", "corruptDeepNode", "full129Rows"],
      "clockPatriciaCase.mutant",
    );
  const batch = record(root.batchCase, "batchCase");
  exact(batch, ["name", "intents", "responses", "expectedRemaining"], "batchCase");
  string(batch.name, "batchCase.name");
  strings(batch.intents, "batchCase.intents");
  strings(batch.expectedRemaining, "batchCase.expectedRemaining");
  for (const rawResponse of array(batch.responses, "batchCase.responses")) {
    const response = record(rawResponse, "batchCase.response");
    exact(response, ["intent", "outcome"], "batchCase.response");
    string(response.intent, "batchCase.response.intent");
    oneOf(
      response.outcome,
      ["deleted", "absent", "fingerprintConflict", "ownerConflict"],
      "batchCase.response.outcome",
    );
  }
}

export function parseDurabilityFixture(value: unknown): DurabilityFixture {
  validateFixture(value);
  return structuredClone(value) as DurabilityFixture;
}

const actorKey = (lineage: string, actor: string): string => JSON.stringify([lineage, actor]);
const groupKey = (lineage: string, group: string): string => JSON.stringify([lineage, group]);
const u16 = (value: number): Buffer => {
  const bytes = Buffer.alloc(2);
  bytes.writeUInt16BE(value);
  return bytes;
};
const u32 = (value: number): Buffer => {
  const bytes = Buffer.alloc(4);
  bytes.writeUInt32BE(value);
  return bytes;
};
const u64 = (value: bigint): Buffer => {
  const bytes = Buffer.alloc(8);
  bytes.writeBigUInt64BE(value);
  return bytes;
};
const hashBytes = (...parts: Array<string | Uint8Array>): Buffer => {
  const digest = createHash("sha256");
  for (const part of parts) digest.update(part);
  return digest.digest();
};
const hash = (...parts: Array<string | Uint8Array>): string => {
  return hashBytes(...parts).toString("hex");
};
const identityKey = (authenticatedAs: string): string => {
  const token = Buffer.from(authenticatedAs);
  return hash("convex-crdt/authenticated-identity/v1\0", u32(token.length), token);
};
const owner = (authenticatedAs: string, replayId: string): string => {
  const replay = Buffer.from(replayId);
  return hash(
    "convex-crdt/outer-owner/v1\0",
    Buffer.from(identityKey(authenticatedAs), "hex"),
    u32(replay.length),
    replay,
  );
};
const fingerprint = (fullHex: string): string => {
  const bytes = Buffer.from(fullHex, "hex");
  return `${bytes.length}:${hash("convex-crdt/group-fingerprint/v1\0", u32(bytes.length), bytes)}`;
};

type ContextState = Map<string, { counter: bigint; height: bigint }>;

const contextStorageKey = (lineage: string, epoch: bigint, root: string): string =>
  JSON.stringify([lineage, epoch.toString(), root]);

function fieldLineageKey(lineages: readonly Lineage[], label: string): Buffer {
  const lineage = lineages.find((candidate) => candidate.label === label);
  if (!lineage) throw new Error(`unknown fixture lineage ${label}`);
  let kind: number;
  let body: Buffer;
  if (lineage.kind === "provisional") {
    kind = 1;
    body = Buffer.from(lineage.digestHex, "hex");
  } else {
    kind = 0;
    body = Buffer.concat(
      [lineage.table, lineage.hostedRowId, lineage.field].map((part) =>
        Buffer.concat([u32(Buffer.byteLength(part)), Buffer.from(part)]),
      ),
    );
  }
  return hashBytes(
    "convex-crdt/field-lineage-key/v1\0",
    Uint8Array.of(kind),
    u32(body.length),
    body,
  );
}

function contextRoot(
  lineages: readonly Lineage[],
  lineage: string,
  epoch: bigint,
  context: ContextState,
): string {
  const entries = [...context.entries()]
    .map(([actor, value]) => ({ actor: Buffer.from(actor, "hex"), ...value }))
    .sort((left, right) => left.actor.compare(right.actor));
  const bit = (actor: Uint8Array, depth: number): number =>
    (actor[Math.floor(depth / 8)]! >> (7 - (depth % 8))) & 1;
  const trie = (
    members: typeof entries,
    depth: number,
  ): { digest: Buffer; maximumHeight: bigint } => {
    if (members.length === 0) {
      return { digest: hashBytes(Uint8Array.of(2, depth)), maximumHeight: 0n };
    }
    if (depth === 128) {
      if (members.length !== 1) throw new Error("duplicate context actor");
      const member = members[0]!;
      return {
        digest: hashBytes(Uint8Array.of(0), member.actor, u64(member.counter), u64(member.height)),
        maximumHeight: member.height,
      };
    }
    let split = 0;
    while (split < members.length && bit(members[split]!.actor, depth) === 0) split += 1;
    const left = trie(members.slice(0, split), depth + 1);
    const right = trie(members.slice(split), depth + 1);
    const maximumHeight =
      left.maximumHeight > right.maximumHeight ? left.maximumHeight : right.maximumHeight;
    return {
      digest: hashBytes(Uint8Array.of(1, depth), left.digest, right.digest, u64(maximumHeight)),
      maximumHeight,
    };
  };
  const clock = trie(entries, 0);
  return hash(
    Uint8Array.of(3),
    "convex-crdt-context/v1",
    fieldLineageKey(lineages, lineage),
    u64(epoch),
    clock.digest,
    u64(clock.maximumHeight),
  );
}

function fixtureContext(actors: ContextActor[]): ContextState {
  return new Map(
    actors.map((actor) => [
      actor.actor,
      { counter: BigInt(actor.counter), height: BigInt(actor.height) },
    ]),
  );
}

function advanceContext(context: ContextState, group: DecodedGroup): ContextState {
  const advanced = new Map(context);
  const maximumHeight = [...context.values()].reduce(
    (maximum, entry) => (entry.height > maximum ? entry.height : maximum),
    0n,
  );
  advanced.set(group.actor, { counter: group.counter, height: maximumHeight + 1n });
  return advanced;
}

export class OrderingSubject {
  readonly #case: OrderingCase;
  readonly #lineages: readonly Lineage[];
  readonly #localContexts = new Map<string, ContextState>();
  readonly #hostContexts = new Map<string, ContextState>();
  readonly #localCounters = new Map<string, bigint>();
  readonly #hostCounters = new Map<string, bigint>();
  readonly #hostSettlements = new Map<
    string,
    { fingerprint: string; outcome: string; result?: ContextState }
  >();
  readonly #installed = new Set<string>();
  readonly #submitted = new Set<string>();
  readonly #parked = new Set<string>();
  readonly #blocked = new Set<string>();
  readonly #producerByContext = new Map<string, string>();

  constructor(testCase: OrderingCase, lineages: readonly Lineage[]) {
    this.#case = structuredClone(testCase);
    this.#lineages = structuredClone(lineages);
    const current = new Map<string, ContextActor[]>();
    for (const actor of testCase.initialActors) {
      this.#localCounters.set(actorKey(actor.lineage, actor.actor), BigInt(actor.counter));
      this.#hostCounters.set(actorKey(actor.lineage, actor.actor), BigInt(actor.counter));
      const key = JSON.stringify([actor.lineage, actor.epoch]);
      const actors = current.get(key) ?? [];
      actors.push(actor);
      current.set(key, actors);
    }
    for (const [key, actors] of current) {
      const [lineage, epoch] = JSON.parse(key) as [string, number];
      this.#register(lineage, BigInt(epoch), fixtureContext(actors), true, true);
    }
    for (const receipt of testCase.initialReceipts) {
      if (receipt.provenance === "settlementOnly") continue;
      this.#register(
        receipt.lineage,
        BigInt(receipt.epoch),
        fixtureContext(receipt.actors),
        true,
        true,
      );
    }
    const unresolved = new Set(testCase.envelopes.map((envelope) => envelope.id));
    for (;;) {
      let progressed = false;
      for (const id of unresolved) {
        const envelope = this.envelope(id);
        const group = decodeGroup(envelope.fullHex);
        const context = this.#localContexts.get(
          contextStorageKey(envelope.lineage, group.epoch, group.authorContextRoot),
        );
        if (!context) continue;
        const result = advanceContext(context, group);
        const root = this.#register(envelope.lineage, group.epoch, result, true, false);
        const key = contextStorageKey(envelope.lineage, group.epoch, root);
        const existing = this.#producerByContext.get(key);
        if (existing && existing !== id) throw new Error("ambiguous local context producer");
        this.#producerByContext.set(key, id);
        unresolved.delete(id);
        progressed = true;
      }
      if (!progressed) break;
    }
  }

  #register(
    lineage: string,
    epoch: bigint,
    context: ContextState,
    local: boolean,
    host: boolean,
  ): string {
    const root = contextRoot(this.#lineages, lineage, epoch, context);
    const key = contextStorageKey(lineage, epoch, root);
    if (local) this.#localContexts.set(key, context);
    if (host) this.#hostContexts.set(key, context);
    return root;
  }

  reopen(): OrderingSubject {
    const result = new OrderingSubject(this.#case, this.#lineages);
    result.#localContexts.clear();
    for (const [key, value] of this.#localContexts) result.#localContexts.set(key, value);
    result.#hostContexts.clear();
    for (const [key, value] of this.#hostContexts) result.#hostContexts.set(key, value);
    result.#localCounters.clear();
    for (const [key, value] of this.#localCounters) result.#localCounters.set(key, value);
    result.#hostCounters.clear();
    for (const [key, value] of this.#hostCounters) result.#hostCounters.set(key, value);
    for (const [key, value] of this.#hostSettlements) result.#hostSettlements.set(key, value);
    for (const value of this.#installed) result.#installed.add(value);
    for (const value of this.#submitted) result.#submitted.add(value);
    for (const value of this.#parked) result.#parked.add(value);
    for (const value of this.#blocked) result.#blocked.add(value);
    result.#producerByContext.clear();
    for (const [key, value] of this.#producerByContext) result.#producerByContext.set(key, value);
    return result;
  }

  envelope(id: string): Envelope {
    const result = this.#case.envelopes.find((item) => item.id === id);
    if (!result) throw new Error(`unknown envelope ${id}`);
    return result;
  }

  eligible(): string[] {
    return this.#case.envelopes
      .filter((item) => {
        const group = decodeGroup(item.fullHex);
        const context = this.#localContexts.get(
          contextStorageKey(item.lineage, group.epoch, group.authorContextRoot),
        );
        const authorThrough = context?.get(group.actor)?.counter;
        const localThrough = this.#localCounters.get(actorKey(item.lineage, group.actor));
        const producer = this.#producerByContext.get(
          contextStorageKey(item.lineage, group.epoch, group.authorContextRoot),
        );
        return (
          !this.#installed.has(item.id) &&
          !this.#submitted.has(item.id) &&
          !this.#parked.has(item.id) &&
          !this.#blocked.has(item.id) &&
          context !== undefined &&
          (producer === undefined
            ? authorThrough === localThrough
            : this.#submitted.has(producer) || this.#installed.has(producer))
        );
      })
      .map((item) => item.id);
  }

  submit(id: string): string {
    if (!this.eligible().includes(id)) throw new Error(`envelope ${id} is not pipeline-eligible`);
    this.#submitted.add(id);
    return "submitted";
  }

  offer(id: string, loseResponse = false): string {
    const envelope = this.envelope(id);
    const group = decodeGroup(envelope.fullHex);
    const prior = this.#hostSettlements.get(id);
    if (prior)
      return prior.fingerprint === fingerprint(envelope.fullHex)
        ? "exactRetry"
        : "rejectedIdentityConflict";
    const context = this.#hostContexts.get(
      contextStorageKey(envelope.lineage, group.epoch, group.authorContextRoot),
    );
    if (!context) {
      if (this.#submitted.delete(id)) this.#parked.add(id);
      return "privateAbortMissingContext";
    }
    const key = actorKey(envelope.lineage, group.actor);
    const authorThrough = context.get(group.actor)?.counter;
    const hostThrough = this.#hostCounters.get(key);
    if (authorThrough !== hostThrough) {
      if (
        authorThrough !== undefined &&
        (hostThrough === undefined || authorThrough > hostThrough)
      ) {
        if (this.#submitted.delete(id)) this.#parked.add(id);
        return "privateAbortMissingContext";
      }
      return this.#settle(id, envelope, "rejectedActorChainFork");
    }
    if (hostThrough !== undefined && group.counter <= hostThrough)
      return this.#settle(id, envelope, "rejectedActorChainFork");
    const result = advanceContext(context, group);
    this.#register(envelope.lineage, group.epoch, result, false, true);
    this.#hostCounters.set(key, group.counter);
    const outcome = this.#settle(id, envelope, "applied", result);
    if (!loseResponse) this.#releaseParked(id);
    return outcome;
  }

  #releaseParked(producer: string): void {
    for (const id of this.#parked) {
      const envelope = this.envelope(id);
      const group = decodeGroup(envelope.fullHex);
      const required = this.#producerByContext.get(
        contextStorageKey(envelope.lineage, group.epoch, group.authorContextRoot),
      );
      if (required === producer) this.#parked.delete(id);
    }
  }

  #settle(id: string, envelope: Envelope, outcome: string, result?: ContextState): string {
    this.#hostSettlements.set(id, { fingerprint: fingerprint(envelope.fullHex), outcome, result });
    return outcome;
  }

  installReceipt(id: string): string {
    const envelope = this.envelope(id);
    const group = decodeGroup(envelope.fullHex);
    const settlement = this.#hostSettlements.get(id);
    if (!settlement || settlement.outcome !== "applied" || !settlement.result)
      throw new Error(`no applied settlement for ${id}`);
    this.#register(envelope.lineage, group.epoch, settlement.result, true, false);
    this.#localCounters.set(actorKey(envelope.lineage, group.actor), group.counter);
    this.#submitted.delete(id);
    this.#installed.add(id);
    this.#releaseParked(id);
    return "installed";
  }

  installRefusal(id: string): string {
    const envelope = this.envelope(id);
    this.#settle(id, envelope, "rejectedInvalidGroup");
    this.#submitted.delete(id);
    this.#installed.add(id);
    for (const candidate of this.#case.envelopes) {
      const group = decodeGroup(candidate.fullHex);
      const producer = this.#producerByContext.get(
        contextStorageKey(candidate.lineage, group.epoch, group.authorContextRoot),
      );
      if (producer !== id) continue;
      this.#submitted.delete(candidate.id);
      this.#parked.delete(candidate.id);
      this.#blocked.add(candidate.id);
    }
    return "installed";
  }

  schedulerState(): {
    submitted: string[];
    parked: string[];
    installed: string[];
    blocked: string[];
  } {
    const sorted = (values: Set<string>): string[] =>
      [...values].sort((left, right) => Buffer.compare(Buffer.from(left), Buffer.from(right)));
    return {
      submitted: sorted(this.#submitted),
      parked: sorted(this.#parked),
      installed: sorted(this.#installed),
      blocked: sorted(this.#blocked),
    };
  }

  hostState(): { settlements: number; bodyRows: 0 } {
    return { settlements: this.#hostSettlements.size, bodyRows: 0 };
  }
}

export function deriveMetrics(bundle: Bundle, lineages: readonly Lineage[]): Metrics {
  const containers = new Set<string>();
  let bodyBytes = 0;
  for (const member of bundle.members) {
    const group = decodeGroup(member.fullHex);
    bodyBytes += group.byteLength;
    for (const container of group.containers)
      containers.add(
        JSON.stringify([
          fieldLineageKey(lineages, bundle.lineage).toString("hex"),
          group.epoch.toString(),
          container,
        ]),
      );
  }
  return { members: bundle.members.length, bodyBytes, distinctContainers: containers.size };
}

export function executeTransaction(
  testCase: TransactionCase,
  limits: DurabilityFixture["fixtureLimits"],
  lineages: readonly Lineage[],
): { outcome: string; metrics: Metrics; state: State } {
  const bundle = testCase.bundle;
  const metrics = deriveMetrics(bundle, lineages);
  const state: State = {
    outerSettlements: 0,
    groups: testCase.initial.groups.length,
    actors: testCase.initial.actors.length,
    aliases: testCase.initial.aliases.length,
    tombstones: testCase.initial.tombstones.length,
    ordinaryWrites: 0,
    schedules: 0,
    uploads: 0,
    insertAllocations: 0,
    resultPublications: 0,
    bodyRows: 0,
  };
  const overLimit =
    metrics.members > limits.membersPerBundle ||
    metrics.bodyBytes > limits.bodyBytesPerBundle ||
    metrics.distinctContainers > limits.distinctContainersPerBundle;
  if (overLimit) {
    state.outerSettlements += 1;
    return { outcome: "rejectedLimitExceeded", metrics, state };
  }
  if (testCase.initial.tombstones.includes(bundle.lineage))
    return { outcome: "rejectedStaleEpochNonpersisted", metrics, state };
  const alias = bundle.insertAlias;
  if (alias) {
    const established = testCase.initial.aliases.find((item) => item.alias === alias.alias);
    if (established && established.finalLineage !== alias.finalLineage) {
      state.outerSettlements += 1;
      return { outcome: "rejectedIdentityConflict", metrics, state };
    }
  }
  for (const member of bundle.members) {
    const decoded = decodeGroup(member.fullHex);
    const bound = testCase.initial.actors.find(
      (item) => item.lineage === bundle.lineage && item.actor === decoded.actor,
    );
    if (bound && bound.authenticatedAs !== testCase.authenticatedAs) {
      state.outerSettlements += 1;
      return { outcome: "rejectedIdentityConflict", metrics, state };
    }
    const existing = testCase.initial.groups.find(
      (item) =>
        item.lineage === bundle.lineage && decodeGroup(item.fullHex).groupId === decoded.groupId,
    );
    if (
      existing &&
      (existing.fullHex !== member.fullHex ||
        owner(existing.ownerAuthenticatedAs, existing.ownerReplayId) !==
          owner(testCase.authenticatedAs, bundle.replayId))
    ) {
      state.outerSettlements += 1;
      return { outcome: "rejectedIdentityConflict", metrics, state };
    }
  }
  if (bundle.handler.kind === "bareError")
    return { outcome: "nonterminalBareError", metrics, state };
  if (bundle.handler.kind === "privateAbortCaught")
    return { outcome: "nonterminalPrivateAbort", metrics, state };
  if (bundle.handler.kind === "applicationFailure") {
    state.outerSettlements += 1;
    return { outcome: "applicationRefused", metrics, state };
  }
  const expectedReached =
    bundle.handler.kind === "semanticFailure"
      ? Array.from({ length: (bundle.handler.failing ?? -1) + 1 }, (_, index) => index)
      : bundle.members.map((_, index) => index);
  if (JSON.stringify(bundle.handler.reached) !== JSON.stringify(expectedReached)) {
    state.outerSettlements += 1;
    return { outcome: "applicationRefused", metrics, state };
  }
  const decodedMembers = bundle.members.map((member) => decodeGroup(member.fullHex));
  const knownContexts = new Map<string, ContextState>();
  const register = (lineage: string, epoch: bigint, context: ContextState): void => {
    knownContexts.set(
      contextStorageKey(lineage, epoch, contextRoot(lineages, lineage, epoch, context)),
      context,
    );
  };
  for (const group of [
    ...testCase.initial.groups.map((row) => decodeGroup(row.fullHex)),
    ...decodedMembers,
  ])
    register(bundle.lineage, group.epoch, new Map());
  for (const row of testCase.initial.groups) {
    if (row.lineage !== bundle.lineage || row.outcome !== "applied") continue;
    const group = decodeGroup(row.fullHex);
    const context = knownContexts.get(
      contextStorageKey(row.lineage, group.epoch, group.authorContextRoot),
    );
    if (context) register(row.lineage, group.epoch, advanceContext(context, group));
  }
  for (const [index, group] of decodedMembers.entries()) {
    const exactExisting = testCase.initial.groups.some(
      (row) => row.lineage === bundle.lineage && row.fullHex === bundle.members[index]!.fullHex,
    );
    if (exactExisting) continue;
    const context = knownContexts.get(
      contextStorageKey(bundle.lineage, group.epoch, group.authorContextRoot),
    );
    if (!context) return { outcome: "nonterminalPrivateAbort", metrics, state };
    register(bundle.lineage, group.epoch, advanceContext(context, group));
  }
  if (bundle.handler.raceAtCommit === "tombstone") {
    state.tombstones += 1;
    return { outcome: "rejectedStaleEpochNonpersisted", metrics, state };
  }
  if (bundle.handler.raceAtCommit === "aliasToOther") {
    state.aliases += 1;
    state.outerSettlements += 1;
    return { outcome: "rejectedIdentityConflict", metrics, state };
  }
  const reached = new Set(bundle.handler.reached);
  if (bundle.handler.kind === "semanticFailure") {
    state.outerSettlements += 1;
    const admitted = bundle.members.filter((_, index) => reached.has(index));
    state.groups += admitted.filter((member) => {
      const id = decodeGroup(member.fullHex).groupId;
      return !testCase.initial.groups.some(
        (row) => row.lineage === bundle.lineage && decodeGroup(row.fullHex).groupId === id,
      );
    }).length;
    const actors = new Set(
      testCase.initial.actors.map((item) => actorKey(item.lineage, item.actor)),
    );
    for (const member of admitted)
      actors.add(actorKey(bundle.lineage, decodeGroup(member.fullHex).actor));
    state.actors = actors.size;
    return { outcome: "rejectedInvalidGroup", metrics, state };
  }
  state.outerSettlements += 1;
  const groupKeys = new Set(
    testCase.initial.groups.map((item) =>
      groupKey(item.lineage, decodeGroup(item.fullHex).groupId),
    ),
  );
  const actors = new Set(testCase.initial.actors.map((item) => actorKey(item.lineage, item.actor)));
  for (const member of bundle.members) {
    const decoded = decodeGroup(member.fullHex);
    groupKeys.add(groupKey(bundle.lineage, decoded.groupId));
    actors.add(actorKey(bundle.lineage, decoded.actor));
  }
  state.groups = groupKeys.size;
  state.actors = actors.size;
  if (alias && !testCase.initial.aliases.some((item) => item.alias === alias.alias))
    state.aliases += 1;
  state.ordinaryWrites = bundle.ordinaryWrites;
  state.schedules = bundle.schedules;
  state.uploads = bundle.uploads;
  state.insertAllocations = alias === undefined ? 0 : 1;
  state.resultPublications = 1;
  return { outcome: "applied", metrics, state };
}

export function executeLocalTransition(
  testCase: DurabilityFixture["localTransitionCases"][number],
): { envelope: boolean; outcome: boolean; intent: boolean } {
  if (testCase.crashAfter !== "none") return { envelope: true, outcome: false, intent: false };
  return { envelope: false, outcome: true, intent: true };
}

export function executeFeedFold(testCase: FeedFoldCase): {
  attempts: Array<{
    outcome: string;
    readFeedIds: string[];
    removedRecordKinds: Array<"feedEntry">;
    documentsWritten: number;
    documentsDeleted: number;
  }>;
  final: FeedFoldCase["expectedFinal"];
} {
  const feed = new Map(testCase.initial.feed.map((entry) => [entry.id, structuredClone(entry)]));
  const checkpoints = new Map(
    testCase.initial.checkpoints.map((checkpoint) => [checkpoint.id, structuredClone(checkpoint)]),
  );
  const roots = new Set(testCase.initial.availableRootHashes);
  const settlements = new Set(testCase.initial.settlementIds);
  const revisionBases = [...testCase.initial.retainedRevisionBaseIds];
  const isResolved = (base: FoldBase): boolean =>
    base.aheadMembers === 0 && base.rootHashes.every((rootHash) => roots.has(rootHash));
  for (const baseId of revisionBases) {
    const base = checkpoints.get(baseId);
    if (!base || !isResolved(base)) throw new Error("retained revision base is not self-contained");
  }
  const attempts: Array<{
    outcome: string;
    readFeedIds: string[];
    removedRecordKinds: Array<"feedEntry">;
    documentsWritten: number;
    documentsDeleted: number;
  }> = testCase.attempts.map((attempt) => {
    if (attempt.kind === "exactRetry") {
      const published = checkpoints.get(attempt.checkpoint.id);
      if (
        !published ||
        feed.has(attempt.removeFeedId) ||
        JSON.stringify(published) !== JSON.stringify(attempt.checkpoint)
      )
        throw new Error("feed-fold exact retry does not match committed publication");
      return {
        outcome: "exactRetry",
        readFeedIds: [],
        removedRecordKinds: [],
        documentsWritten: 0,
        documentsDeleted: 0,
      };
    }
    const candidate = feed.get(attempt.removeFeedId);
    const deletionSafe =
      isResolved(attempt.checkpoint) &&
      candidate !== undefined &&
      BigInt(candidate.committedAt) <= BigInt(attempt.checkpoint.throughCommitTs) &&
      candidate.settlementIds.every((settlementId) => settlements.has(settlementId));
    if (!deletionSafe)
      return {
        outcome: "compactionSkipped",
        readFeedIds: [attempt.removeFeedId],
        removedRecordKinds: [],
        documentsWritten: 0,
        documentsDeleted: 0,
      };
    if (attempt.fault === "beforePublication")
      return {
        outcome: "crashedBeforePublication",
        readFeedIds: [attempt.removeFeedId],
        removedRecordKinds: [],
        documentsWritten: 0,
        documentsDeleted: 0,
      };
    const documentsWritten = checkpoints.has(attempt.checkpoint.id) ? 0 : 1;
    checkpoints.set(attempt.checkpoint.id, structuredClone(attempt.checkpoint));
    feed.delete(attempt.removeFeedId);
    return {
      outcome: attempt.fault === "afterPublicationResponseLost" ? "lostResponse" : "committed",
      readFeedIds: [attempt.removeFeedId],
      removedRecordKinds: ["feedEntry"],
      documentsWritten,
      documentsDeleted: 1,
    };
  });
  const orderedCheckpoints = [...checkpoints.values()].sort((left, right) => {
    const through = BigInt(left.throughCommitTs) - BigInt(right.throughCommitTs);
    return through < 0n
      ? -1
      : through > 0n
        ? 1
        : Buffer.compare(Buffer.from(left.id), Buffer.from(right.id));
  });
  const lagging = orderedCheckpoints.at(-1);
  if (!lagging || !isResolved(lagging))
    throw new Error("lagging replica has no self-contained base");
  for (const base of checkpoints.values())
    if (!isResolved(base)) throw new Error("checkpoint root is unresolved");
  return {
    attempts,
    final: {
      feedIds: [...feed.keys()],
      checkpointIds: [...checkpoints.keys()],
      settlementIds: [...settlements],
      laggingInstallBaseId: lagging.id,
      revisionRestoreBaseIds: revisionBases,
    },
  };
}

type VersionRow = {
  logicalKeyHex: string;
  fromCommitTs: bigint;
  throughCommitTs: bigint | null;
};

type RemovalFrame = { nodeIndex: number; logicalNodeKey: string; nextChild: number };

const MAXIMUM_REMOVAL_CURSOR_FRAMES = 528;

function advanceRemovalCursor(
  children: readonly (readonly number[])[],
  keys: readonly string[],
  stack: RemovalFrame[],
  limit: number,
  rejectAsPreorder = false,
): { visited: number[]; maximumFrames: number } {
  const visited: number[] = [];
  let maximumFrames = stack.length;
  while (stack.length > 0 && visited.length < limit) {
    const frame = stack.at(-1)!;
    const nodeChildren = children[frame.nodeIndex]!;
    if (
      frame.logicalNodeKey !== keys[frame.nodeIndex] ||
      frame.nextChild > 65_535 ||
      frame.nextChild > nodeChildren.length
    )
      throw new TypeError("malformed canonical postorder cursor");
    if (rejectAsPreorder && frame.nextChild === 0 && nodeChildren.length > 0)
      throw new TypeError("removal traversal deleted parent before children");
    if (frame.nextChild < nodeChildren.length) {
      const childIndex = nodeChildren[frame.nextChild]!;
      frame.nextChild += 1;
      stack.push({ nodeIndex: childIndex, logicalNodeKey: keys[childIndex]!, nextChild: 0 });
      maximumFrames = Math.max(maximumFrames, stack.length);
      if (stack.length > MAXIMUM_REMOVAL_CURSOR_FRAMES)
        throw new TypeError("removal cursor exceeds 528 frames");
      continue;
    }
    stack.pop();
    visited.push(frame.nodeIndex);
  }
  return { visited, maximumFrames };
}

export function deriveRepresentationGc(
  testCase: RepresentationGcCase,
  mutant?: RepresentationGcCase["mutants"][number],
): RepresentationGcCase["expected"] {
  const firstPushCommitTs = BigInt(testCase.firstPushCommitTs);
  const lineageKey = Buffer.from(testCase.lineageKeyHex, "hex");
  const keys: string[] = [
    hashBytes(
      Buffer.from("convex-crdt/logical-node-root/v1\0"),
      Uint8Array.of(0),
      lineageKey,
      Uint8Array.of(1),
    ).toString("hex"),
  ];
  for (let index = 1; index < testCase.existingLogicalKeys; index += 1) {
    const parentIndex = index <= 128 ? 0 : 1 + Math.floor((index - 129) / 2);
    const parent = Buffer.from(keys[parentIndex]!, "hex");
    const selector = Buffer.concat([u16(4), u32(index)]);
    keys.push(
      hashBytes(
        Buffer.from("convex-crdt/logical-node-child/v1\0"),
        parent,
        Uint8Array.of(2),
        u16(selector.length),
        selector,
      ).toString("hex"),
    );
  }
  const current = new Map<string, VersionRow>(
    keys.map((logicalKeyHex) => [
      logicalKeyHex,
      { logicalKeyHex, fromCommitTs: 1n, throughCommitTs: null },
    ]),
  );
  const retained: VersionRow[] = [];
  let deletedVersions = 0;
  let maximumCommittedVersions = 0;
  let maximumAffectedKeyReadsPerPush = 0;
  let maximumAffectedKeyDeletesPerPush = 0;
  let maximumNodeWritesPerPush = 0;
  let intermediateMemberVersions = 0;
  let rolledBackAttempts = 0;
  let pinRaceRetries = 0;
  let preFinalStateIdentity = "";
  let postFinalStateIdentity = "";
  const stateIdentity = () =>
    hashBytes(
      Buffer.from("convex-crdt/gc-state-identity/v1\0"),
      ...[...current.entries()]
        .sort(([left], [right]) =>
          Buffer.compare(Buffer.from(left, "hex"), Buffer.from(right, "hex")),
        )
        .flatMap(([key, row]) => [Buffer.from(key, "hex"), u64(row.fromCommitTs)]),
    ).toString("hex");
  const revisionPin = testCase.pins.find(({ kind }) => kind === "revision")!;
  const activeOriginPin = testCase.pins.find(({ kind }) => kind === "activeOrigin")!;
  const revisionCut = BigInt(revisionPin.cutCommitTs);
  const activeOriginCut = BigInt(activeOriginPin.cutCommitTs);
  if (
    revisionCut !== firstPushCommitTs + BigInt(testCase.pushes - 2) ||
    activeOriginCut !== firstPushCommitTs + BigInt(testCase.pushes - 1)
  )
    throw new TypeError("retention pins must name transaction-boundary prefixes");
  const pinProtects = (
    row: VersionRow,
    through: bigint,
    includeRevision: boolean,
    includeActiveOrigin: boolean,
  ): boolean => {
    if (mutant === "ignorePins") return false;
    return (
      (includeRevision && row.fromCommitTs <= revisionCut && revisionCut < through) ||
      (includeActiveOrigin && row.fromCommitTs <= activeOriginCut && activeOriginCut < through)
    );
  };
  for (let push = 0; push < testCase.pushes; push += 1) {
    const committedAt = firstPushCommitTs + BigInt(push);
    const offset = push * testCase.logicalKeysPerPush;
    const affected = keys.slice(offset, offset + testCase.logicalKeysPerPush);
    if (affected.length !== testCase.logicalKeysPerPush)
      throw new TypeError("affected-key workload exceeds existing keys");
    const concurrentRevision = push === testCase.pushes - 1;
    if (concurrentRevision) preFinalStateIdentity = stateIdentity();
    if (concurrentRevision && mutant !== "missConcurrentPin") pinRaceRetries += 1;
    let reads = 0;
    let deletes = 0;
    let writes = 0;
    for (const logicalKeyHex of affected) {
      const prior = current.get(logicalKeyHex)!;
      reads += mutant === "unboundedPinScan" ? 1 + testCase.pins.length : 2;
      const protectOld = pinProtects(
        prior,
        committedAt,
        concurrentRevision && mutant !== "missConcurrentPin",
        mutant === "retainOldForPostStatePin" && committedAt === activeOriginCut,
      );
      if (mutant === "noReclamation" || protectOld) {
        prior.throughCommitTs = committedAt;
        retained.push(prior);
      } else {
        deletedVersions += 1;
        deletes += 1;
      }
      current.set(logicalKeyHex, {
        logicalKeyHex,
        fromCommitTs: committedAt,
        throughCommitTs: null,
      });
      writes += 2;
    }
    if (mutant === "intermediateMemberVersions") {
      intermediateMemberVersions += affected.length * (testCase.membersPerPush - 1);
      writes += affected.length * (testCase.membersPerPush - 1) * 2;
    }
    maximumAffectedKeyReadsPerPush = Math.max(maximumAffectedKeyReadsPerPush, reads);
    maximumAffectedKeyDeletesPerPush = Math.max(maximumAffectedKeyDeletesPerPush, deletes);
    maximumNodeWritesPerPush = Math.max(maximumNodeWritesPerPush, writes);
    maximumCommittedVersions = Math.max(maximumCommittedVersions, current.size + retained.length);
    if (concurrentRevision) postFinalStateIdentity = stateIdentity();
  }

  const revisionRows = retained.filter(
    (row) =>
      row.throughCommitTs !== null &&
      row.fromCommitTs <= revisionCut &&
      revisionCut < row.throughCommitTs,
  );
  const pinRaceProtected = revisionRows.length === testCase.logicalKeysPerPush;
  const versionIdentity = (row: Pick<VersionRow, "logicalKeyHex" | "fromCommitTs">) =>
    `${row.logicalKeyHex}:${row.fromCommitTs}`;
  const retainedByVersion = new Map(retained.map((row) => [versionIdentity(row), row]));
  const retainedStarts = new Map<string, bigint[]>();
  const addRetainedStart = (row: VersionRow) => {
    const starts = retainedStarts.get(row.logicalKeyHex) ?? [];
    if (!starts.includes(row.fromCommitTs)) starts.push(row.fromCommitTs);
    starts.sort((left, right) => (left < right ? -1 : left > right ? 1 : 0));
    retainedStarts.set(row.logicalKeyHex, starts);
  };
  const removeRetainedVersion = (row: VersionRow) => {
    if (!retainedByVersion.delete(versionIdentity(row)))
      throw new TypeError("historical logical-node version disappeared");
    const starts = retainedStarts.get(row.logicalKeyHex)!;
    const index = starts.indexOf(row.fromCommitTs);
    if (index < 0) throw new TypeError("historical logical-node index disappeared");
    starts.splice(index, 1);
    if (starts.length === 0) retainedStarts.delete(row.logicalKeyHex);
  };
  const selectRetainedVersion = (logicalNodeKey: string, cut: bigint): VersionRow | undefined => {
    const starts = retainedStarts.get(logicalNodeKey);
    if (!starts) return undefined;
    let low = 0;
    let high = starts.length;
    while (low < high) {
      const middle = low + Math.floor((high - low) / 2);
      if (starts[middle]! <= cut) low = middle + 1;
      else high = middle;
    }
    if (low === 0) return undefined;
    const row = retainedByVersion.get(`${logicalNodeKey}:${starts[low - 1]!}`);
    if (!row || row.throughCommitTs === null) return undefined;
    return cut < row.throughCommitTs ? row : undefined;
  };
  for (const row of retained) addRetainedStart(row);
  let removalTraversalBatches = 0;
  let maximumRemovalNodeVersionReads = 0;
  let maximumRemovalCurrentVersionReads = 0;
  let maximumRemovalCheckpointPinReads = 0;
  let maximumRemovalRootPinReads = 0;
  let maximumRemovalCursorReads = 0;
  let maximumRemovalDocumentsRead = 0;
  let maximumRemovalDocumentsWritten = 0;
  let maximumRemovalDeletes = 0;
  let removalReopens = 0;
  let removalOwnerPresentAfterCompletion = true;
  let removalRootPreservedUntilCompletion = true;
  let removalPostorder = true;
  const children = Array.from({ length: keys.length }, () => [] as number[]);
  for (let index = 1; index < keys.length; index += 1) {
    const parentIndex = index <= 128 ? 0 : 1 + Math.floor((index - 129) / 2);
    children[parentIndex]!.push(index);
  }
  const wideRemovalNodeChildren = children[0]!.length;
  const deepNodeCount = mutant === "cursorDepthOverflow" ? 529 : 528;
  const deepKeys = [keys[0]!];
  const deepChildren = Array.from({ length: deepNodeCount }, () => [] as number[]);
  for (let index = 1; index < deepNodeCount; index += 1) {
    const selector = Buffer.concat([u16(4), u32(index)]);
    deepKeys.push(
      hashBytes(
        Buffer.from("convex-crdt/logical-node-child/v1\0"),
        Buffer.from(deepKeys[index - 1]!, "hex"),
        Uint8Array.of(2),
        u16(selector.length),
        selector,
      ).toString("hex"),
    );
    deepChildren[index - 1]!.push(index);
  }
  const deepStack: RemovalFrame[] = [{ nodeIndex: 0, logicalNodeKey: deepKeys[0]!, nextChild: 0 }];
  let maximumRemovalCursorFrames = 0;
  while (deepStack.length > 0) {
    const result = advanceRemovalCursor(
      deepChildren,
      deepKeys,
      deepStack,
      testCase.removalTraversalLimit,
    );
    maximumRemovalCursorFrames = Math.max(maximumRemovalCursorFrames, result.maximumFrames);
  }
  const deepRemovalCursorAccepted = maximumRemovalCursorFrames === 528;
  if (mutant !== "noReclamation") {
    let stack: RemovalFrame[] = [{ nodeIndex: 0, logicalNodeKey: keys[0]!, nextChild: 0 }];
    let crashInjected = false;
    let visitedCount = 0;
    while (stack.length > 0) {
      const savedStack = structuredClone(stack);
      const { visited } = advanceRemovalCursor(
        children,
        keys,
        stack,
        testCase.removalTraversalLimit,
        mutant === "preorderDeletesParent",
      );
      const nextBatch = removalTraversalBatches + 1;
      if (!crashInjected && nextBatch === testCase.crashBeforeTraversalBatch) {
        crashInjected = true;
        rolledBackAttempts += 1;
        removalReopens += 1;
        stack = savedStack;
        if (mutant === "malformedRemovalCursor") stack.at(-1)!.nextChild = 65_536;
        if (mutant === "partialCrash") {
          removalRootPreservedUntilCompletion = false;
          break;
        }
        continue;
      }
      removalTraversalBatches += 1;
      const access = {
        nodeVersionReads: 0,
        currentVersionReads: 0,
        checkpointPinReads: 0,
        rootPinReads: 0,
        cursorReads: 0,
        documentsWritten: 0,
      };
      const readCursor = () => {
        access.cursorReads += 1;
        return stack;
      };
      const readVersionAt = (logicalNodeKey: string): VersionRow => {
        access.nodeVersionReads += 1;
        const historical = selectRetainedVersion(logicalNodeKey, revisionCut);
        if (historical) return historical;
        const active = current.get(logicalNodeKey);
        if (!active || active.fromCommitTs > revisionCut)
          throw new TypeError("removal cut has no physical logical-node version");
        return active;
      };
      const readCurrent = (logicalNodeKey: string): VersionRow => {
        access.currentVersionReads += 1;
        const row = current.get(logicalNodeKey);
        if (!row) throw new TypeError("logical key has no current version");
        return row;
      };
      const readCheckpointPin = (_row: VersionRow): false => false;
      const readRootPin = (row: VersionRow): boolean => {
        const through = row.throughCommitTs ?? 2n ** 63n;
        const found = pinProtects(row, through, false, true);
        if (found) access.rootPinReads += 1;
        return found;
      };
      const deleteHistorical = (row: VersionRow) => {
        removeRetainedVersion(row);
        access.documentsWritten += 1;
      };
      const writeCursor = () => {
        access.documentsWritten += 1;
      };
      readCursor();
      let deletes = 0;
      for (const nodeIndex of visited) {
        if (nodeIndex === 0 && visitedCount + visited.length !== keys.length) {
          removalPostorder = false;
          removalRootPreservedUntilCompletion = false;
        }
        const logicalNodeKey = keys[nodeIndex]!;
        const row = readVersionAt(logicalNodeKey);
        const currentRow = readCurrent(logicalNodeKey);
        readCheckpointPin(row);
        const hasRemainingRootPin = readRootPin(row);
        if (row !== currentRow && !hasRemainingRootPin) {
          deleteHistorical(row);
          deletedVersions += 1;
          deletes += 1;
        }
      }
      writeCursor();
      visitedCount += visited.length;
      maximumRemovalNodeVersionReads = Math.max(
        maximumRemovalNodeVersionReads,
        access.nodeVersionReads,
      );
      maximumRemovalCurrentVersionReads = Math.max(
        maximumRemovalCurrentVersionReads,
        access.currentVersionReads,
      );
      maximumRemovalCheckpointPinReads = Math.max(
        maximumRemovalCheckpointPinReads,
        access.checkpointPinReads,
      );
      maximumRemovalRootPinReads = Math.max(maximumRemovalRootPinReads, access.rootPinReads);
      maximumRemovalCursorReads = Math.max(maximumRemovalCursorReads, access.cursorReads);
      maximumRemovalDocumentsRead = Math.max(
        maximumRemovalDocumentsRead,
        access.nodeVersionReads +
          access.currentVersionReads +
          access.checkpointPinReads +
          access.rootPinReads +
          access.cursorReads,
      );
      maximumRemovalDeletes = Math.max(maximumRemovalDeletes, deletes);
      maximumRemovalDocumentsWritten = Math.max(
        maximumRemovalDocumentsWritten,
        access.documentsWritten,
      );
    }
    if (stack.length === 0) removalOwnerPresentAfterCompletion = false;
  }

  const identicalRef = "ab".repeat(32);
  const duplicateOccurrences = new Map([
    [keys[0]!, identicalRef],
    [keys[1]!, identicalRef],
  ]);
  if (mutant === "byRefRemoval") {
    for (const [key, nodeRef] of duplicateOccurrences)
      if (nodeRef === identicalRef) duplicateOccurrences.delete(key);
  } else {
    duplicateOccurrences.delete(keys[0]!);
  }
  const duplicateNodeRefLogicalKeySafe =
    !duplicateOccurrences.has(keys[0]!) && duplicateOccurrences.has(keys[1]!);

  const sameKeyProbe = testCase.sameLogicalKeyProbe;
  const sameKeyLogicalKey = keys[sameKeyProbe.logicalKeyIndex];
  if (!sameKeyLogicalKey) throw new TypeError("same-key probe logical key is out of range");
  const sameKeyVersions = sameKeyProbe.versions.map((version) => ({
    logicalKeyHex: sameKeyLogicalKey,
    fromCommitTs: BigInt(version.fromCommitTs),
    throughCommitTs: version.throughCommitTs === null ? null : BigInt(version.throughCommitTs),
  }));
  for (const [index, row] of sameKeyVersions.entries()) {
    if (index > 0 && sameKeyVersions[index - 1]!.throughCommitTs !== row.fromCommitTs)
      throw new TypeError("same-key probe versions must be contiguous");
    if (row.throughCommitTs !== null && row.fromCommitTs >= row.throughCommitTs)
      throw new TypeError("same-key probe version interval is empty");
  }
  if (sameKeyVersions.at(-1)?.throughCommitTs !== null)
    throw new TypeError("same-key probe must end in the current version");
  const probeStorageKey = (row: VersionRow) =>
    mutant === "collapseHistoricalByLogicalKey" ? row.logicalKeyHex : versionIdentity(row);
  const sameKeyStore = new Map<string, VersionRow>();
  const sameKeyStarts: bigint[] = [];
  for (const row of sameKeyVersions) {
    sameKeyStore.set(probeStorageKey(row), row);
    sameKeyStarts.push(row.fromCommitTs);
  }
  let sameLogicalKeyVersionReads = 0;
  const selectSameKeyVersion = (cut: bigint): VersionRow | undefined => {
    let low = 0;
    let high = sameKeyStarts.length;
    while (low < high) {
      const middle = low + Math.floor((high - low) / 2);
      if (sameKeyStarts[middle]! <= cut) low = middle + 1;
      else high = middle;
    }
    if (low === 0) return undefined;
    const expected = sameKeyVersions[low - 1]!;
    const row = sameKeyStore.get(probeStorageKey(expected));
    if (row) sameLogicalKeyVersionReads += 1;
    return row &&
      row.fromCommitTs <= cut &&
      (row.throughCommitTs === null || cut < row.throughCommitTs)
      ? row
      : undefined;
  };
  const removeCut = BigInt(sameKeyProbe.removeCutCommitTs);
  if (
    sameKeyProbe.retainedCuts.length !== 2 ||
    sameKeyProbe.retainedKinds.length !== 2 ||
    sameKeyProbe.retainedKinds[0] !== "revision" ||
    sameKeyProbe.retainedKinds[1] !== "checkpoint" ||
    removeCut !== BigInt(sameKeyProbe.retainedCuts[0]!)
  )
    throw new TypeError("same-key probe must name two retained cuts and remove the first");
  const removedSameKeyVersion = selectSameKeyVersion(removeCut);
  if (removedSameKeyVersion) sameKeyStore.delete(probeStorageKey(removedSameKeyVersion));
  const survivingHistorical = selectSameKeyVersion(BigInt(sameKeyProbe.retainedCuts[1]!));
  const survivingCurrent = selectSameKeyVersion(sameKeyVersions.at(-1)!.fromCommitTs);
  const sameLogicalKeyHistoricalVersions =
    [...sameKeyStore.values()].filter((row) => row.throughCommitTs !== null).length +
    (removedSameKeyVersion?.throughCommitTs !== null ? 1 : 0);
  const singleOwnerRemovalSafe =
    removedSameKeyVersion?.fromCommitTs === sameKeyVersions[0]!.fromCommitTs &&
    survivingHistorical?.fromCommitTs === sameKeyVersions[1]!.fromCommitTs &&
    survivingCurrent?.fromCommitTs === sameKeyVersions.at(-1)!.fromCommitTs &&
    !sameKeyStore.has(probeStorageKey(sameKeyVersions[0]!));
  const checkpointVersionSurvivesSingleOwnerRemoval =
    sameKeyProbe.retainedKinds[1] === "checkpoint" &&
    survivingHistorical?.fromCommitTs === sameKeyVersions[1]!.fromCommitTs;

  const probeCommitTs = activeOriginCut + 1n;
  const probeKey = keys[0]!;
  const probePrior = current.get(probeKey)!;
  if (pinProtects(probePrior, probeCommitTs, false, true)) {
    probePrior.throughCommitTs = probeCommitTs;
    retainedByVersion.set(versionIdentity(probePrior), probePrior);
    addRetainedStart(probePrior);
  } else {
    deletedVersions += 1;
  }
  current.set(probeKey, {
    logicalKeyHex: probeKey,
    fromCommitTs: probeCommitTs,
    throughCommitTs: null,
  });
  maximumCommittedVersions = Math.max(
    maximumCommittedVersions,
    current.size + retainedByVersion.size,
  );
  return {
    committedPushes: testCase.pushes,
    coalescedMembers: testCase.pushes * testCase.membersPerPush,
    intermediateMemberVersions,
    rolledBackAttempts,
    currentVersions: current.size,
    retainedHistoricalVersions: retainedByVersion.size,
    totalVersions: current.size + retainedByVersion.size,
    deletedVersions,
    maximumCommittedVersions,
    maximumAffectedKeyReadsPerPush,
    maximumAffectedKeyDeletesPerPush,
    maximumNodeWritesPerPush,
    removalTraversalBatches,
    maximumRemovalNodeVersionReads,
    maximumRemovalCurrentVersionReads,
    maximumRemovalCheckpointPinReads,
    maximumRemovalRootPinReads,
    maximumRemovalCursorReads,
    maximumRemovalDocumentsRead,
    maximumRemovalDocumentsWritten,
    maximumRemovalDeletes,
    removalReopens,
    maximumRemovalCursorFrames,
    wideRemovalNodeChildren,
    deepRemovalCursorAccepted,
    duplicateNodeRefLogicalKeySafe,
    sameLogicalKeyHistoricalVersions,
    sameLogicalKeyVersionReads,
    singleOwnerRemovalSafe,
    checkpointVersionSurvivesSingleOwnerRemoval,
    removalRootPreservedUntilCompletion,
    removalPostorder,
    revisionReadableAfterRemoval: false,
    removalOwnerPresentAfterCompletion,
    activeOriginVersionSurvives: [...retainedByVersion.values()].some(
      (row) =>
        row.throughCommitTs !== null &&
        row.fromCommitTs <= activeOriginCut &&
        activeOriginCut < row.throughCommitTs,
    ),
    pinRaceRetries,
    pinRaceProtected,
    sameTransactionPostStatePinUsesReplacement:
      (mutant === "retainOldForPostStatePin" ? preFinalStateIdentity : postFinalStateIdentity) ===
      postFinalStateIdentity,
    unresolvedCommitTsReads: mutant === "compareUnresolvedCommitTs" ? 1 : 0,
    sourceBodyReads: mutant === "sourceLookup" ? testCase.pushes : 0,
    sharedHeadWrites: mutant === "sharedRefcount" ? testCase.pushes : 0,
  };
}

type PatriciaEntry = { actor: Buffer; counter: bigint; height: bigint };
type PatriciaNode = {
  ref: string;
  bytes: Buffer;
  semanticHash: Buffer;
  maximumHeight: bigint;
  actor?: Buffer;
  prefixBits?: number;
  children?: [PatriciaNode, PatriciaNode];
};

const actorBit = (actor: Uint8Array, depth: number) =>
  (actor[Math.floor(depth / 8)]! >> (7 - (depth % 8))) & 1;
const emptyClockHashes = Array.from({ length: 129 }, (_, depth) =>
  hashBytes(Uint8Array.of(2, depth)),
);
const singletonSemantic = (entry: PatriciaEntry, startDepth: number) => {
  let digest = hashBytes(Uint8Array.of(0), entry.actor, u64(entry.counter), u64(entry.height));
  for (let depth = 127; depth >= startDepth; depth -= 1) {
    const empty = emptyClockHashes[depth + 1]!;
    digest =
      actorBit(entry.actor, depth) === 0
        ? hashBytes(Uint8Array.of(1, depth), digest, empty, u64(entry.height))
        : hashBytes(Uint8Array.of(1, depth), empty, digest, u64(entry.height));
  }
  return digest;
};
const maskedPrefix = (actor: Uint8Array, bits: number) => {
  const value = Buffer.from(actor.slice(0, Math.ceil(bits / 8)));
  if (bits % 8 && value.length) value[value.length - 1]! &= 0xff << (8 - (bits % 8));
  return value;
};
const buildPatricia = (entries: PatriciaEntry[], startDepth = 0): PatriciaNode => {
  if (!entries.length) throw new Error("Patricia nodes never encode empty subtrees");
  if (entries.length === 1) {
    const entry = entries[0]!;
    const bytes = Buffer.concat([
      Buffer.from("convex-crdt/clock-patricia-leaf/v1\0"),
      entry.actor,
      u64(entry.counter),
      u64(entry.height),
    ]);
    return {
      ref: hash("convex-crdt/clock-patricia-node-ref/v1\0", u32(bytes.length), bytes),
      bytes,
      semanticHash: singletonSemantic(entry, startDepth),
      maximumHeight: entry.height,
      actor: entry.actor,
    };
  }
  let divergence = startDepth;
  while (
    divergence < 128 &&
    entries.every(
      (entry) => actorBit(entry.actor, divergence) === actorBit(entries[0]!.actor, divergence),
    )
  )
    divergence += 1;
  if (divergence === 128) throw new Error("duplicate Patricia actor");
  const leftEntries = entries.filter((entry) => actorBit(entry.actor, divergence) === 0);
  const rightEntries = entries.filter((entry) => actorBit(entry.actor, divergence) === 1);
  const left = buildPatricia(leftEntries, divergence + 1);
  const right = buildPatricia(rightEntries, divergence + 1);
  const prefixBytes = maskedPrefix(entries[0]!.actor, divergence);
  const bytes = Buffer.concat([
    Buffer.from("convex-crdt/clock-patricia-branch/v1\0"),
    Uint8Array.of(divergence),
    Uint8Array.of(prefixBytes.length),
    prefixBytes,
    Buffer.from(left.ref, "hex"),
    left.semanticHash,
    u64(left.maximumHeight),
    Buffer.from(right.ref, "hex"),
    right.semanticHash,
    u64(right.maximumHeight),
  ]);
  const maximumHeight =
    left.maximumHeight > right.maximumHeight ? left.maximumHeight : right.maximumHeight;
  let semanticHash = hashBytes(
    Uint8Array.of(1, divergence),
    left.semanticHash,
    right.semanticHash,
    u64(maximumHeight),
  );
  for (let depth = divergence - 1; depth >= startDepth; depth -= 1) {
    const empty = emptyClockHashes[depth + 1]!;
    semanticHash =
      actorBit(entries[0]!.actor, depth) === 0
        ? hashBytes(Uint8Array.of(1, depth), semanticHash, empty, u64(maximumHeight))
        : hashBytes(Uint8Array.of(1, depth), empty, semanticHash, u64(maximumHeight));
  }
  return {
    ref: hash("convex-crdt/clock-patricia-node-ref/v1\0", u32(bytes.length), bytes),
    bytes,
    semanticHash,
    maximumHeight,
    prefixBits: divergence,
    children: [left, right],
  };
};
const patriciaNodes = (root: PatriciaNode) => {
  const nodes = new Map<string, PatriciaNode>();
  const visit = (node: PatriciaNode) => {
    nodes.set(node.ref, node);
    node.children?.forEach(visit);
  };
  visit(root);
  return nodes;
};
const patriciaPath = (root: PatriciaNode, actor: Uint8Array) => {
  const path: PatriciaNode[] = [];
  let node = root;
  while (true) {
    path.push(node);
    if (!node.children) return path;
    node = node.children[actorBit(actor, node.prefixBits!)]!;
  }
};
const PATRICIA_LEAF_DOMAIN = Buffer.from("convex-crdt/clock-patricia-leaf/v1\0");
const PATRICIA_BRANCH_DOMAIN = Buffer.from("convex-crdt/clock-patricia-branch/v1\0");
const firstPatriciaActor = (node: PatriciaNode): Buffer =>
  node.actor ?? firstPatriciaActor(node.children![0]);
const verifyPatriciaNode = (node: PatriciaNode, startDepth: number): void => {
  const expectedRef = hash(
    "convex-crdt/clock-patricia-node-ref/v1\0",
    u32(node.bytes.length),
    node.bytes,
  );
  if (expectedRef !== node.ref) throw new Error("Patricia node summary verification failed: ref");
  if (!node.children) {
    if (
      node.bytes.length !== PATRICIA_LEAF_DOMAIN.length + 32 ||
      !node.bytes.subarray(0, PATRICIA_LEAF_DOMAIN.length).equals(PATRICIA_LEAF_DOMAIN)
    )
      throw new Error("Patricia node summary verification failed: leaf framing");
    const actor = node.bytes.subarray(
      PATRICIA_LEAF_DOMAIN.length,
      PATRICIA_LEAF_DOMAIN.length + 16,
    );
    const counter = node.bytes.readBigUInt64BE(PATRICIA_LEAF_DOMAIN.length + 16);
    const height = node.bytes.readBigUInt64BE(PATRICIA_LEAF_DOMAIN.length + 24);
    if (
      !node.actor?.equals(actor) ||
      node.maximumHeight !== height ||
      !node.semanticHash.equals(singletonSemantic({ actor, counter, height }, startDepth))
    )
      throw new Error("Patricia node summary verification failed: leaf summary");
    return;
  }
  if (!node.bytes.subarray(0, PATRICIA_BRANCH_DOMAIN.length).equals(PATRICIA_BRANCH_DOMAIN))
    throw new Error("Patricia node summary verification failed: branch domain");
  const divergence = node.bytes[PATRICIA_BRANCH_DOMAIN.length]!;
  const prefixLength = node.bytes[PATRICIA_BRANCH_DOMAIN.length + 1]!;
  const headerLength = PATRICIA_BRANCH_DOMAIN.length + 2 + prefixLength;
  if (
    divergence < startDepth ||
    divergence >= 128 ||
    prefixLength !== Math.ceil(divergence / 8) ||
    node.bytes.length !== headerLength + 2 * (32 + 32 + 8) ||
    node.prefixBits !== divergence
  )
    throw new Error("Patricia node summary verification failed: branch framing");
  const [left, right] = node.children;
  const prefix = node.bytes.subarray(PATRICIA_BRANCH_DOMAIN.length + 2, headerLength);
  const representative = firstPatriciaActor(left);
  if (!prefix.equals(maskedPrefix(representative, divergence)))
    throw new Error("Patricia node summary verification failed: prefix");
  let offset = headerLength;
  for (const child of [left, right]) {
    if (
      !node.bytes.subarray(offset, offset + 32).equals(Buffer.from(child.ref, "hex")) ||
      !node.bytes.subarray(offset + 32, offset + 64).equals(child.semanticHash) ||
      node.bytes.readBigUInt64BE(offset + 64) !== child.maximumHeight
    )
      throw new Error("Patricia node summary verification failed: child summary");
    offset += 72;
  }
  const maximumHeight =
    left.maximumHeight > right.maximumHeight ? left.maximumHeight : right.maximumHeight;
  let semanticHash = hashBytes(
    Uint8Array.of(1, divergence),
    left.semanticHash,
    right.semanticHash,
    u64(maximumHeight),
  );
  for (let depth = divergence - 1; depth >= startDepth; depth -= 1)
    semanticHash =
      actorBit(representative, depth) === 0
        ? hashBytes(
            Uint8Array.of(1, depth),
            semanticHash,
            emptyClockHashes[depth + 1]!,
            u64(maximumHeight),
          )
        : hashBytes(
            Uint8Array.of(1, depth),
            emptyClockHashes[depth + 1]!,
            semanticHash,
            u64(maximumHeight),
          );
  if (node.maximumHeight !== maximumHeight || !node.semanticHash.equals(semanticHash))
    throw new Error("Patricia node summary verification failed: semantic summary");
};
const verifyPatriciaTree = (node: PatriciaNode, startDepth: number): void => {
  verifyPatriciaNode(node, startDepth);
  if (!node.children) return;
  const divergence = node.prefixBits!;
  const [left, right] = node.children;
  if (
    actorBit(firstPatriciaActor(left), divergence) !== 0 ||
    actorBit(firstPatriciaActor(right), divergence) !== 1
  )
    throw new Error("Patricia node summary verification failed: child routing");
  verifyPatriciaTree(left, divergence + 1);
  verifyPatriciaTree(right, divergence + 1);
};
const clockEntries = (testCase: ClockPatriciaCase): PatriciaEntry[] =>
  Array.from({ length: testCase.actorCount }, (_, index) => ({
    actor: hashBytes(
      "convex-crdt/clock-patricia-fixture-actor/v1\0",
      Buffer.from(testCase.actorSeedHex, "hex"),
      u32(index),
    ).subarray(0, 16),
    counter: BigInt(index + 1),
    height: BigInt((index % 257) + 1),
  })).sort((left, right) => Buffer.compare(left.actor, right.actor));

export function deriveClockPatricia(
  testCase: ClockPatriciaCase,
  mutant?: ClockPatriciaCase["mutants"][number],
): ClockPatriciaCase["expected"] {
  const allEntries = clockEntries(testCase);
  const entries =
    mutant === "fakeSummary" || mutant === "corruptNode"
      ? allEntries.slice(0, 2)
      : mutant === "corruptDeepNode"
        ? allEntries.slice(0, 4)
        : allEntries;
  const root = buildPatricia(entries);
  if (mutant === "fakeSummary") {
    const prefixLength = root.bytes[PATRICIA_BRANCH_DOMAIN.length + 1]!;
    root.bytes[PATRICIA_BRANCH_DOMAIN.length + 2 + prefixLength + 32] ^= 1;
    root.ref = hash("convex-crdt/clock-patricia-node-ref/v1\0", u32(root.bytes.length), root.bytes);
  } else if (mutant === "corruptNode") root.bytes[root.bytes.length - 1] ^= 1;
  else if (mutant === "corruptDeepNode") {
    const child = root.children?.[0];
    if (!child) throw new Error("deep corruption requires a branch");
    child.bytes[child.bytes.length - 1] ^= 1;
  }
  verifyPatriciaTree(root, 0);
  const nodes = patriciaNodes(root);
  const changed = new Set(
    entries.slice(0, testCase.changedActorsPerReceipt).map((entry) => entry.actor.toString("hex")),
  );
  const afterEntries = entries.map((entry) =>
    changed.has(entry.actor.toString("hex"))
      ? { ...entry, counter: entry.counter + 1n, height: entry.height + 1n }
      : entry,
  );
  const after = buildPatricia(afterEntries);
  const afterNodes = patriciaNodes(after);
  const reads = new Set<string>();
  for (const entry of entries.slice(0, testCase.changedActorsPerReceipt))
    for (const node of patriciaPath(root, entry.actor)) reads.add(node.ref);
  const writes = [...afterNodes.keys()].filter((ref) => !nodes.has(ref)).length;
  const maximumPhysicalPath = Math.max(
    ...entries.map((entry) => patriciaPath(root, entry.actor).length),
  );
  return {
    oneActorPhysicalNodes:
      mutant === "full129Rows" ? 129 : patriciaNodes(buildPatricia(entries.slice(0, 1))).size,
    actorCount: entries.length,
    physicalNodes: mutant === "full129Rows" ? entries.length * 129 : nodes.size,
    maximumPhysicalPath,
    changedActors: changed.size,
    receiptPhysicalReads: reads.size,
    receiptPhysicalWrites:
      mutant === "full129Rows" ? testCase.changedActorsPerReceipt * 129 : writes,
    receiptSemanticHashWorkUpperBound: testCase.changedActorsPerReceipt * 129,
    semanticRootHash: root.semanticHash.toString("hex"),
    reorderedSemanticRootHash: buildPatricia(
      [...entries].reverse().sort((a, b) => Buffer.compare(a.actor, b.actor)),
    ).semanticHash.toString("hex"),
  };
}

function outerFingerprint(claim: OuterClaim): string {
  const parts: Array<string | Uint8Array> = [
    "convex-crdt/durability-fixture-outer/v1\0",
    u32(claim.ordinaryWrites),
    u32(claim.members.length),
  ];
  for (const member of claim.members) {
    const bytes = Buffer.from(member, "hex");
    parts.push(u32(bytes.length), bytes);
  }
  return hash(...parts);
}

export function classifyOuterRetry(testCase: DurabilityFixture["outerRetryCases"][number]): {
  outcome: string;
  effectExecutions: 0;
} {
  if (
    owner(testCase.stored.authenticatedAs, testCase.stored.replayId) !==
    owner(testCase.attempt.authenticatedAs, testCase.attempt.replayId)
  )
    return { outcome: "ownerConflict", effectExecutions: 0 };
  if (outerFingerprint(testCase.stored) !== outerFingerprint(testCase.attempt))
    return { outcome: "fingerprintConflict", effectExecutions: 0 };
  return { outcome: "exactRetry", effectExecutions: 0 };
}

export function executeAcknowledgement(
  testCase: DurabilityFixture["acknowledgementCases"][number],
): { outcome: string; hostSettlement: boolean; localIntent: boolean } {
  if (testCase.response === "transportFailure")
    return {
      outcome: "transportFailure",
      hostSettlement: testCase.host !== null,
      localIntent: true,
    };
  if (testCase.callAuthenticatedAs === null)
    return {
      outcome: "unauthenticated",
      hostSettlement: testCase.host !== null,
      localIntent: true,
    };
  let outcome: string;
  let hostSettlement = testCase.host !== null;
  if (testCase.host === null) outcome = "absent";
  else if (
    owner(testCase.callAuthenticatedAs, testCase.intent.replayId) !==
      owner(testCase.intent.authenticatedAs, testCase.intent.replayId) ||
    owner(testCase.host.authenticatedAs, testCase.host.replayId) !==
      owner(testCase.intent.authenticatedAs, testCase.intent.replayId)
  )
    outcome = "ownerConflict";
  else if (fingerprint(testCase.host.fullHex) !== fingerprint(testCase.intent.fullHex))
    outcome = "fingerprintConflict";
  else {
    outcome = "deleted";
    hostSettlement = false;
  }
  if (testCase.response === "malformed")
    return { outcome: "malformedResponse", hostSettlement, localIntent: true };
  const canRetire = outcome === "deleted" || outcome === "absent";
  return { outcome, hostSettlement, localIntent: !canRetire || testCase.retirementCrash };
}

export function executeBatch(batch: DurabilityFixture["batchCase"]): string[] {
  const remaining = new Set(batch.intents);
  for (const response of batch.responses)
    if (response.outcome === "deleted" || response.outcome === "absent")
      remaining.delete(response.intent);
  return batch.intents.filter((intent) => remaining.has(intent));
}
