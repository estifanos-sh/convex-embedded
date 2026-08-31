// Test-only hosted contract model. It does not execute Convex transactions and
// cannot satisfy the real-backend integration gate.
import { createHash } from "node:crypto";

export const HOSTED_GROUP_CODES = [
  "identityConflict",
  "staleEpoch",
  "limitExceeded",
  "dependencyCycle",
  "dependencyRejected",
  "dependencyExcluded",
  "invalidGroup",
  "bundleRejected",
] as const;
export type HostedGroupCode = (typeof HOSTED_GROUP_CODES)[number];

type MemberKey = { lineage: string; groupId: string };
type Fingerprint = { length: number; digest: string; bytesHex: string };
type Dependency = MemberKey & {
  kind: "internal" | "external";
  context: "current" | "restoreOrigin";
  provenance: "hosted" | "missing";
};
type Lineage =
  | {
      id: string;
      kind: "final";
      table: string;
      rowId: string;
      field: string;
      originalFieldId: string;
      epoch: number;
      state: "active";
      detached: boolean;
    }
  | {
      id: string;
      kind: "alias";
      key: string;
      epoch: 0;
      state: "unresolved" | "active";
      originalFieldId: string;
      detached: boolean;
    };
type GroupRow = MemberKey & {
  actorId: string;
  epoch: number;
  fingerprint: Fingerprint;
  outerOwner: string;
  identityKey: string;
  outcome: "applied" | "rejected";
  contexts: ("current" | "restoreOrigin")[];
  code?: HostedGroupCode;
};
type ActorRow = Pick<GroupRow, "lineage" | "actorId" | "identityKey">;
type Settlement = {
  outerOwner: string;
  fingerprint: Fingerprint;
  claims: Array<MemberKey & { actorId: string; fingerprint: Fingerprint }>;
  outcome: "applied" | "rejected";
  code?: HostedGroupCode;
};
type Insert = {
  lineage: string;
  insertOrdinal: number;
  table: string;
  field: string;
  finalKey: string;
};
type Member = MemberKey & {
  actorId: string;
  epoch: number;
  fingerprint: Fingerprint;
  dependencies: Dependency[];
};
type Handler =
  | {
      kind:
        | "success"
        | "missingDependencyCaught"
        | "bareError"
        | "forgedPrivateSignal"
        | "applicationFailure";
      reached: MemberKey[];
    }
  | {
      kind: "semanticFailure";
      reached: MemberKey[];
      failing: MemberKey;
      code: "invalidGroup" | "limitExceeded";
    };
type Bundle = {
  id: string;
  mutationId: string;
  replayId: string;
  fingerprint: Fingerprint;
  ordinaryEffects: number;
  scheduledEffects: number;
  inserts: Insert[];
  members: Member[];
  handler: Handler;
};
type StateSummary = {
  settlements: number;
  groups: number;
  actors: number;
  mappings: number;
  tombstones: number;
  activeLineages: number;
  removingLineages: number;
  ordinaryEffects: number;
};
type MemberOutcome = MemberKey & {
  outcome: "applied" | "rejected";
  code?: HostedGroupCode;
  source: "createdGroup" | "existingGroup" | "outerClaim";
};
export type HostedAttemptOutcome =
  | { status: "applied"; order: MemberKey[] }
  | { status: "duplicate"; settlement: "applied" | "rejected"; code?: HostedGroupCode }
  | { status: "outerConflict" }
  | {
      status: "nonterminal";
      cause: "missingDependency" | "unauthenticated" | "bareError" | "forgedPrivateSignal";
    }
  | {
      status: "rejected";
      scope: "outer" | "bundle" | "nonpersisted";
      code: HostedGroupCode;
      members: MemberOutcome[];
    };
export type HostedStep =
  | {
      type: "attempt";
      authenticatedAs: string;
      bundle: string;
      expected: HostedAttemptOutcome;
    }
  | {
      type: "acknowledge";
      authenticatedAs: string;
      replayId: string;
      fingerprint: Fingerprint;
      expected: { deleted: boolean };
    }
  | {
      type: "startRemoval";
      lineage: string;
      expectedEpoch: number;
      originalFieldId: string;
      expected: { status: "started" | "alreadyRemoving" | "alreadyRetired" };
    }
  | {
      type: "removePage";
      lineage: string;
      limit: number;
      expected: { deleted: number; done: boolean };
    }
  | { type: "state"; expected: StateSummary };
export type HostedCase = {
  name: string;
  initial: {
    lineages: Lineage[];
    groups: GroupRow[];
    actors: ActorRow[];
    settlements: Settlement[];
    mappings: { lineage: string; finalKey: string }[];
    ordinaryEffects: number;
    bundles: Bundle[];
  };
  steps: HostedStep[];
};
export type HostedTransactionFixture = {
  format: "convex-crdt-hosted-transaction/v2";
  status: "reference-contract";
  proof: "test-only-not-real-convex";
  identityVectors: {
    tokenIdentifier: string;
    replayId: string;
    identityKey: string;
    outerOwner: string;
  }[];
  cases: HostedCase[];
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
const boundedUtf8 = (value: string, maximum: number, path: string): Uint8Array => {
  const bytes = utf8(value);
  if (bytes.length === 0 || bytes.length > maximum)
    throw new TypeError(`${path} must contain 1..${maximum} UTF-8 bytes`);
  return bytes;
};

export function deriveHostedIdentityKey(tokenIdentifier: string): string {
  const token = boundedUtf8(tokenIdentifier, 1_024, "tokenIdentifier");
  return `ik1_${digest(utf8("convex-crdt/authenticated-identity/v1\0"), u32(token.length), token)}`;
}

export function deriveHostedOuterOwner(tokenIdentifier: string, replayId: string): string {
  const identity = Uint8Array.from(
    Buffer.from(deriveHostedIdentityKey(tokenIdentifier).slice(4), "hex"),
  );
  const replay = boundedUtf8(replayId, 128, "replayId");
  return `oo1_${digest(utf8("convex-crdt/outer-owner/v1\0"), identity, u32(replay.length), replay)}`;
}

function deriveProvisionalLineage(
  tokenIdentifier: string,
  mutationId: string,
  insert: Insert,
): string {
  const identity = Uint8Array.from(
    Buffer.from(deriveHostedIdentityKey(tokenIdentifier).slice(4), "hex"),
  );
  const mutation = boundedUtf8(mutationId, 128, "mutationId");
  const table = boundedUtf8(insert.table, 128, "table");
  const field = boundedUtf8(insert.field, 1_024, "field");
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
const exactKeys = (
  value: Record<string, unknown>,
  allowed: readonly string[],
  path: string,
): void => {
  for (const key of Object.keys(value)) {
    if (!allowed.includes(key)) throw new TypeError(`${path}.${key} is not allowed`);
  }
};
const text = (value: unknown, path: string): string => {
  if (typeof value !== "string" || value.length === 0) throw new TypeError(`${path} must be text`);
  return value;
};
const integer = (value: unknown, path: string): number => {
  if (!Number.isSafeInteger(value) || (value as number) < 0)
    throw new TypeError(`${path} must be a non-negative safe integer`);
  return value as number;
};
const boolean = (value: unknown, path: string): boolean => {
  if (typeof value !== "boolean") throw new TypeError(`${path} must be boolean`);
  return value;
};
const array = <T>(value: unknown, path: string, parse: (item: unknown, path: string) => T): T[] => {
  if (!Array.isArray(value)) throw new TypeError(`${path} must be an array`);
  return value.map((item, index) => parse(item, `${path}[${index}]`));
};
const choice = <T extends string>(value: unknown, values: readonly T[], path: string): T => {
  if (typeof value !== "string" || !values.includes(value as T))
    throw new TypeError(`${path} must be one of ${values.join(", ")}`);
  return value as T;
};
const canonical = (value: string, expression: RegExp, path: string): string => {
  if (!expression.test(value)) throw new TypeError(`${path} is not canonical`);
  return value;
};
const parseDigest = (value: unknown, path: string): string =>
  canonical(text(value, path), /^[0-9a-f]{64}$/, path);
function parseFingerprint(value: unknown, path: string): Fingerprint {
  const input = object(value, path);
  exactKeys(input, ["length", "digest", "bytesHex"], path);
  const bytesHex = canonical(
    text(input.bytesHex, `${path}.bytesHex`),
    /^(?:[0-9a-f]{2})*$/,
    `${path}.bytesHex`,
  );
  const length = integer(input.length, `${path}.length`);
  if (bytesHex.length / 2 !== length) throw new TypeError(`${path}.length does not match bytesHex`);
  const expected = digest(Uint8Array.from(Buffer.from(bytesHex, "hex")));
  const actual = parseDigest(input.digest, `${path}.digest`);
  if (actual !== expected) throw new TypeError(`${path}.digest does not match decoded bytes`);
  return { length, digest: actual, bytesHex };
}

const sameFingerprint = (left: Fingerprint, right: Fingerprint): boolean =>
  left.length === right.length && left.digest === right.digest;

function assertActorMatchesGroup(actorId: string, groupId: string, path: string): void {
  if (actorId.slice(3) !== groupId.slice(3, 35))
    throw new TypeError(`${path}.groupId actor does not match actorId`);
}
const parseIdentityKey = (value: unknown, path: string): string =>
  canonical(text(value, path), /^ik1_[0-9a-f]{64}$/, path);
const parseOwner = (value: unknown, path: string): string =>
  canonical(text(value, path), /^oo1_[0-9a-f]{64}$/, path);
const parseActor = (value: unknown, path: string): string =>
  canonical(text(value, path), /^a1_(?!0{32})[0-9a-f]{32}$/, path);
const parseGroup = (value: unknown, path: string): string =>
  canonical(text(value, path), /^g1_(?!0{32}_)[0-9a-f]{32}_[0-9a-f]{16}$/, path);
const optionalCode = (value: unknown, path: string): HostedGroupCode | undefined =>
  value === undefined ? undefined : choice(value, HOSTED_GROUP_CODES, path);

function parseMemberKey(value: unknown, path: string): MemberKey {
  const input = object(value, path);
  exactKeys(input, ["lineage", "groupId"], path);
  return {
    lineage: text(input.lineage, `${path}.lineage`),
    groupId: parseGroup(input.groupId, `${path}.groupId`),
  };
}

function parseLineage(value: unknown, path: string): Lineage {
  const input = object(value, path);
  const kind = choice(input.kind, ["final", "alias"] as const, `${path}.kind`);
  if (kind === "final") {
    exactKeys(
      input,
      ["id", "kind", "table", "rowId", "field", "originalFieldId", "epoch", "state", "detached"],
      path,
    );
    const state = choice(input.state, ["active"] as const, `${path}.state`);
    return {
      id: text(input.id, `${path}.id`),
      kind,
      table: text(input.table, `${path}.table`),
      rowId: text(input.rowId, `${path}.rowId`),
      field: text(input.field, `${path}.field`),
      originalFieldId: text(input.originalFieldId, `${path}.originalFieldId`),
      epoch: integer(input.epoch, `${path}.epoch`),
      state,
      detached: boolean(input.detached, `${path}.detached`),
    };
  }
  exactKeys(input, ["id", "kind", "key", "epoch", "state", "originalFieldId", "detached"], path);
  const epoch = integer(input.epoch, `${path}.epoch`);
  if (epoch !== 0) throw new TypeError(`${path}.epoch must be zero`);
  return {
    id: text(input.id, `${path}.id`),
    kind,
    key: canonical(text(input.key, `${path}.key`), /^pf1_[0-9a-f]{64}$/, `${path}.key`),
    epoch: 0,
    state: choice(input.state, ["unresolved", "active"] as const, `${path}.state`),
    originalFieldId: text(input.originalFieldId, `${path}.originalFieldId`),
    detached: boolean(input.detached, `${path}.detached`),
  };
}

function parseGroupRow(value: unknown, path: string): GroupRow {
  const input = object(value, path);
  exactKeys(
    input,
    [
      "lineage",
      "groupId",
      "actorId",
      "epoch",
      "fingerprint",
      "outerOwner",
      "identityKey",
      "outcome",
      "code",
      "contexts",
    ],
    path,
  );
  const outcome = choice(input.outcome, ["applied", "rejected"] as const, `${path}.outcome`);
  const code = optionalCode(input.code, `${path}.code`);
  if ((outcome === "rejected") !== (code !== undefined))
    throw new TypeError(`${path}.code must exist exactly for rejected rows`);
  const actorId = parseActor(input.actorId, `${path}.actorId`);
  const groupId = parseGroup(input.groupId, `${path}.groupId`);
  assertActorMatchesGroup(actorId, groupId, path);
  return {
    ...parseMemberKey({ lineage: input.lineage, groupId }, path),
    actorId,
    epoch: integer(input.epoch, `${path}.epoch`),
    fingerprint: parseFingerprint(input.fingerprint, `${path}.fingerprint`),
    outerOwner: parseOwner(input.outerOwner, `${path}.outerOwner`),
    identityKey: parseIdentityKey(input.identityKey, `${path}.identityKey`),
    outcome,
    contexts: array(input.contexts, `${path}.contexts`, (item, itemPath) =>
      choice(item, ["current", "restoreOrigin"] as const, itemPath),
    ),
    ...(code === undefined ? {} : { code }),
  };
}

function parseActorRow(value: unknown, path: string): ActorRow {
  const input = object(value, path);
  exactKeys(input, ["lineage", "actorId", "identityKey"], path);
  return {
    lineage: text(input.lineage, `${path}.lineage`),
    actorId: parseActor(input.actorId, `${path}.actorId`),
    identityKey: parseIdentityKey(input.identityKey, `${path}.identityKey`),
  };
}

function parseSettlement(value: unknown, path: string): Settlement {
  const input = object(value, path);
  exactKeys(input, ["outerOwner", "fingerprint", "claims", "outcome", "code"], path);
  const outcome = choice(input.outcome, ["applied", "rejected"] as const, `${path}.outcome`);
  const code = optionalCode(input.code, `${path}.code`);
  if ((outcome === "rejected") !== (code !== undefined))
    throw new TypeError(`${path}.code must exist exactly for rejected settlements`);
  return {
    outerOwner: parseOwner(input.outerOwner, `${path}.outerOwner`),
    fingerprint: parseFingerprint(input.fingerprint, `${path}.fingerprint`),
    claims: array(input.claims, `${path}.claims`, (item, itemPath) => {
      const claim = object(item, itemPath);
      exactKeys(claim, ["lineage", "groupId", "actorId", "fingerprint"], itemPath);
      const key = parseMemberKey({ lineage: claim.lineage, groupId: claim.groupId }, itemPath);
      const actorId = parseActor(claim.actorId, `${itemPath}.actorId`);
      assertActorMatchesGroup(actorId, key.groupId, itemPath);
      return {
        ...key,
        actorId,
        fingerprint: parseFingerprint(claim.fingerprint, `${itemPath}.fingerprint`),
      };
    }),
    outcome,
    ...(code === undefined ? {} : { code }),
  };
}

function parseInsert(value: unknown, path: string): Insert {
  const input = object(value, path);
  exactKeys(input, ["lineage", "insertOrdinal", "table", "field", "finalKey"], path);
  const insertOrdinal = integer(input.insertOrdinal, `${path}.insertOrdinal`);
  if (insertOrdinal > 0xffff_ffff) throw new TypeError(`${path}.insertOrdinal must fit u32`);
  return {
    lineage: text(input.lineage, `${path}.lineage`),
    insertOrdinal,
    table: text(input.table, `${path}.table`),
    field: text(input.field, `${path}.field`),
    finalKey: text(input.finalKey, `${path}.finalKey`),
  };
}

function parseMember(value: unknown, path: string): Member {
  const input = object(value, path);
  exactKeys(input, ["lineage", "groupId", "actorId", "epoch", "fingerprint", "dependencies"], path);
  const actorId = parseActor(input.actorId, `${path}.actorId`);
  const groupId = parseGroup(input.groupId, `${path}.groupId`);
  assertActorMatchesGroup(actorId, groupId, path);
  return {
    ...parseMemberKey({ lineage: input.lineage, groupId }, path),
    actorId,
    epoch: integer(input.epoch, `${path}.epoch`),
    fingerprint: parseFingerprint(input.fingerprint, `${path}.fingerprint`),
    dependencies: array(input.dependencies, `${path}.dependencies`, (item, itemPath) => {
      const dependency = object(item, itemPath);
      exactKeys(dependency, ["lineage", "groupId", "kind", "context", "provenance"], itemPath);
      return {
        ...parseMemberKey({ lineage: dependency.lineage, groupId: dependency.groupId }, itemPath),
        kind: choice(dependency.kind, ["internal", "external"] as const, `${itemPath}.kind`),
        context: choice(
          dependency.context,
          ["current", "restoreOrigin"] as const,
          `${itemPath}.context`,
        ),
        provenance: choice(
          dependency.provenance,
          ["hosted", "missing"] as const,
          `${itemPath}.provenance`,
        ),
      };
    }),
  };
}

function parseHandler(value: unknown, path: string): Handler {
  const input = object(value, path);
  const kind = choice(
    input.kind,
    [
      "success",
      "missingDependencyCaught",
      "bareError",
      "forgedPrivateSignal",
      "applicationFailure",
      "semanticFailure",
    ] as const,
    `${path}.kind`,
  );
  if (kind !== "semanticFailure") {
    exactKeys(input, ["kind", "reached"], path);
    return { kind, reached: array(input.reached, `${path}.reached`, parseMemberKey) };
  }
  exactKeys(input, ["kind", "reached", "failing", "code"], path);
  return {
    kind,
    reached: array(input.reached, `${path}.reached`, parseMemberKey),
    failing: parseMemberKey(input.failing, `${path}.failing`),
    code: choice(input.code, ["invalidGroup", "limitExceeded"] as const, `${path}.code`),
  };
}

function parseBundle(value: unknown, path: string): Bundle {
  const input = object(value, path);
  exactKeys(
    input,
    [
      "id",
      "mutationId",
      "replayId",
      "fingerprint",
      "ordinaryEffects",
      "scheduledEffects",
      "inserts",
      "members",
      "handler",
    ],
    path,
  );
  const mutationId = text(input.mutationId, `${path}.mutationId`);
  boundedUtf8(mutationId, 128, `${path}.mutationId`);
  const replayId = text(input.replayId, `${path}.replayId`);
  boundedUtf8(replayId, 128, `${path}.replayId`);
  return {
    id: text(input.id, `${path}.id`),
    mutationId,
    replayId,
    fingerprint: parseFingerprint(input.fingerprint, `${path}.fingerprint`),
    ordinaryEffects: integer(input.ordinaryEffects, `${path}.ordinaryEffects`),
    scheduledEffects:
      input.scheduledEffects === undefined
        ? 0
        : integer(input.scheduledEffects, `${path}.scheduledEffects`),
    inserts: array(input.inserts, `${path}.inserts`, parseInsert),
    members: array(input.members, `${path}.members`, parseMember),
    handler: parseHandler(input.handler, `${path}.handler`),
  };
}

function parseMemberOutcome(value: unknown, path: string): MemberOutcome {
  const input = object(value, path);
  exactKeys(input, ["lineage", "groupId", "outcome", "code", "source"], path);
  const outcome = choice(input.outcome, ["applied", "rejected"] as const, `${path}.outcome`);
  const code = optionalCode(input.code, `${path}.code`);
  if ((outcome === "rejected") !== (code !== undefined))
    throw new TypeError(`${path}.code must exist exactly for rejected member outcomes`);
  return {
    ...parseMemberKey({ lineage: input.lineage, groupId: input.groupId }, path),
    outcome,
    ...(code === undefined ? {} : { code }),
    source: choice(
      input.source,
      ["createdGroup", "existingGroup", "outerClaim"] as const,
      `${path}.source`,
    ),
  };
}

function parseAttemptOutcome(value: unknown, path: string): HostedAttemptOutcome {
  const input = object(value, path);
  const status = choice(
    input.status,
    ["applied", "duplicate", "outerConflict", "nonterminal", "rejected"] as const,
    `${path}.status`,
  );
  if (status === "applied") {
    exactKeys(input, ["status", "order"], path);
    return { status, order: array(input.order, `${path}.order`, parseMemberKey) };
  }
  if (status === "duplicate") {
    exactKeys(input, ["status", "settlement", "code"], path);
    const settlement = choice(
      input.settlement,
      ["applied", "rejected"] as const,
      `${path}.settlement`,
    );
    const code = optionalCode(input.code, `${path}.code`);
    if ((settlement === "rejected") !== (code !== undefined))
      throw new TypeError(`${path}.code must exist exactly for rejected duplicate`);
    return { status, settlement, ...(code === undefined ? {} : { code }) };
  }
  if (status === "outerConflict") {
    exactKeys(input, ["status"], path);
    return { status };
  }
  if (status === "nonterminal") {
    exactKeys(input, ["status", "cause"], path);
    return {
      status,
      cause: choice(
        input.cause,
        ["missingDependency", "unauthenticated", "bareError", "forgedPrivateSignal"] as const,
        `${path}.cause`,
      ),
    };
  }
  exactKeys(input, ["status", "scope", "code", "members"], path);
  return {
    status,
    scope: choice(input.scope, ["outer", "bundle", "nonpersisted"] as const, `${path}.scope`),
    code: choice(input.code, HOSTED_GROUP_CODES, `${path}.code`),
    members: array(input.members, `${path}.members`, parseMemberOutcome),
  };
}

function parseState(value: unknown, path: string): StateSummary {
  const input = object(value, path);
  const names = [
    "settlements",
    "groups",
    "actors",
    "mappings",
    "tombstones",
    "activeLineages",
    "removingLineages",
    "ordinaryEffects",
  ] as const;
  exactKeys(input, names, path);
  return Object.fromEntries(
    names.map((name) => [name, integer(input[name], `${path}.${name}`)]),
  ) as StateSummary;
}

function parseStep(value: unknown, path: string): HostedStep {
  const input = object(value, path);
  const type = choice(
    input.type,
    ["attempt", "acknowledge", "startRemoval", "removePage", "state"] as const,
    `${path}.type`,
  );
  if (type === "attempt") {
    exactKeys(input, ["type", "authenticatedAs", "bundle", "expected"], path);
    const authenticatedAs = text(input.authenticatedAs, `${path}.authenticatedAs`);
    boundedUtf8(authenticatedAs, 1_024, `${path}.authenticatedAs`);
    return {
      type,
      authenticatedAs,
      bundle: text(input.bundle, `${path}.bundle`),
      expected: parseAttemptOutcome(input.expected, `${path}.expected`),
    };
  }
  if (type === "acknowledge") {
    exactKeys(input, ["type", "authenticatedAs", "replayId", "fingerprint", "expected"], path);
    const authenticatedAs = text(input.authenticatedAs, `${path}.authenticatedAs`);
    boundedUtf8(authenticatedAs, 1_024, `${path}.authenticatedAs`);
    const expected = object(input.expected, `${path}.expected`);
    exactKeys(expected, ["deleted"], `${path}.expected`);
    const replayId = text(input.replayId, `${path}.replayId`);
    boundedUtf8(replayId, 128, `${path}.replayId`);
    return {
      type,
      authenticatedAs,
      replayId,
      fingerprint: parseFingerprint(input.fingerprint, `${path}.fingerprint`),
      expected: { deleted: boolean(expected.deleted, `${path}.expected.deleted`) },
    };
  }
  if (type === "startRemoval") {
    exactKeys(input, ["type", "lineage", "expectedEpoch", "originalFieldId", "expected"], path);
    const expected = object(input.expected, `${path}.expected`);
    exactKeys(expected, ["status"], `${path}.expected`);
    return {
      type,
      lineage: text(input.lineage, `${path}.lineage`),
      expectedEpoch: integer(input.expectedEpoch, `${path}.expectedEpoch`),
      originalFieldId: text(input.originalFieldId, `${path}.originalFieldId`),
      expected: {
        status: choice(
          expected.status,
          ["started", "alreadyRemoving", "alreadyRetired"] as const,
          `${path}.expected.status`,
        ),
      },
    };
  }
  if (type === "removePage") {
    exactKeys(input, ["type", "lineage", "limit", "expected"], path);
    const expected = object(input.expected, `${path}.expected`);
    exactKeys(expected, ["deleted", "done"], `${path}.expected`);
    const limit = integer(input.limit, `${path}.limit`);
    if (limit === 0 || limit > 64) throw new TypeError(`${path}.limit must be in 1..64`);
    return {
      type,
      lineage: text(input.lineage, `${path}.lineage`),
      limit,
      expected: {
        deleted: integer(expected.deleted, `${path}.expected.deleted`),
        done: boolean(expected.done, `${path}.expected.done`),
      },
    };
  }
  exactKeys(input, ["type", "expected"], path);
  return { type, expected: parseState(input.expected, `${path}.expected`) };
}

function parseCase(value: unknown, path: string): HostedCase {
  const input = object(value, path);
  exactKeys(input, ["name", "initial", "steps"], path);
  const initial = object(input.initial, `${path}.initial`);
  exactKeys(
    initial,
    ["lineages", "groups", "actors", "settlements", "mappings", "ordinaryEffects", "bundles"],
    `${path}.initial`,
  );
  const mappings = array(initial.mappings, `${path}.initial.mappings`, (item, itemPath) => {
    const mapping = object(item, itemPath);
    exactKeys(mapping, ["lineage", "finalKey"], itemPath);
    return {
      lineage: text(mapping.lineage, `${itemPath}.lineage`),
      finalKey: text(mapping.finalKey, `${itemPath}.finalKey`),
    };
  });
  const result: HostedCase = {
    name: text(input.name, `${path}.name`),
    initial: {
      lineages: array(initial.lineages, `${path}.initial.lineages`, parseLineage),
      groups: array(initial.groups, `${path}.initial.groups`, parseGroupRow),
      actors: array(initial.actors, `${path}.initial.actors`, parseActorRow),
      settlements: array(initial.settlements, `${path}.initial.settlements`, parseSettlement),
      mappings,
      ordinaryEffects: integer(initial.ordinaryEffects, `${path}.initial.ordinaryEffects`),
      bundles: array(initial.bundles, `${path}.initial.bundles`, parseBundle),
    },
    steps: array(input.steps, `${path}.steps`, parseStep),
  };
  validateCase(result, path);
  return result;
}

function unique(values: readonly string[], path: string): void {
  if (new Set(values).size !== values.length) throw new TypeError(`${path} must be unique`);
}

function validateCase(testCase: HostedCase, path: string): void {
  const lineages = new Map(testCase.initial.lineages.map((lineage) => [lineage.id, lineage]));
  unique(
    testCase.initial.lineages.map(({ id }) => id),
    `${path}.initial.lineages[].id`,
  );
  const canonicalLineage = (id: string): string => {
    const lineage = lineages.get(id);
    if (lineage === undefined) throw new TypeError(`${path} names unknown lineage ${id}`);
    return lineage.kind === "alias"
      ? JSON.stringify(["alias", lineage.key])
      : JSON.stringify(["final", lineage.table, lineage.rowId, lineage.field]);
  };
  unique(
    testCase.initial.lineages.map(({ id }) => canonicalLineage(id)),
    `${path}.initial.lineages canonical keys`,
  );
  unique(
    testCase.initial.bundles.map(({ id }) => id),
    `${path}.initial.bundles[].id`,
  );
  for (const bundle of testCase.initial.bundles) {
    unique(
      bundle.members.map((member) => composite(canonicalLineage(member.lineage), member.groupId)),
      `${path}.bundle(${bundle.id}).members`,
    );
    if (bundle.handler.reached.length > bundle.members.length)
      throw new TypeError(`${path}.bundle(${bundle.id}) reaches too many members`);
    for (const [index, reached] of bundle.handler.reached.entries()) {
      if (memberKey(reached) !== memberKey(bundle.members[index]!))
        throw new TypeError(`${path}.bundle(${bundle.id}) handler order differs from member order`);
    }
    for (const member of bundle.members) {
      canonicalLineage(member.lineage);
      for (const dependency of member.dependencies) canonicalLineage(dependency.lineage);
    }
    const attempts = testCase.steps.filter(
      (step): step is Extract<HostedStep, { type: "attempt" }> =>
        step.type === "attempt" && step.bundle === bundle.id,
    );
    for (const insert of bundle.inserts) {
      const lineage = lineages.get(insert.lineage);
      if (
        lineage?.kind !== "alias" ||
        attempts.length === 0 ||
        attempts.some(
          (step) =>
            deriveProvisionalLineage(step.authenticatedAs, bundle.mutationId, insert) !==
            lineage.key,
        )
      )
        throw new TypeError(`${path}.bundle(${bundle.id}) insert does not derive its alias`);
    }
  }
  unique(
    testCase.initial.groups.map((group) =>
      composite(canonicalLineage(group.lineage), group.groupId),
    ),
    `${path}.initial.groups`,
  );
  unique(
    testCase.initial.actors.map((actor) =>
      composite(canonicalLineage(actor.lineage), actor.actorId),
    ),
    `${path}.initial.actors`,
  );
  unique(
    testCase.initial.mappings.map((mapping) => canonicalLineage(mapping.lineage)),
    `${path}.initial.mappings`,
  );
  for (const mapping of testCase.initial.mappings) {
    if (lineages.get(mapping.lineage)?.kind !== "alias")
      throw new TypeError(`${path}.initial.mappings must name alias lineages`);
  }
  const actorBindings = new Map(
    testCase.initial.actors.map((actor) => [
      composite(canonicalLineage(actor.lineage), actor.actorId),
      actor.identityKey,
    ]),
  );
  for (const group of testCase.initial.groups) {
    const binding = actorBindings.get(composite(canonicalLineage(group.lineage), group.actorId));
    if (binding !== group.identityKey)
      throw new TypeError(`${path}.initial.groups has no matching immutable actor binding`);
  }
  for (const settlement of testCase.initial.settlements)
    unique(
      settlement.claims.map((claim) => composite(canonicalLineage(claim.lineage), claim.groupId)),
      `${path}.initial.settlements claims`,
    );
  unique(
    testCase.initial.settlements.map(({ outerOwner }) => outerOwner),
    `${path}.initial.settlements outerOwner`,
  );
  for (const lineage of testCase.initial.lineages) {
    const expectedPreimage =
      lineage.kind === "alias"
        ? `provisional/${lineage.key}`
        : `${lineage.table}/${lineage.rowId}/${lineage.field}`;
    if (lineage.originalFieldId !== expectedPreimage)
      throw new TypeError(`${path}.initial.lineages originalFieldId is not canonical`);
  }
  for (const step of testCase.steps) {
    if (step.type === "attempt" && !testCase.initial.bundles.some(({ id }) => id === step.bundle))
      throw new TypeError(`${path}.steps names unknown bundle`);
    if (step.type === "startRemoval") {
      const lineage = lineages.get(step.lineage);
      if (
        lineage === undefined ||
        !lineage.detached ||
        lineage.epoch !== step.expectedEpoch ||
        lineage.originalFieldId !== step.originalFieldId
      )
        throw new TypeError(`${path}.steps removal guard does not match retained lineage`);
    }
    if (step.type === "removePage") canonicalLineage(step.lineage);
  }
}

export function parseHostedTransactionFixture(value: unknown): HostedTransactionFixture {
  const input = object(value, "fixture");
  exactKeys(input, ["format", "status", "proof", "identityVectors", "cases"], "fixture");
  const format = choice(
    input.format,
    ["convex-crdt-hosted-transaction/v2"] as const,
    "fixture.format",
  );
  const status = choice(input.status, ["reference-contract"] as const, "fixture.status");
  const proof = choice(input.proof, ["test-only-not-real-convex"] as const, "fixture.proof");
  const identityVectors = array(input.identityVectors, "fixture.identityVectors", (item, path) => {
    const vector = object(item, path);
    exactKeys(vector, ["tokenIdentifier", "replayId", "identityKey", "outerOwner"], path);
    const result = {
      tokenIdentifier: text(vector.tokenIdentifier, `${path}.tokenIdentifier`),
      replayId: text(vector.replayId, `${path}.replayId`),
      identityKey: parseIdentityKey(vector.identityKey, `${path}.identityKey`),
      outerOwner: parseOwner(vector.outerOwner, `${path}.outerOwner`),
    };
    if (deriveHostedIdentityKey(result.tokenIdentifier) !== result.identityKey)
      throw new TypeError(`${path}.identityKey does not match tokenIdentifier`);
    if (deriveHostedOuterOwner(result.tokenIdentifier, result.replayId) !== result.outerOwner)
      throw new TypeError(`${path}.outerOwner does not match authenticated identity and replayId`);
    return result;
  });
  const cases = array(input.cases, "fixture.cases", parseCase);
  unique(
    cases.map(({ name }) => name),
    "fixture.cases[].name",
  );
  return { format, status, proof, identityVectors, cases };
}

const composite = (left: string, right: string): string => JSON.stringify([left, right]);
const memberKey = (member: MemberKey): string => composite(member.lineage, member.groupId);

export class HostedTransactionSubject {
  readonly #lineages: Map<string, Lineage & { runtimeState?: "removing" | "retired" }>;
  #groups: Map<string, GroupRow>;
  #actors: Map<string, ActorRow>;
  readonly #settlements: Map<string, Settlement>;
  readonly #mappings: Map<string, string>;
  readonly #tombstones = new Map<string, string>();
  readonly #bundles: Map<string, Bundle>;
  #ordinaryEffects: number;
  #scheduledEffects = 0;

  constructor(testCase: HostedCase) {
    this.#lineages = new Map(
      testCase.initial.lineages.map((value) => [value.id, structuredClone(value)]),
    );
    this.#groups = new Map(
      testCase.initial.groups.map((value) => [
        this.#storedMemberKey(value),
        structuredClone(value),
      ]),
    );
    this.#actors = new Map(
      testCase.initial.actors.map((value) => [
        composite(this.#lineageKey(value.lineage), value.actorId),
        structuredClone(value),
      ]),
    );
    this.#settlements = new Map(
      testCase.initial.settlements.map((value) => [value.outerOwner, structuredClone(value)]),
    );
    this.#mappings = new Map(
      testCase.initial.mappings.map(({ lineage, finalKey }) => [
        this.#lineageKey(lineage),
        finalKey,
      ]),
    );
    this.#bundles = new Map(testCase.initial.bundles.map((value) => [value.id, value]));
    this.#ordinaryEffects = testCase.initial.ordinaryEffects;
  }

  attempt(bundleId: string, authenticatedAs: string | null): HostedAttemptOutcome {
    const bundle = this.#bundles.get(bundleId);
    if (bundle === undefined) throw new Error(`unknown bundle ${bundleId}`);
    if (authenticatedAs === null) return { status: "nonterminal", cause: "unauthenticated" };
    const identityKey = deriveHostedIdentityKey(authenticatedAs);
    const outerOwner = deriveHostedOuterOwner(authenticatedAs, bundle.replayId);
    const settled = this.#settlements.get(outerOwner);
    if (settled !== undefined) {
      if (
        !sameFingerprint(settled.fingerprint, bundle.fingerprint) ||
        !sameClaims(settled.claims, bundle.members)
      )
        return { status: "outerConflict" };
      return {
        status: "duplicate",
        settlement: settled.outcome,
        ...(settled.code === undefined ? {} : { code: settled.code }),
      };
    }

    const groups = new Map(this.#groups);
    const actors = new Map(this.#actors);
    const mappings = new Map(this.#mappings);
    const admissions: Array<{ member: Member; existing?: GroupRow }> = [];
    for (const [index, reached] of bundle.handler.reached.entries()) {
      const member = bundle.members[index];
      if (member === undefined || memberKey(reached) !== memberKey(member))
        return this.#outerReject(bundle, outerOwner, "invalidGroup");
      const lineageKey = this.#lineageKey(member.lineage);
      const lineage = this.#lineages.get(member.lineage)!;
      if (this.#tombstones.has(lineageKey)) return this.#nonpersistedStale(bundle, index);

      if (lineage.kind === "alias") {
        const insert = bundle.inserts.find((candidate) => candidate.lineage === member.lineage);
        const mapped = mappings.get(lineageKey);
        if (insert !== undefined) {
          if (deriveProvisionalLineage(authenticatedAs, bundle.mutationId, insert) !== lineage.key)
            return this.#outerReject(bundle, outerOwner, "invalidGroup");
          if (mapped !== undefined && mapped !== insert.finalKey)
            return this.#outerReject(bundle, outerOwner, "identityConflict");
          mappings.set(lineageKey, insert.finalKey);
        } else if (mapped === undefined) {
          return this.#outerReject(bundle, outerOwner, "invalidGroup");
        }
      }

      const key = composite(lineageKey, member.groupId);
      const existing = groups.get(key);
      if (existing !== undefined) {
        const binding = actors.get(composite(lineageKey, member.actorId));
        if (
          binding === undefined ||
          binding.identityKey !== existing.identityKey ||
          binding.identityKey !== identityKey
        )
          return this.#outerReject(bundle, outerOwner, "identityConflict");
        if (
          !sameFingerprint(existing.fingerprint, member.fingerprint) ||
          existing.outerOwner !== outerOwner ||
          existing.actorId !== member.actorId
        )
          return this.#outerReject(bundle, outerOwner, "identityConflict");
        admissions.push({ member, existing });
        if (existing.outcome === "rejected")
          return this.#terminalFromAdmission(
            bundle,
            admissions,
            actors,
            groups,
            outerOwner,
            existing.code!,
            index,
          );
        continue;
      }
      const actorKey = composite(lineageKey, member.actorId);
      const binding = actors.get(actorKey);
      if (binding !== undefined && binding.identityKey !== identityKey)
        return this.#outerReject(bundle, outerOwner, "identityConflict");
      actors.set(actorKey, { lineage: member.lineage, actorId: member.actorId, identityKey });
      admissions.push({ member });
      if (member.epoch !== lineage.epoch)
        return this.#terminalFromAdmission(
          bundle,
          admissions,
          actors,
          groups,
          outerOwner,
          "staleEpoch",
          index,
        );

      for (const dependency of member.dependencies) {
        if (this.#lineageKey(dependency.lineage) !== lineageKey)
          return this.#terminalFromAdmission(
            bundle,
            admissions,
            actors,
            groups,
            outerOwner,
            "invalidGroup",
            index,
          );
        const dependencyKey = composite(lineageKey, dependency.groupId);
        const priorIndex = bundle.members.findIndex(
          (candidate) => this.#storedMemberKey(candidate) === dependencyKey,
        );
        if (dependency.kind === "internal") {
          if (priorIndex < 0 || priorIndex >= index)
            return this.#terminalFromAdmission(
              bundle,
              admissions,
              actors,
              groups,
              outerOwner,
              "dependencyCycle",
              index,
            );
          continue;
        }
        const receipt = groups.get(dependencyKey);
        if (dependency.provenance !== "hosted" || receipt === undefined)
          return { status: "nonterminal", cause: "missingDependency" };
        if (receipt.outcome === "rejected")
          return this.#terminalFromAdmission(
            bundle,
            admissions,
            actors,
            groups,
            outerOwner,
            "dependencyRejected",
            index,
          );
        if (!receipt.contexts.includes(dependency.context))
          return this.#terminalFromAdmission(
            bundle,
            admissions,
            actors,
            groups,
            outerOwner,
            "dependencyExcluded",
            index,
          );
      }
    }

    if (
      bundle.handler.kind === "missingDependencyCaught" ||
      bundle.handler.kind === "forgedPrivateSignal"
    )
      return { status: "nonterminal", cause: "forgedPrivateSignal" };
    if (bundle.handler.kind === "bareError") return { status: "nonterminal", cause: "bareError" };
    if (bundle.handler.kind === "applicationFailure")
      return this.#outerReject(bundle, outerOwner, "invalidGroup");
    if (bundle.handler.kind === "semanticFailure") {
      const failingIndex = bundle.handler.reached.length - 1;
      if (
        failingIndex < 0 ||
        memberKey(bundle.handler.failing) !== memberKey(bundle.handler.reached[failingIndex]!)
      )
        return this.#outerReject(bundle, outerOwner, "invalidGroup");
      return this.#terminalFromAdmission(
        bundle,
        admissions,
        actors,
        groups,
        outerOwner,
        bundle.handler.code,
        failingIndex,
      );
    }
    if (bundle.handler.reached.length !== bundle.members.length)
      return this.#outerReject(bundle, outerOwner, "invalidGroup");

    for (const { member, existing } of admissions) {
      if (existing !== undefined) continue;
      const lineageKey = this.#lineageKey(member.lineage);
      const actorKey = composite(lineageKey, member.actorId);
      actors.set(actorKey, { lineage: member.lineage, actorId: member.actorId, identityKey });
      groups.set(composite(lineageKey, member.groupId), {
        ...candidateKey(member),
        actorId: member.actorId,
        epoch: member.epoch,
        fingerprint: member.fingerprint,
        outerOwner,
        identityKey,
        outcome: "applied",
        contexts: ["current", "restoreOrigin"],
      });
    }
    for (const insert of bundle.inserts) {
      const lineage = this.#lineages.get(insert.lineage);
      if (lineage?.kind === "alias") lineage.state = "active";
    }
    this.#groups = groups;
    this.#actors = actors;
    this.#mappings.clear();
    for (const [key, value] of mappings) this.#mappings.set(key, value);
    this.#ordinaryEffects += bundle.ordinaryEffects;
    this.#scheduledEffects += bundle.scheduledEffects;
    this.#settlements.set(outerOwner, {
      outerOwner,
      fingerprint: structuredClone(bundle.fingerprint),
      claims: claimsOf(bundle),
      outcome: "applied",
    });
    return { status: "applied", order: bundle.members.map(candidateKey) };
  }

  acknowledge(
    tokenIdentifier: string,
    replayId: string,
    fingerprint: Fingerprint,
  ): { deleted: boolean } {
    const owner = deriveHostedOuterOwner(tokenIdentifier, replayId);
    const settlement = this.#settlements.get(owner);
    if (settlement === undefined || !sameFingerprint(settlement.fingerprint, fingerprint))
      return { deleted: false };
    this.#settlements.delete(owner);
    return { deleted: true };
  }

  startRemoval(
    lineageId: string,
    expectedEpoch: number,
    originalFieldId: string,
  ): {
    status: "started" | "alreadyRemoving" | "alreadyRetired";
  } {
    const lineage = this.#lineages.get(lineageId);
    if (lineage === undefined) throw new Error(`unknown lineage ${lineageId}`);
    if (
      !lineage.detached ||
      lineage.epoch !== expectedEpoch ||
      lineage.originalFieldId !== originalFieldId
    )
      throw new Error(`lineage ${lineageId} removal precondition failed`);
    if (lineage.runtimeState === "removing") return { status: "alreadyRemoving" };
    if (lineage.runtimeState === "retired") return { status: "alreadyRetired" };
    lineage.runtimeState = "removing";
    this.#tombstones.set(this.#lineageKey(lineageId), originalFieldId);
    return { status: "started" };
  }

  removePage(lineageId: string, limit: number): { deleted: number; done: boolean } {
    if (!Number.isSafeInteger(limit) || limit < 1 || limit > 64)
      throw new RangeError("removal page limit must be in 1..64");
    const lineage = this.#lineages.get(lineageId);
    if (lineage?.runtimeState === undefined)
      throw new Error(`lineage ${lineageId} is not removing`);
    if (lineage.runtimeState === "retired") return { deleted: 0, done: true };
    let deleted = 0;
    while (deleted < limit) {
      const canonical = this.#lineageKey(lineageId);
      const group = [...this.#groups].find(([key]) => JSON.parse(key)[0] === canonical);
      if (group !== undefined) {
        this.#groups.delete(group[0]);
        deleted += 1;
        continue;
      }
      const actor = [...this.#actors].find(([key]) => JSON.parse(key)[0] === canonical);
      if (actor !== undefined) {
        this.#actors.delete(actor[0]);
        deleted += 1;
        continue;
      }
      if (this.#mappings.delete(canonical)) {
        deleted += 1;
        continue;
      }
      lineage.runtimeState = "retired";
      deleted += 1;
      break;
    }
    return { deleted, done: lineage.runtimeState === "retired" };
  }

  state(): StateSummary {
    return {
      settlements: this.#settlements.size,
      groups: this.#groups.size,
      actors: this.#actors.size,
      mappings: this.#mappings.size,
      tombstones: this.#tombstones.size,
      activeLineages: [...this.#lineages.values()].filter(
        (lineage) => lineage.runtimeState === undefined && lineage.state === "active",
      ).length,
      removingLineages: [...this.#lineages.values()].filter(
        (lineage) => lineage.runtimeState === "removing",
      ).length,
      ordinaryEffects: this.#ordinaryEffects,
    };
  }

  scheduledEffects(): number {
    return this.#scheduledEffects;
  }

  #terminalFromAdmission(
    bundle: Bundle,
    admissions: Array<{ member: Member; existing?: GroupRow }>,
    actors: Map<string, ActorRow>,
    groups: Map<string, GroupRow>,
    outerOwner: string,
    code: HostedGroupCode,
    failingIndex: number,
  ): HostedAttemptOutcome {
    const outcomes: MemberOutcome[] = [];
    for (const [index, member] of bundle.members.entries()) {
      const admission = admissions[index];
      if (admission === undefined) {
        outcomes.push({
          ...candidateKey(member),
          outcome: "rejected",
          code: "bundleRejected",
          source: "outerClaim",
        });
        continue;
      }
      if (admission.existing !== undefined) {
        const existing = admission.existing;
        outcomes.push({
          ...candidateKey(member),
          outcome: existing.outcome,
          ...(existing.code === undefined ? {} : { code: existing.code }),
          source: "existingGroup",
        });
        continue;
      }
      const memberCode = index === failingIndex ? code : "bundleRejected";
      groups.set(this.#storedMemberKey(member), {
        ...candidateKey(member),
        actorId: member.actorId,
        epoch: member.epoch,
        fingerprint: structuredClone(member.fingerprint),
        outerOwner,
        identityKey: actors.get(composite(this.#lineageKey(member.lineage), member.actorId))!
          .identityKey,
        outcome: "rejected",
        code: memberCode,
        contexts: ["current", "restoreOrigin"],
      });
      outcomes.push({
        ...candidateKey(member),
        outcome: "rejected",
        code: memberCode,
        source: "createdGroup",
      });
    }
    this.#groups = groups;
    this.#actors = actors;
    this.#settlements.set(outerOwner, {
      outerOwner,
      fingerprint: structuredClone(bundle.fingerprint),
      claims: claimsOf(bundle),
      outcome: "rejected",
      code,
    });
    return { status: "rejected", scope: "bundle", code, members: outcomes };
  }

  #outerReject(bundle: Bundle, outerOwner: string, code: HostedGroupCode): HostedAttemptOutcome {
    this.#settlements.set(outerOwner, {
      outerOwner,
      fingerprint: structuredClone(bundle.fingerprint),
      claims: claimsOf(bundle),
      outcome: "rejected",
      code,
    });
    return {
      status: "rejected",
      scope: "outer",
      code,
      members: bundle.members.map((member, index) => ({
        ...candidateKey(member),
        outcome: "rejected",
        code: index === 0 ? code : "bundleRejected",
        source: "outerClaim",
      })),
    };
  }

  #nonpersistedStale(bundle: Bundle, failingIndex: number): HostedAttemptOutcome {
    return {
      status: "rejected",
      scope: "nonpersisted",
      code: "staleEpoch",
      members: bundle.members.map((member, index) => ({
        ...candidateKey(member),
        outcome: "rejected",
        code: index === failingIndex ? "staleEpoch" : "bundleRejected",
        source: "outerClaim",
      })),
    };
  }

  #lineageKey(lineageId: string): string {
    const lineage = this.#lineages.get(lineageId);
    if (lineage === undefined) throw new Error(`unknown lineage ${lineageId}`);
    return lineage.kind === "alias"
      ? JSON.stringify(["alias", lineage.key])
      : JSON.stringify(["final", lineage.table, lineage.rowId, lineage.field]);
  }

  #storedMemberKey(member: MemberKey): string {
    return composite(this.#lineageKey(member.lineage), member.groupId);
  }
}

function claimsOf(bundle: Bundle): Settlement["claims"] {
  return bundle.members.map((member) => ({
    ...candidateKey(member),
    actorId: member.actorId,
    fingerprint: structuredClone(member.fingerprint),
  }));
}

function sameClaims(claims: Settlement["claims"], members: Member[]): boolean {
  return (
    claims.length === members.length &&
    claims.every((claim, index) => {
      const member = members[index]!;
      return (
        memberKey(claim) === memberKey(member) &&
        claim.actorId === member.actorId &&
        sameFingerprint(claim.fingerprint, member.fingerprint)
      );
    })
  );
}

function candidateKey(member: MemberKey): MemberKey {
  return { lineage: member.lineage, groupId: member.groupId };
}
