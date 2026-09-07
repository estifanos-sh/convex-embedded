// Quarantined research model. This is not a protocol implementation and gives
// no evidence for the production or real-Convex gates.
import { createHash } from "node:crypto";

export const CLOSED_GROUP_CODES = [
  "identityConflict",
  "staleEpoch",
  "limitExceeded",
  "dependencyCycle",
  "dependencyRejected",
  "dependencyExcluded",
  "invalidGroup",
  "bundleRejected",
] as const;
export type GroupCode = (typeof CLOSED_GROUP_CODES)[number];

type MemberKey = { lineage: string; groupId: string };
type Lineage = {
  id: string;
  key: string;
  epoch: number;
  restoreOrigin: string[];
  supersededEpochs: number[];
  activeRestoreSelfContained: boolean;
} & ({ kind: "final" } | { kind: "provisional"; finalKey: string });
type Dependency = MemberKey & { kind: "internal" | "external" };
type Member = MemberKey & {
  actorId: string;
  epoch: number;
  fingerprint: string;
  dependencies: Dependency[];
};
type InsertResolution = {
  lineage: string;
  mutationId: string;
  insertOrdinal: number;
  table: string;
  field: string;
};
type Handler = {
  reached: MemberKey[];
  outcome: "ok" | "bareError" | "privateAbortCaught" | "convexError" | "semanticFailure";
  failing?: MemberKey;
  code?: GroupCode;
  cause?: string;
};
type Bundle = {
  id: string;
  tokenIdentifier: string;
  replayId: string;
  fingerprint: string;
  ordinaryEffects: number;
  inserts: InsertResolution[];
  members: Member[];
  handler: Handler;
};
type Receipt = MemberKey & {
  actorId: string;
  epoch: number;
  fingerprint: string;
  outerOwner: string;
  identityKey: string;
  outcome: "applied" | "rejected";
  code?: GroupCode;
  available: boolean;
};
type Settlement = {
  outerOwner: string;
  identityKey: string;
  fingerprint: string;
  claims: (MemberKey & { fingerprint: string })[];
  outcome: "applied" | "rejected";
  code?: GroupCode | "applicationRejected";
  acknowledged: boolean;
};
type MemberOutcome =
  | { member: MemberKey; outcome: "applied"; source: "existingGroup" }
  | {
      member: MemberKey;
      outcome: "rejected";
      code: GroupCode;
      source: "createdGroup" | "existingGroup" | "outerClaim";
    };
export type AttemptOutcome =
  | { status: "applied"; order: MemberKey[] }
  | {
      status: "duplicate";
      settlement: "applied" | "rejected";
      code?: GroupCode | "applicationRejected";
    }
  | { status: "outerConflict" }
  | { status: "nonterminal"; cause: "bareError" | "privateAbort" | "missingExternalReceipt" }
  | {
      status: "rejected";
      scope: "outer" | "bundle" | "nonpersisted";
      code: GroupCode | "applicationRejected";
      cause?: string;
      memberOutcomes: MemberOutcome[];
    };
type StateSummary = {
  settlements: number;
  groupRows: number;
  actorRows: number;
  mappings: number;
  tombstones: number;
  activeLineages: number;
  unresolvedLineages: number;
  removingLineages: number;
  ordinaryEffects: number;
};
export type ResearchStep =
  | { type: "attempt"; bundle: string; authTokenIdentifier?: string; expected: AttemptOutcome }
  | { type: "acknowledgeSettlement" | "removeSettlement"; bundle: string; expected: boolean }
  | {
      type: "startCurrentRemoval";
      lineage: string;
      expected: { status: "started" | "alreadyRetired" };
    }
  | {
      type: "removeCurrentPage";
      lineage: string;
      limit: number;
      expected: { deleted: number; done: boolean };
    }
  | {
      type: "removeSuperseded";
      lineage: string;
      customState: boolean;
      expected: { status: "removed" | "refused" | "absent" };
    }
  | { type: "state"; expected: StateSummary }
  | { type: "reopen" };
export type ReplayBundleResearchCase = {
  name: string;
  initial: { lineages: Lineage[]; receipts: Receipt[]; bundles: Bundle[] };
  steps: ResearchStep[];
};
export type ReplayBundleResearchFixture = {
  format: "convex-crdt-replay-bundle-research/v3";
  status: "non-normative-quarantined";
  cases: ReplayBundleResearchCase[];
};
type LineageStatus = "unresolved" | "active" | "removing" | "retired";
type Durable = {
  receipts: Map<string, Receipt>;
  actors: Map<string, string>;
  settlements: Map<string, Settlement>;
  mappings: Map<string, string>;
  tombstones: Set<string>;
  statuses: Map<string, LineageStatus>;
  superseded: Map<string, Set<number>>;
  ordinaryEffects: number;
};

const utf8 = (value: string): Uint8Array => new TextEncoder().encode(value);
const u32 = (value: number): Uint8Array => {
  const output = new Uint8Array(4);
  new DataView(output.buffer).setUint32(0, value);
  return output;
};
const digest = (...parts: Uint8Array[]): string => {
  const hash = createHash("sha256");
  for (const part of parts) hash.update(part);
  return hash.digest("hex");
};
const bounded = (value: string, maximum: number, path: string): Uint8Array => {
  const bytes = utf8(value);
  if (bytes.length === 0 || bytes.length > maximum)
    throw new TypeError(`${path} must contain 1..${maximum} UTF-8 bytes`);
  return bytes;
};
export function deriveResearchIdentityKey(tokenIdentifier: string): string {
  const token = bounded(tokenIdentifier, 1_024, "tokenIdentifier");
  return `ik1_${digest(utf8("convex-crdt/authenticated-identity/v1\0"), u32(token.length), token)}`;
}
export function deriveResearchOuterOwner(tokenIdentifier: string, replayId: string): string {
  const identity = Uint8Array.from(
    Buffer.from(deriveResearchIdentityKey(tokenIdentifier).slice(4), "hex"),
  );
  const replay = bounded(replayId, 128, "replayId");
  return `oo1_${digest(utf8("convex-crdt/outer-owner/v1\0"), identity, u32(replay.length), replay)}`;
}
function deriveResearchProvisionalLineage(
  tokenIdentifier: string,
  insert: Omit<InsertResolution, "lineage">,
): string {
  const identity = Uint8Array.from(
    Buffer.from(deriveResearchIdentityKey(tokenIdentifier).slice(4), "hex"),
  );
  const mutation = bounded(insert.mutationId, 128, "mutationId");
  const table = bounded(insert.table, 128, "table");
  const field = bounded(insert.field, 1_024, "field");
  return `pf1_${digest(
    utf8("convex-crdt/provisional-field-lineage/v1\0"),
    identity,
    u32(mutation.length),
    mutation,
    u32(insert.insertOrdinal),
    u32(table.length),
    table,
    u32(field.length),
    field,
  )}`;
}

const object = (value: unknown, path: string): Record<string, unknown> => {
  if (value === null || typeof value !== "object" || Array.isArray(value))
    throw new TypeError(`${path} must be an object`);
  return value as Record<string, unknown>;
};
const keys = (value: Record<string, unknown>, allowed: readonly string[], path: string): void => {
  for (const key of Object.keys(value))
    if (!allowed.includes(key)) throw new TypeError(`${path}.${key} is not allowed`);
};
const text = (value: unknown, path: string): string => {
  if (typeof value !== "string" || value.length === 0) throw new TypeError(`${path} must be text`);
  return value;
};
const bool = (value: unknown, path: string): boolean => {
  if (typeof value !== "boolean") throw new TypeError(`${path} must be a boolean`);
  return value;
};
const int = (value: unknown, path: string): number => {
  if (!Number.isSafeInteger(value) || (value as number) < 0)
    throw new TypeError(`${path} must be a non-negative safe integer`);
  return value as number;
};
const list = <T>(value: unknown, path: string, parse: (value: unknown, path: string) => T): T[] => {
  if (!Array.isArray(value)) throw new TypeError(`${path} must be an array`);
  return value.map((item, index) => parse(item, `${path}[${index}]`));
};
const choice = <T extends string>(value: unknown, allowed: readonly T[], path: string): T => {
  if (typeof value !== "string" || !allowed.includes(value as T))
    throw new TypeError(`${path} must be one of ${allowed.join(", ")}`);
  return value as T;
};
const optionalText = (value: unknown, path: string): string | undefined =>
  value === undefined ? undefined : text(value, path);
const compositeKey = (left: string, right: string): string => JSON.stringify([left, right]);
const compositePrefix = (left: string): string => `${JSON.stringify([left]).slice(0, -1)},`;
const memberKey = (value: MemberKey): string => compositeKey(value.lineage, value.groupId);
function parseMemberKey(value: unknown, path: string): MemberKey {
  const input = object(value, path);
  keys(input, ["lineage", "groupId"], path);
  return {
    lineage: text(input.lineage, `${path}.lineage`),
    groupId: text(input.groupId, `${path}.groupId`),
  };
}
function parseLineage(value: unknown, path: string): Lineage {
  const input = object(value, path);
  keys(
    input,
    [
      "id",
      "kind",
      "key",
      "epoch",
      "finalKey",
      "restoreOrigin",
      "supersededEpochs",
      "activeRestoreSelfContained",
    ],
    path,
  );
  const kind = choice(input.kind, ["final", "provisional"] as const, `${path}.kind`);
  const key = text(input.key, `${path}.key`);
  if (
    (kind === "provisional" && !/^pf1_[0-9a-f]{64}$/.test(key)) ||
    (kind === "final" && !key.startsWith("final:"))
  )
    throw new TypeError(`${path}.key must be a canonical lineage key`);
  const common = {
    id: text(input.id, `${path}.id`),
    key,
    epoch: int(input.epoch, `${path}.epoch`),
    restoreOrigin: list(input.restoreOrigin, `${path}.restoreOrigin`, text),
    supersededEpochs: list(input.supersededEpochs, `${path}.supersededEpochs`, int),
    activeRestoreSelfContained: bool(
      input.activeRestoreSelfContained,
      `${path}.activeRestoreSelfContained`,
    ),
  };
  if (kind === "provisional") {
    if (common.epoch !== 0) throw new TypeError(`${path}.epoch must be zero`);
    const finalKey = text(input.finalKey, `${path}.finalKey`);
    if (!finalKey.startsWith("final:"))
      throw new TypeError(`${path}.finalKey must be a final-addressed lineage key`);
    return { ...common, kind, finalKey };
  }
  if (input.finalKey !== undefined) throw new TypeError(`${path}.finalKey is not allowed`);
  return { ...common, kind };
}
function parseDependency(value: unknown, path: string): Dependency {
  const input = object(value, path);
  keys(input, ["kind", "lineage", "groupId"], path);
  return {
    ...parseMemberKey({ lineage: input.lineage, groupId: input.groupId }, path),
    kind: choice(input.kind, ["internal", "external"] as const, `${path}.kind`),
  };
}
function parseMember(value: unknown, path: string): Member {
  const input = object(value, path);
  keys(input, ["lineage", "groupId", "actorId", "epoch", "fingerprint", "dependencies"], path);
  const actorId = text(input.actorId, `${path}.actorId`);
  if (!/^a1_[0-9a-f]{32}$/.test(actorId)) throw new TypeError(`${path}.actorId is not canonical`);
  return {
    ...parseMemberKey({ lineage: input.lineage, groupId: input.groupId }, path),
    actorId,
    epoch: int(input.epoch, `${path}.epoch`),
    fingerprint: text(input.fingerprint, `${path}.fingerprint`),
    dependencies: list(input.dependencies, `${path}.dependencies`, parseDependency),
  };
}
function parseInsert(value: unknown, path: string): InsertResolution {
  const input = object(value, path);
  keys(input, ["lineage", "mutationId", "insertOrdinal", "table", "field"], path);
  const insertOrdinal = int(input.insertOrdinal, `${path}.insertOrdinal`);
  if (insertOrdinal > 0xffff_ffff) throw new TypeError(`${path}.insertOrdinal must fit u32`);
  return {
    lineage: text(input.lineage, `${path}.lineage`),
    mutationId: text(input.mutationId, `${path}.mutationId`),
    insertOrdinal,
    table: text(input.table, `${path}.table`),
    field: text(input.field, `${path}.field`),
  };
}
function parseHandler(value: unknown, path: string): Handler {
  const input = object(value, path);
  keys(input, ["reached", "outcome", "failing", "code", "cause"], path);
  const outcome = choice(
    input.outcome,
    ["ok", "bareError", "privateAbortCaught", "convexError", "semanticFailure"] as const,
    `${path}.outcome`,
  );
  const failing =
    input.failing === undefined ? undefined : parseMemberKey(input.failing, `${path}.failing`);
  const code =
    input.code === undefined ? undefined : choice(input.code, CLOSED_GROUP_CODES, `${path}.code`);
  const cause = optionalText(input.cause, `${path}.cause`);
  if (outcome === "semanticFailure" && (failing === undefined || code === undefined))
    throw new TypeError(`${path} semanticFailure requires failing and code`);
  if (
    outcome !== "semanticFailure" &&
    (failing !== undefined || code !== undefined || cause !== undefined)
  )
    throw new TypeError(`${path} only semanticFailure accepts failing, code, or cause`);
  return {
    reached: list(input.reached, `${path}.reached`, parseMemberKey),
    outcome,
    ...(failing === undefined ? {} : { failing }),
    ...(code === undefined ? {} : { code }),
    ...(cause === undefined ? {} : { cause }),
  };
}
function parseBundle(value: unknown, path: string): Bundle {
  const input = object(value, path);
  keys(
    input,
    [
      "id",
      "tokenIdentifier",
      "replayId",
      "fingerprint",
      "ordinaryEffects",
      "inserts",
      "members",
      "handler",
    ],
    path,
  );
  const tokenIdentifier = text(input.tokenIdentifier, `${path}.tokenIdentifier`);
  deriveResearchIdentityKey(tokenIdentifier);
  const replayId = text(input.replayId, `${path}.replayId`);
  deriveResearchOuterOwner(tokenIdentifier, replayId);
  return {
    id: text(input.id, `${path}.id`),
    tokenIdentifier,
    replayId,
    fingerprint: text(input.fingerprint, `${path}.fingerprint`),
    ordinaryEffects: int(input.ordinaryEffects, `${path}.ordinaryEffects`),
    inserts: list(input.inserts, `${path}.inserts`, parseInsert),
    members: list(input.members, `${path}.members`, parseMember),
    handler: parseHandler(input.handler, `${path}.handler`),
  };
}
function parseReceipt(value: unknown, path: string): Receipt {
  const input = object(value, path);
  keys(
    input,
    [
      "lineage",
      "groupId",
      "actorId",
      "epoch",
      "fingerprint",
      "ownerTokenIdentifier",
      "ownerReplayId",
      "outcome",
      "code",
      "available",
    ],
    path,
  );
  const outcome = choice(input.outcome, ["applied", "rejected"] as const, `${path}.outcome`);
  const code =
    input.code === undefined ? undefined : choice(input.code, CLOSED_GROUP_CODES, `${path}.code`);
  if ((outcome === "rejected") !== (code !== undefined))
    throw new TypeError(`${path}.code must exist exactly for a rejected receipt`);
  const actorId = text(input.actorId, `${path}.actorId`);
  if (!/^a1_[0-9a-f]{32}$/.test(actorId)) throw new TypeError(`${path}.actorId is not canonical`);
  const ownerToken = text(input.ownerTokenIdentifier, `${path}.ownerTokenIdentifier`);
  const ownerReplay = text(input.ownerReplayId, `${path}.ownerReplayId`);
  return {
    ...parseMemberKey({ lineage: input.lineage, groupId: input.groupId }, path),
    actorId,
    epoch: int(input.epoch, `${path}.epoch`),
    fingerprint: text(input.fingerprint, `${path}.fingerprint`),
    identityKey: deriveResearchIdentityKey(ownerToken),
    outerOwner: deriveResearchOuterOwner(ownerToken, ownerReplay),
    outcome,
    ...(code === undefined ? {} : { code }),
    available: bool(input.available, `${path}.available`),
  };
}
function parseMemberOutcome(value: unknown, path: string): MemberOutcome {
  const input = object(value, path);
  const outcome = choice(input.outcome, ["applied", "rejected"] as const, `${path}.outcome`);
  if (outcome === "applied") {
    keys(input, ["member", "outcome", "source"], path);
    return {
      member: parseMemberKey(input.member, `${path}.member`),
      outcome,
      source: choice(input.source, ["existingGroup"] as const, `${path}.source`),
    };
  }
  keys(input, ["member", "outcome", "code", "source"], path);
  return {
    member: parseMemberKey(input.member, `${path}.member`),
    outcome,
    code: choice(input.code, CLOSED_GROUP_CODES, `${path}.code`),
    source: choice(
      input.source,
      ["createdGroup", "existingGroup", "outerClaim"] as const,
      `${path}.source`,
    ),
  };
}
function parseOutcome(value: unknown, path: string): AttemptOutcome {
  const input = object(value, path);
  const status = text(input.status, `${path}.status`);
  if (status === "applied") {
    keys(input, ["status", "order"], path);
    return { status, order: list(input.order, `${path}.order`, parseMemberKey) };
  }
  if (status === "duplicate") {
    keys(input, ["status", "settlement", "code"], path);
    const settlement = choice(
      input.settlement,
      ["applied", "rejected"] as const,
      `${path}.settlement`,
    );
    const code = optionalText(input.code, `${path}.code`) as
      | GroupCode
      | "applicationRejected"
      | undefined;
    if (code !== undefined && code !== "applicationRejected" && !CLOSED_GROUP_CODES.includes(code))
      throw new TypeError(`${path}.code must be closed`);
    if ((settlement === "rejected") !== (code !== undefined))
      throw new TypeError(`${path}.code must exist exactly for a rejected duplicate`);
    return {
      status,
      settlement,
      ...(code === undefined ? {} : { code }),
    };
  }
  if (status === "outerConflict") {
    keys(input, ["status"], path);
    return { status };
  }
  if (status === "nonterminal") {
    keys(input, ["status", "cause"], path);
    return {
      status,
      cause: choice(
        input.cause,
        ["bareError", "privateAbort", "missingExternalReceipt"] as const,
        `${path}.cause`,
      ),
    };
  }
  if (status === "rejected") {
    keys(input, ["status", "scope", "code", "cause", "memberOutcomes"], path);
    const code = text(input.code, `${path}.code`) as GroupCode | "applicationRejected";
    if (code !== "applicationRejected" && !CLOSED_GROUP_CODES.includes(code as GroupCode))
      throw new TypeError(`${path}.code must be closed`);
    return {
      status,
      scope: choice(input.scope, ["outer", "bundle", "nonpersisted"] as const, `${path}.scope`),
      code,
      ...(input.cause === undefined ? {} : { cause: text(input.cause, `${path}.cause`) }),
      memberOutcomes: list(input.memberOutcomes, `${path}.memberOutcomes`, parseMemberOutcome),
    };
  }
  throw new TypeError(`${path}.status is unsupported`);
}
function parseState(value: unknown, path: string): StateSummary {
  const input = object(value, path);
  keys(
    input,
    [
      "settlements",
      "groupRows",
      "actorRows",
      "mappings",
      "tombstones",
      "activeLineages",
      "unresolvedLineages",
      "removingLineages",
      "ordinaryEffects",
    ],
    path,
  );
  return {
    settlements: int(input.settlements, `${path}.settlements`),
    groupRows: int(input.groupRows, `${path}.groupRows`),
    actorRows: int(input.actorRows, `${path}.actorRows`),
    mappings: int(input.mappings, `${path}.mappings`),
    tombstones: int(input.tombstones, `${path}.tombstones`),
    activeLineages: int(input.activeLineages, `${path}.activeLineages`),
    unresolvedLineages: int(input.unresolvedLineages, `${path}.unresolvedLineages`),
    removingLineages: int(input.removingLineages, `${path}.removingLineages`),
    ordinaryEffects: int(input.ordinaryEffects, `${path}.ordinaryEffects`),
  };
}
function parseStep(value: unknown, path: string): ResearchStep {
  const input = object(value, path);
  const type = text(input.type, `${path}.type`);
  if (type === "reopen") {
    keys(input, ["type"], path);
    return { type };
  }
  if (type === "attempt") {
    keys(input, ["type", "bundle", "authTokenIdentifier", "expected"], path);
    return {
      type,
      bundle: text(input.bundle, `${path}.bundle`),
      ...(input.authTokenIdentifier === undefined
        ? {}
        : { authTokenIdentifier: text(input.authTokenIdentifier, `${path}.authTokenIdentifier`) }),
      expected: parseOutcome(input.expected, `${path}.expected`),
    };
  }
  if (type === "acknowledgeSettlement" || type === "removeSettlement") {
    keys(input, ["type", "bundle", "expected"], path);
    return {
      type,
      bundle: text(input.bundle, `${path}.bundle`),
      expected: bool(input.expected, `${path}.expected`),
    };
  }
  if (type === "startCurrentRemoval") {
    keys(input, ["type", "lineage", "expected"], path);
    const expected = object(input.expected, `${path}.expected`);
    keys(expected, ["status"], `${path}.expected`);
    return {
      type,
      lineage: text(input.lineage, `${path}.lineage`),
      expected: {
        status: choice(
          expected.status,
          ["started", "alreadyRetired"] as const,
          `${path}.expected.status`,
        ),
      },
    };
  }
  if (type === "removeCurrentPage") {
    keys(input, ["type", "lineage", "limit", "expected"], path);
    const expected = object(input.expected, `${path}.expected`);
    keys(expected, ["deleted", "done"], `${path}.expected`);
    const limit = int(input.limit, `${path}.limit`);
    if (limit === 0) throw new TypeError(`${path}.limit must be positive`);
    return {
      type,
      lineage: text(input.lineage, `${path}.lineage`),
      limit,
      expected: {
        deleted: int(expected.deleted, `${path}.expected.deleted`),
        done: bool(expected.done, `${path}.expected.done`),
      },
    };
  }
  if (type === "removeSuperseded") {
    keys(input, ["type", "lineage", "customState", "expected"], path);
    const expected = object(input.expected, `${path}.expected`);
    keys(expected, ["status"], `${path}.expected`);
    return {
      type,
      lineage: text(input.lineage, `${path}.lineage`),
      customState: bool(input.customState, `${path}.customState`),
      expected: {
        status: choice(
          expected.status,
          ["removed", "refused", "absent"] as const,
          `${path}.expected.status`,
        ),
      },
    };
  }
  if (type === "state") {
    keys(input, ["type", "expected"], path);
    return { type, expected: parseState(input.expected, `${path}.expected`) };
  }
  throw new TypeError(`${path}.type is unsupported`);
}
function unique(values: readonly string[], path: string): void {
  const seen = new Set<string>();
  for (const value of values) {
    if (seen.has(value)) throw new TypeError(`${path} contains duplicate ${value}`);
    seen.add(value);
  }
}
function validateCase(testCase: ReplayBundleResearchCase, path: string): void {
  unique(
    testCase.initial.lineages.map(({ id }) => id),
    `${path}.lineages.id`,
  );
  unique(
    testCase.initial.lineages.map(({ key }) => key),
    `${path}.lineages.key`,
  );
  unique(
    testCase.initial.bundles.map(({ id }) => id),
    `${path}.bundles.id`,
  );
  const lineages = new Map(testCase.initial.lineages.map((lineage) => [lineage.id, lineage]));
  const bundles = new Set(testCase.initial.bundles.map(({ id }) => id));
  unique(testCase.initial.receipts.map(memberKey), `${path}.receipts.member`);
  const initialActors = new Map<string, string>();
  for (const receipt of testCase.initial.receipts) {
    const key = compositeKey(receipt.lineage, receipt.actorId);
    const existing = initialActors.get(key);
    if (existing !== undefined && existing !== receipt.identityKey)
      throw new TypeError(`${path}.receipts contains a conflicting immutable actor binding`);
    initialActors.set(key, receipt.identityKey);
  }
  for (const bundle of testCase.initial.bundles) {
    unique(bundle.members.map(memberKey), `${path}.${bundle.id}.members`);
    unique(bundle.handler.reached.map(memberKey), `${path}.${bundle.id}.handler.reached`);
    unique(
      bundle.inserts.map(({ lineage }) => lineage),
      `${path}.${bundle.id}.inserts.lineage`,
    );
    const members = new Set(bundle.members.map(memberKey));
    for (const reached of bundle.handler.reached)
      if (!members.has(memberKey(reached)))
        throw new TypeError(`${path}.${bundle.id} reaches unknown member`);
    if (
      bundle.handler.failing !== undefined &&
      !bundle.handler.reached.some((item) => memberKey(item) === memberKey(bundle.handler.failing!))
    )
      throw new TypeError(`${path}.${bundle.id} failing member was not reached`);
    if (
      bundle.handler.failing !== undefined &&
      memberKey(bundle.handler.reached.at(-1)!) !== memberKey(bundle.handler.failing)
    )
      throw new TypeError(`${path}.${bundle.id} failing member must be the last reached member`);
    for (const member of bundle.members) {
      if (!lineages.has(member.lineage))
        throw new TypeError(`${path}.${bundle.id} has unknown lineage`);
      for (const dependency of member.dependencies)
        if (!lineages.has(dependency.lineage))
          throw new TypeError(`${path}.${bundle.id} has unknown dependency lineage`);
    }
    for (const insert of bundle.inserts) {
      const lineage = lineages.get(insert.lineage);
      if (lineage?.kind !== "provisional")
        throw new TypeError(`${path}.${bundle.id} insert must name a provisional lineage`);
      if (deriveResearchProvisionalLineage(bundle.tokenIdentifier, insert) !== lineage.key)
        throw new TypeError(`${path}.${bundle.id} insert does not derive its provisional lineage`);
    }
  }
  for (const receipt of testCase.initial.receipts)
    if (!lineages.has(receipt.lineage)) throw new TypeError(`${path} receipt has unknown lineage`);
  for (const step of testCase.steps) {
    if (
      (step.type === "attempt" ||
        step.type === "acknowledgeSettlement" ||
        step.type === "removeSettlement") &&
      !bundles.has(step.bundle)
    )
      throw new TypeError(`${path} step has unknown bundle`);
    if (
      (step.type === "startCurrentRemoval" ||
        step.type === "removeCurrentPage" ||
        step.type === "removeSuperseded") &&
      !lineages.has(step.lineage)
    )
      throw new TypeError(`${path} step has unknown lineage`);
  }
}
export function parseReplayBundleResearchFixture(value: unknown): ReplayBundleResearchFixture {
  const input = object(value, "fixture");
  keys(input, ["format", "status", "cases"], "fixture");
  const cases = list(input.cases, "fixture.cases", (caseValue, path) => {
    const item = object(caseValue, path);
    keys(item, ["name", "initial", "steps"], path);
    const initial = object(item.initial, `${path}.initial`);
    keys(initial, ["lineages", "receipts", "bundles"], `${path}.initial`);
    const parsed: ReplayBundleResearchCase = {
      name: text(item.name, `${path}.name`),
      initial: {
        lineages: list(initial.lineages, `${path}.initial.lineages`, parseLineage),
        receipts: list(initial.receipts, `${path}.initial.receipts`, parseReceipt),
        bundles: list(initial.bundles, `${path}.initial.bundles`, parseBundle),
      },
      steps: list(item.steps, `${path}.steps`, parseStep),
    };
    validateCase(parsed, path);
    return parsed;
  });
  unique(
    cases.map(({ name }) => name),
    "fixture.cases.name",
  );
  return {
    format: choice(
      input.format,
      ["convex-crdt-replay-bundle-research/v3"] as const,
      "fixture.format",
    ),
    status: choice(input.status, ["non-normative-quarantined"] as const, "fixture.status"),
    cases,
  };
}

const receiptKey = compositeKey;
const actorKey = compositeKey;
type Admitted = { member: Member; existingApplied: boolean };
type Failure =
  | { kind: "nonterminal"; cause: "missingExternalReceipt" }
  | {
      kind: "terminal";
      code: GroupCode;
      cause?: string;
      source: "createdGroup" | "existingGroup" | "outerClaim";
    };

export class ReplayBundleResearchSubject {
  readonly #lineages: Map<string, Lineage>;
  readonly #bundles: Map<string, Bundle>;
  readonly #state: Durable;
  constructor(initial: ReplayBundleResearchCase["initial"], durable?: Durable) {
    this.#lineages = new Map(initial.lineages.map((lineage) => [lineage.id, lineage]));
    this.#bundles = new Map(initial.bundles.map((bundle) => [bundle.id, bundle]));
    this.#state = durable ?? {
      receipts: new Map(
        initial.receipts.map((receipt) => [
          receiptKey(this.#lineage(receipt.lineage).key, receipt.groupId),
          receipt,
        ]),
      ),
      actors: new Map(
        initial.receipts.map((receipt) => [
          actorKey(this.#lineage(receipt.lineage).key, receipt.actorId),
          receipt.identityKey,
        ]),
      ),
      settlements: new Map(),
      mappings: new Map(),
      tombstones: new Set(),
      statuses: new Map(
        initial.lineages.map((lineage) => [
          lineage.id,
          lineage.kind === "provisional" ? ("unresolved" as const) : ("active" as const),
        ]),
      ),
      superseded: new Map(
        initial.lineages.map((lineage) => [lineage.id, new Set(lineage.supersededEpochs)]),
      ),
      ordinaryEffects: 0,
    };
  }
  reopen(): ReplayBundleResearchSubject {
    const clone: Durable = {
      receipts: new Map(structuredClone([...this.#state.receipts])),
      actors: new Map(structuredClone([...this.#state.actors])),
      settlements: new Map(structuredClone([...this.#state.settlements])),
      mappings: new Map(structuredClone([...this.#state.mappings])),
      tombstones: new Set(structuredClone([...this.#state.tombstones])),
      statuses: new Map(structuredClone([...this.#state.statuses])),
      superseded: new Map([...this.#state.superseded].map(([id, epochs]) => [id, new Set(epochs)])),
      ordinaryEffects: this.#state.ordinaryEffects,
    };
    return new ReplayBundleResearchSubject(
      {
        lineages: [...this.#lineages.values()],
        receipts: [],
        bundles: [...this.#bundles.values()],
      },
      clone,
    );
  }
  state(): StateSummary {
    const statuses = [...this.#state.statuses.values()];
    return {
      settlements: this.#state.settlements.size,
      groupRows: this.#state.receipts.size,
      actorRows: this.#state.actors.size,
      mappings: this.#state.mappings.size,
      tombstones: this.#state.tombstones.size,
      activeLineages: statuses.filter((status) => status === "active").length,
      unresolvedLineages: statuses.filter((status) => status === "unresolved").length,
      removingLineages: statuses.filter((status) => status === "removing").length,
      ordinaryEffects: this.#state.ordinaryEffects,
    };
  }
  resolvedLineage(lineageId: string): string | null {
    const lineage = this.#lineage(lineageId);
    return this.#state.mappings.get(lineage.key) ?? null;
  }
  attempt(bundleId: string, authTokenIdentifier?: string): AttemptOutcome {
    const bundle = this.#bundle(bundleId);
    const token = authTokenIdentifier ?? bundle.tokenIdentifier;
    const identityKey = deriveResearchIdentityKey(token);
    const outerOwner = deriveResearchOuterOwner(token, bundle.replayId);
    const cached = this.#state.settlements.get(outerOwner);
    if (cached !== undefined) {
      if (cached.identityKey !== identityKey || cached.fingerprint !== bundle.fingerprint)
        return { status: "outerConflict" };
      return {
        status: "duplicate",
        settlement: cached.outcome,
        ...(cached.code === undefined ? {} : { code: cached.code }),
      };
    }
    const retired = bundle.members.find((member) => this.#isRetired(member.lineage));
    if (retired !== undefined)
      return {
        status: "rejected",
        scope: "nonpersisted",
        code: "staleEpoch",
        memberOutcomes: bundle.members.map((member) => ({
          member: this.#key(member),
          outcome: "rejected",
          code: member === retired ? "staleEpoch" : "bundleRejected",
          source: "outerClaim",
        })),
      };
    for (const member of bundle.members) {
      const lineage = this.#lineage(member.lineage);
      if (lineage.kind === "provisional" && this.#state.statuses.get(lineage.id) === "unresolved") {
        const insert = bundle.inserts.find((candidate) => candidate.lineage === lineage.id);
        if (insert === undefined || deriveResearchProvisionalLineage(token, insert) !== lineage.key)
          return this.#rejectApplication(bundle, identityKey, outerOwner);
      }
    }
    const admitted: Admitted[] = [];
    for (const key of bundle.handler.reached) {
      const member = bundle.members.find((candidate) => memberKey(candidate) === memberKey(key))!;
      const failure = this.#admissionFailure(member, admitted, identityKey, outerOwner);
      if (failure?.kind === "nonterminal") return { status: "nonterminal", cause: failure.cause };
      if (failure?.kind === "terminal")
        return this.#rejectTerminal(bundle, admitted, member, failure, identityKey, outerOwner);
      admitted.push({ member, existingApplied: this.#hasExactApplied(member, outerOwner) });
      if (
        bundle.handler.outcome === "semanticFailure" &&
        bundle.handler.failing !== undefined &&
        memberKey(bundle.handler.failing) === memberKey(member)
      ) {
        if (admitted.at(-1)!.existingApplied)
          throw new Error("research fixture cannot semantically fail an exact applied member");
        return this.#rejectTerminal(
          bundle,
          admitted.slice(0, -1),
          member,
          {
            kind: "terminal",
            code: bundle.handler.code!,
            ...(bundle.handler.cause === undefined ? {} : { cause: bundle.handler.cause }),
            source: "createdGroup",
          },
          identityKey,
          outerOwner,
        );
      }
    }
    if (bundle.handler.outcome === "bareError")
      return { status: "nonterminal", cause: "bareError" };
    if (bundle.handler.outcome === "privateAbortCaught")
      return { status: "nonterminal", cause: "privateAbort" };
    if (bundle.handler.outcome === "convexError")
      return this.#rejectApplication(bundle, identityKey, outerOwner);
    if (
      bundle.handler.outcome !== "ok" ||
      bundle.handler.reached.length !== bundle.members.length ||
      bundle.handler.reached.some(
        (member, index) => memberKey(member) !== memberKey(bundle.members[index]!),
      )
    )
      return this.#rejectApplication(bundle, identityKey, outerOwner);
    for (const entry of admitted)
      if (!entry.existingApplied) this.#writeApplied(entry.member, identityKey, outerOwner);
    for (const insert of bundle.inserts) {
      const lineage = this.#lineage(insert.lineage) as Extract<Lineage, { kind: "provisional" }>;
      this.#state.mappings.set(lineage.key, lineage.finalKey);
      this.#state.statuses.set(lineage.id, "active");
    }
    this.#state.ordinaryEffects += bundle.ordinaryEffects;
    this.#state.settlements.set(
      outerOwner,
      this.#settlement(bundle, identityKey, outerOwner, "applied"),
    );
    return { status: "applied", order: admitted.map(({ member }) => this.#key(member)) };
  }
  acknowledgeSettlement(bundleId: string): boolean {
    const bundle = this.#bundle(bundleId);
    const settlement = this.#state.settlements.get(
      deriveResearchOuterOwner(bundle.tokenIdentifier, bundle.replayId),
    );
    if (settlement === undefined || settlement.fingerprint !== bundle.fingerprint) return false;
    settlement.acknowledged = true;
    return true;
  }
  removeSettlement(bundleId: string): boolean {
    const bundle = this.#bundle(bundleId);
    const owner = deriveResearchOuterOwner(bundle.tokenIdentifier, bundle.replayId);
    const settlement = this.#state.settlements.get(owner);
    if (settlement?.acknowledged !== true || settlement.fingerprint !== bundle.fingerprint)
      return false;
    this.#state.settlements.delete(owner);
    return true;
  }
  startCurrentRemoval(lineageId: string): { status: "started" | "alreadyRetired" } {
    const status = this.#state.statuses.get(lineageId);
    if (status === "retired" || status === "removing") return { status: "alreadyRetired" };
    if (status !== "active") throw new Error("cannot remove an unresolved lineage");
    const lineage = this.#lineage(lineageId);
    this.#state.statuses.set(lineageId, "removing");
    this.#state.tombstones.add(lineage.key);
    return { status: "started" };
  }
  removeCurrentPage(lineageId: string, limit: number): { deleted: number; done: boolean } {
    const lineage = this.#lineage(lineageId);
    const status = this.#state.statuses.get(lineageId);
    if (status === "active" || status === "unresolved") throw new Error("removal was not started");
    let deleted = 0;
    for (const key of this.#state.receipts.keys()) {
      if (deleted === limit) break;
      if (key.startsWith(compositePrefix(lineage.key))) {
        this.#state.receipts.delete(key);
        deleted += 1;
      }
    }
    for (const key of this.#state.actors.keys()) {
      if (deleted === limit) break;
      if (key.startsWith(compositePrefix(lineage.key))) {
        this.#state.actors.delete(key);
        deleted += 1;
      }
    }
    const remaining = [...this.#state.receipts.keys(), ...this.#state.actors.keys()].some((key) =>
      key.startsWith(compositePrefix(lineage.key)),
    );
    if (!remaining) {
      this.#state.mappings.delete(lineage.key);
      this.#state.statuses.set(lineageId, "retired");
    }
    return { deleted, done: !remaining };
  }
  removeSuperseded(
    lineageId: string,
    customState: boolean,
  ): { status: "removed" | "refused" | "absent" } {
    const lineage = this.#lineage(lineageId);
    const epochs = this.#state.superseded.get(lineageId)!;
    const epoch = [...epochs].sort((left, right) => left - right)[0];
    if (epoch === undefined) return { status: "absent" };
    if (customState && !lineage.activeRestoreSelfContained) return { status: "refused" };
    epochs.delete(epoch);
    return { status: "removed" };
  }
  #admissionFailure(
    member: Member,
    admitted: readonly Admitted[],
    identityKey: string,
    outerOwner: string,
  ): Failure | undefined {
    const lineage = this.#lineage(member.lineage);
    const existing = this.#state.receipts.get(receiptKey(lineage.key, member.groupId));
    if (existing !== undefined) {
      if (
        existing.outerOwner !== outerOwner ||
        existing.fingerprint !== member.fingerprint ||
        existing.actorId !== member.actorId ||
        existing.epoch !== member.epoch
      )
        return { kind: "terminal", code: "identityConflict", source: "outerClaim" };
      if (existing.outcome === "rejected")
        return { kind: "terminal", code: existing.code!, source: "existingGroup" };
    }
    const actor = this.#state.actors.get(actorKey(lineage.key, member.actorId));
    if (actor !== undefined && actor !== identityKey)
      return { kind: "terminal", code: "identityConflict", source: "outerClaim" };
    if (existing?.outcome === "applied") return undefined;
    if (member.epoch !== lineage.epoch)
      return { kind: "terminal", code: "staleEpoch", source: "createdGroup" };
    for (const dependency of member.dependencies) {
      if (dependency.lineage !== member.lineage)
        return {
          kind: "terminal",
          code: "invalidGroup",
          cause: "crossLineageDependency",
          source: "createdGroup",
        };
      if (dependency.kind === "internal") {
        if (
          !admitted.some(({ member: candidate }) => memberKey(candidate) === memberKey(dependency))
        )
          return {
            kind: "terminal",
            code: "invalidGroup",
            cause: "internalOrderMismatch",
            source: "createdGroup",
          };
      } else {
        const receipt = this.#state.receipts.get(receiptKey(lineage.key, dependency.groupId));
        if (receipt === undefined || !receipt.available)
          return { kind: "nonterminal", cause: "missingExternalReceipt" };
        if (receipt.outcome === "rejected")
          return { kind: "terminal", code: "dependencyRejected", source: "createdGroup" };
      }
    }
    return undefined;
  }
  #rejectTerminal(
    bundle: Bundle,
    prior: readonly Admitted[],
    failing: Member,
    failure: Extract<Failure, { kind: "terminal" }>,
    identityKey: string,
    outerOwner: string,
  ): AttemptOutcome {
    const outcomes = new Map<string, MemberOutcome>();
    for (const entry of prior) {
      if (entry.existingApplied)
        outcomes.set(memberKey(entry.member), {
          member: this.#key(entry.member),
          outcome: "applied",
          source: "existingGroup",
        });
      else if (failure.source === "outerClaim")
        outcomes.set(memberKey(entry.member), {
          member: this.#key(entry.member),
          outcome: "rejected",
          code: "bundleRejected",
          source: "outerClaim",
        });
      else {
        this.#writeRejected(entry.member, "bundleRejected", identityKey, outerOwner);
        outcomes.set(memberKey(entry.member), {
          member: this.#key(entry.member),
          outcome: "rejected",
          code: "bundleRejected",
          source: "createdGroup",
        });
      }
    }
    if (failure.source === "createdGroup")
      this.#writeRejected(failing, failure.code, identityKey, outerOwner);
    outcomes.set(memberKey(failing), {
      member: this.#key(failing),
      outcome: "rejected",
      code: failure.code,
      source: failure.source,
    });
    for (const member of bundle.members)
      if (!outcomes.has(memberKey(member)))
        outcomes.set(memberKey(member), {
          member: this.#key(member),
          outcome: "rejected",
          code: "bundleRejected",
          source: "outerClaim",
        });
    this.#state.settlements.set(
      outerOwner,
      this.#settlement(bundle, identityKey, outerOwner, "rejected", failure.code),
    );
    return {
      status: "rejected",
      scope: "bundle",
      code: failure.code,
      ...(failure.cause === undefined ? {} : { cause: failure.cause }),
      memberOutcomes: bundle.members.map((member) => outcomes.get(memberKey(member))!),
    };
  }
  #rejectApplication(bundle: Bundle, identityKey: string, outerOwner: string): AttemptOutcome {
    this.#state.settlements.set(
      outerOwner,
      this.#settlement(bundle, identityKey, outerOwner, "rejected", "applicationRejected"),
    );
    return {
      status: "rejected",
      scope: "outer",
      code: "applicationRejected",
      memberOutcomes: bundle.members.map((member) => ({
        member: this.#key(member),
        outcome: "rejected",
        code: "bundleRejected",
        source: "outerClaim",
      })),
    };
  }
  #writeRejected(member: Member, code: GroupCode, identityKey: string, outerOwner: string): void {
    const lineage = this.#lineage(member.lineage);
    const key = receiptKey(lineage.key, member.groupId);
    if (!this.#state.receipts.has(key))
      this.#state.receipts.set(key, {
        ...this.#key(member),
        actorId: member.actorId,
        epoch: member.epoch,
        fingerprint: member.fingerprint,
        outerOwner,
        identityKey,
        outcome: "rejected",
        code,
        available: true,
      });
    this.#bindActor(lineage, member.actorId, identityKey);
  }
  #writeApplied(member: Member, identityKey: string, outerOwner: string): void {
    const lineage = this.#lineage(member.lineage);
    const key = receiptKey(lineage.key, member.groupId);
    if (!this.#state.receipts.has(key))
      this.#state.receipts.set(key, {
        ...this.#key(member),
        actorId: member.actorId,
        epoch: member.epoch,
        fingerprint: member.fingerprint,
        outerOwner,
        identityKey,
        outcome: "applied",
        available: true,
      });
    this.#bindActor(lineage, member.actorId, identityKey);
  }
  #bindActor(lineage: Lineage, actorId: string, identityKey: string): void {
    const key = actorKey(lineage.key, actorId);
    const existing = this.#state.actors.get(key);
    if (existing !== undefined && existing !== identityKey)
      throw new Error("research invariant: immutable actor binding overwrite");
    if (existing === undefined) this.#state.actors.set(key, identityKey);
  }
  #settlement(
    bundle: Bundle,
    identityKey: string,
    outerOwner: string,
    outcome: "applied" | "rejected",
    code?: GroupCode | "applicationRejected",
  ): Settlement {
    return {
      outerOwner,
      identityKey,
      fingerprint: bundle.fingerprint,
      claims: bundle.members.map(({ lineage, groupId, fingerprint }) => ({
        lineage,
        groupId,
        fingerprint,
      })),
      outcome,
      ...(code === undefined ? {} : { code }),
      acknowledged: false,
    };
  }
  #hasExactApplied(member: Member, outerOwner: string): boolean {
    const receipt = this.#state.receipts.get(
      receiptKey(this.#lineage(member.lineage).key, member.groupId),
    );
    return (
      receipt?.outcome === "applied" &&
      receipt.outerOwner === outerOwner &&
      receipt.fingerprint === member.fingerprint
    );
  }
  #isRetired(lineageId: string): boolean {
    const status = this.#state.statuses.get(lineageId);
    return status === "removing" || status === "retired";
  }
  #key(value: MemberKey): MemberKey {
    return { lineage: value.lineage, groupId: value.groupId };
  }
  #lineage(id: string): Lineage {
    const value = this.#lineages.get(id);
    if (value === undefined) throw new Error(`unknown lineage ${id}`);
    return value;
  }
  #bundle(id: string): Bundle {
    const value = this.#bundles.get(id);
    if (value === undefined) throw new Error(`unknown bundle ${id}`);
    return value;
  }
}
