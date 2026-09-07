import { createHash } from "node:crypto";

import { deriveRegisterState, type RegisterFact } from "./native-page-codec.js";

const DOMAIN_CAPSULE = new TextEncoder().encode("convex-crdt/normalized-capsule/v1\0");
const DOMAIN_CONTEXT = new TextEncoder().encode("convex-crdt-context/v1");
const DOMAIN_ENTRY = new TextEncoder().encode("convex-crdt/feed-entry/v1\0");
const DOMAIN_STEP = new TextEncoder().encode("convex-crdt/feed-prefix/step/v1\0");
const MAX_U64 = 18_446_744_073_709_551_615n;
const MAX_I64 = 9_223_372_036_854_775_807n;

type Json = Record<string, unknown>;
type FieldLineage =
  | { kind: "final"; table: string; hostedRowId: string; field: string }
  | { kind: "provisional"; digestHex: string };
type NodeRef = { family: string; codec: number; canonicalLength: number; rootHash: string };
type ClockLeaf = { actor: string; counter: bigint; height: bigint };
type Prefix = {
  throughCommitTs: string | null;
  entryCount: string;
  prefixDigest: string;
  clockLeaves: ClockLeaf[];
  contextRoot: string;
  stateRoot: NodeRef;
  pageDirectoryRoot: NodeRef;
  orderDirectoryRoot: NodeRef;
};
type Capsule = NodeRef & { bytesHex: string };
type Settlement = {
  outerOwnerHex: string;
  causalHeight: string;
  authorContextRootHex: string;
  canonicalGroupLength: number;
  groupFingerprintHex: string;
  disposition: "applied" | "invalidGroup";
  appliedKind: "ordinary" | null;
  factPayloadHex: string;
};
type Member = {
  groupIdHex: string;
  settlement: Settlement;
  capsule: Capsule;
};
type FeedEntry = {
  committedAt: string;
  outerOwnerHex: string;
  entryDigest: string;
  members: Member[];
};
type Claim = {
  upperCommitTs: string;
  pageEntryCount: number;
  entries: { entryDigest: string; capsuleDigests: string[] }[];
  result: Omit<Prefix, "throughCommitTs" | "clockLeaves">;
};
type ReceiptCase = {
  name: string;
  lineage: FieldLineage;
  epoch: string;
  initial: Prefix;
  initialRegisterFacts: RegisterFact[];
  feed: FeedEntry[];
  claims: Record<string, Claim>;
  attempts: {
    claim: string;
    fault: "none" | "beforePublication" | "afterPublicationResponseLost" | "claimCount";
    expectedOutcome:
      | "advanced"
      | "claimMismatch"
      | "crashedBeforePublication"
      | "duplicate"
      | "lostResponse";
  }[];
  expectedFinal: Pick<Prefix, "throughCommitTs" | "entryCount" | "prefixDigest" | "contextRoot">;
};

type FieldAddress = { table: string; rowId: string; field: string };

export type ReceiptProof = {
  limits: {
    feedEntriesPerReceipt: number;
    feedMembersPerReceipt: number;
    appliedActorsPerReceipt: number;
    decodedCapsuleBytesPerReceipt: number;
    clockPatriciaNodesPerReceipt: number;
    clockSemanticHashWorkPerReceipt: number;
  };
  cases: ReceiptCase[];
};

type AdmissionCall = {
  type: "admission";
  field: FieldAddress;
  epoch: string;
  actor: string;
  counter: string;
  height: string;
  replica: string;
  group: string;
  plainRowWrite: boolean;
};
type RestoreCall = { type: "restore"; field: FieldAddress; fromEpoch: string; toEpoch: string };
type CheckpointCall = { type: "checkpoint"; field: FieldAddress; epoch: string; replica: string };
type OccCall = AdmissionCall | RestoreCall | CheckpointCall;
type OccClock = { field: FieldAddress; epoch: string; leaves: ClockLeaf[] };
type OccTransaction = { id: string; initialClocks: OccClock[]; calls: OccCall[] };
export type OccCases = {
  clockNodeHashWorkPerAppliedMemberUpperBound: number;
  maximumReceiptAppliedActors: number;
  maximumClockNodeHashWorkPerReceipt: number;
  transactions: OccTransaction[];
  comparisons: { left: string; right: string; expectedConflicts: string[] }[];
  expectedMultiFieldFeedWrites: string[];
};

export type CommitTsWitness = {
  status: "requires-real-deployment";
  convexVersion: "1.45.0";
  waves: [number, number];
  namespaces: ["component", "root"];
  baton: "one-deployment-owned-row";
  rowFields: string[];
  assertions: string[];
  forbiddenClocks: string[];
};

type ReceiptAttemptTrace = {
  outcome: ReceiptCase["attempts"][number]["expectedOutcome"];
  documentsRead: number;
  documentsWritten: number;
  canonicalBytesDecoded: number;
  recordsDecoded: number;
  immutableClockNodesRead: number;
  immutableClockNodesWritten: number;
};

export type ReceiptClockMutant =
  | "syntheticClockWriteLabels"
  | "semanticHashWorkAsPhysicalWrites"
  | "fullClockRebuild"
  | "corruptClockPath";

type TransactionTrace = {
  id: string;
  readKeys: string[];
  writeKeys: string[];
  feedWrites: string[];
  immutableClockNodeReadKeys: string[];
  immutableClockNodeWriteKeys: string[];
  immutableClockNodesRead: number;
  immutableClockNodesWritten: number;
  documentsWritten: number;
};

export type OccClockMutant = "syntheticClockWriteFormula";

const bytes = (hex: string): Uint8Array => Uint8Array.from(Buffer.from(hex, "hex"));
const hex = (value: Uint8Array): string => Buffer.from(value).toString("hex");
const utf8 = (value: string): Uint8Array => new TextEncoder().encode(value);
const digest = (...values: Uint8Array[]): Uint8Array => {
  const hash = createHash("sha256");
  for (const value of values) hash.update(value);
  return hash.digest();
};
const hexDigest = (...values: Uint8Array[]): string =>
  Buffer.from(digest(...values)).toString("hex");
const u8 = (value: number): Uint8Array => Uint8Array.of(value);
const u16 = (value: number): Uint8Array => {
  const output = new Uint8Array(2);
  new DataView(output.buffer).setUint16(0, value);
  return output;
};
const u32 = (value: number): Uint8Array => {
  const output = new Uint8Array(4);
  new DataView(output.buffer).setUint32(0, value);
  return output;
};
const u64 = (value: bigint): Uint8Array => {
  const output = new Uint8Array(8);
  new DataView(output.buffer).setBigUint64(0, value);
  return output;
};
const i64 = (value: bigint): Uint8Array => {
  const output = new Uint8Array(8);
  new DataView(output.buffer).setBigInt64(0, value);
  return output;
};
const concat = (...values: Uint8Array[]): Uint8Array => {
  const result = new Uint8Array(values.reduce((sum, value) => sum + value.length, 0));
  let offset = 0;
  for (const value of values) {
    result.set(value, offset);
    offset += value.length;
  }
  return result;
};
const scope = (lineage: FieldLineage, epoch: string): Uint8Array => {
  const body =
    lineage.kind === "final"
      ? concat(
          u32(utf8(lineage.table).length),
          utf8(lineage.table),
          u32(utf8(lineage.hostedRowId).length),
          utf8(lineage.hostedRowId),
          u32(utf8(lineage.field).length),
          utf8(lineage.field),
        )
      : bytes(lineage.digestHex);
  const lineageKey = digest(
    utf8("convex-crdt/field-lineage-key/v1\0"),
    Uint8Array.of(lineage.kind === "final" ? 0 : 1),
    u32(body.length),
    body,
  );
  return concat(lineageKey, u64(BigInt(epoch)));
};

const object = (value: unknown, path: string): Json => {
  if (value === null || typeof value !== "object" || Array.isArray(value))
    throw new TypeError(`${path} must be an object`);
  return value as Json;
};
const exact = (value: Json, fields: readonly string[], path: string): void => {
  const actual = Object.keys(value).sort();
  const expected = [...fields].sort();
  if (actual.length !== expected.length || actual.some((field, index) => field !== expected[index]))
    throw new TypeError(`${path} has unknown or missing fields`);
};
const parseFieldLineage = (value: unknown, path: string): FieldLineage => {
  const input = object(value, path);
  if (input.kind === "final") {
    exact(input, ["kind", "table", "hostedRowId", "field"], path);
    return {
      kind: "final",
      table: text(input.table, `${path}.table`),
      hostedRowId: text(input.hostedRowId, `${path}.hostedRowId`),
      field: text(input.field, `${path}.field`),
    };
  }
  if (input.kind === "provisional") {
    exact(input, ["kind", "digestHex"], path);
    return {
      kind: "provisional",
      digestHex: fixedHex(input.digestHex, 32, `${path}.digestHex`),
    };
  }
  throw new TypeError(`${path}.kind is unsupported`);
};
const text = (value: unknown, path: string): string => {
  if (typeof value !== "string" || value.length === 0) throw new TypeError(`${path} must be text`);
  return value;
};
const decimal = (value: unknown, path: string): string => {
  const result = text(value, path);
  if (!/^(?:0|[1-9][0-9]*)$/u.test(result) || BigInt(result) > MAX_U64)
    throw new TypeError(`${path} must be a canonical u64`);
  return result;
};
const commitTs = (value: unknown, path: string): string => {
  const result = decimal(value, path);
  if (BigInt(result) > MAX_I64) throw new TypeError(`${path} must fit resolved positive i64`);
  return result;
};
const positive = (value: unknown, path: string): number => {
  if (!Number.isSafeInteger(value) || (value as number) <= 0)
    throw new TypeError(`${path} must be a positive safe integer`);
  return value as number;
};
const list = <T>(value: unknown, path: string, parse: (item: unknown, path: string) => T): T[] => {
  if (!Array.isArray(value)) throw new TypeError(`${path} must be an array`);
  return value.map((item, index) => parse(item, `${path}[${index}]`));
};
const fixedHex = (value: unknown, octets: number, path: string): string => {
  const result = text(value, path);
  if (!/^[0-9a-f]+$/u.test(result) || result.length !== octets * 2)
    throw new TypeError(`${path} must be ${octets} canonical bytes`);
  return result;
};
const nodeRef = (value: unknown, path: string, family?: string): NodeRef => {
  const input = object(value, path);
  exact(input, ["family", "codec", "canonicalLength", "rootHash"], path);
  const result = {
    family: text(input.family, `${path}.family`),
    codec: positive(input.codec, `${path}.codec`),
    canonicalLength: positive(input.canonicalLength, `${path}.canonicalLength`),
    rootHash: fixedHex(input.rootHash, 32, `${path}.rootHash`),
  };
  if (family && result.family !== family) throw new TypeError(`${path}.family must be ${family}`);
  return result;
};

const parsePrefix = (value: unknown, path: string): Prefix => {
  const input = object(value, path);
  exact(
    input,
    [
      "throughCommitTs",
      "entryCount",
      "prefixDigest",
      "clockLeaves",
      "contextRoot",
      "stateRoot",
      "pageDirectoryRoot",
      "orderDirectoryRoot",
    ],
    path,
  );
  return {
    throughCommitTs:
      input.throughCommitTs === null
        ? null
        : commitTs(input.throughCommitTs, `${path}.throughCommitTs`),
    entryCount: decimal(input.entryCount, `${path}.entryCount`),
    prefixDigest: fixedHex(input.prefixDigest, 32, `${path}.prefixDigest`),
    clockLeaves: list(input.clockLeaves, `${path}.clockLeaves`, (item, itemPath) => {
      const leaf = object(item, itemPath);
      exact(leaf, ["actor", "counter", "height"], itemPath);
      return {
        actor: fixedHex(leaf.actor, 16, `${itemPath}.actor`),
        counter: BigInt(decimal(leaf.counter, `${itemPath}.counter`)),
        height: BigInt(decimal(leaf.height, `${itemPath}.height`)),
      };
    }),
    contextRoot: text(input.contextRoot, `${path}.contextRoot`),
    stateRoot: nodeRef(input.stateRoot, `${path}.stateRoot`, "state"),
    pageDirectoryRoot: nodeRef(input.pageDirectoryRoot, `${path}.pageDirectoryRoot`, "directory"),
    orderDirectoryRoot: nodeRef(
      input.orderDirectoryRoot,
      `${path}.orderDirectoryRoot`,
      "directory",
    ),
  };
};

const parseClaim = (value: unknown, path: string): Claim => {
  const input = object(value, path);
  exact(input, ["upperCommitTs", "pageEntryCount", "entries", "result"], path);
  const result = object(input.result, `${path}.result`);
  exact(
    result,
    [
      "entryCount",
      "prefixDigest",
      "contextRoot",
      "stateRoot",
      "pageDirectoryRoot",
      "orderDirectoryRoot",
    ],
    `${path}.result`,
  );
  return {
    upperCommitTs: commitTs(input.upperCommitTs, `${path}.upperCommitTs`),
    pageEntryCount: positive(input.pageEntryCount, `${path}.pageEntryCount`),
    entries: list(input.entries, `${path}.entries`, (item, itemPath) => {
      const entry = object(item, itemPath);
      exact(entry, ["entryDigest", "capsuleDigests"], itemPath);
      return {
        entryDigest: fixedHex(entry.entryDigest, 32, `${itemPath}.entryDigest`),
        capsuleDigests: list(
          entry.capsuleDigests,
          `${itemPath}.capsuleDigests`,
          (digestValue, digestPath) => fixedHex(digestValue, 32, digestPath),
        ),
      };
    }),
    result: {
      entryCount: decimal(result.entryCount, `${path}.result.entryCount`),
      prefixDigest: fixedHex(result.prefixDigest, 32, `${path}.result.prefixDigest`),
      contextRoot: text(result.contextRoot, `${path}.result.contextRoot`),
      stateRoot: nodeRef(result.stateRoot, `${path}.result.stateRoot`, "state"),
      pageDirectoryRoot: nodeRef(
        result.pageDirectoryRoot,
        `${path}.result.pageDirectoryRoot`,
        "directory",
      ),
      orderDirectoryRoot: nodeRef(
        result.orderDirectoryRoot,
        `${path}.result.orderDirectoryRoot`,
        "directory",
      ),
    },
  };
};

export const parseReceiptProof = (value: unknown): ReceiptProof => {
  const input = object(value, "receiptProof");
  exact(input, ["limits", "cases"], "receiptProof");
  const limitsInput = object(input.limits, "receiptProof.limits");
  exact(
    limitsInput,
    [
      "feedEntriesPerReceipt",
      "feedMembersPerReceipt",
      "appliedActorsPerReceipt",
      "decodedCapsuleBytesPerReceipt",
      "clockPatriciaNodesPerReceipt",
      "clockSemanticHashWorkPerReceipt",
    ],
    "receiptProof.limits",
  );
  const proof: ReceiptProof = {
    limits: {
      feedEntriesPerReceipt: positive(
        limitsInput.feedEntriesPerReceipt,
        "receiptProof.limits.feedEntriesPerReceipt",
      ),
      feedMembersPerReceipt: positive(
        limitsInput.feedMembersPerReceipt,
        "receiptProof.limits.feedMembersPerReceipt",
      ),
      appliedActorsPerReceipt: positive(
        limitsInput.appliedActorsPerReceipt,
        "receiptProof.limits.appliedActorsPerReceipt",
      ),
      decodedCapsuleBytesPerReceipt: positive(
        limitsInput.decodedCapsuleBytesPerReceipt,
        "receiptProof.limits.decodedCapsuleBytesPerReceipt",
      ),
      clockPatriciaNodesPerReceipt: positive(
        limitsInput.clockPatriciaNodesPerReceipt,
        "receiptProof.limits.clockPatriciaNodesPerReceipt",
      ),
      clockSemanticHashWorkPerReceipt: positive(
        limitsInput.clockSemanticHashWorkPerReceipt,
        "receiptProof.limits.clockSemanticHashWorkPerReceipt",
      ),
    },
    cases: list(input.cases, "receiptProof.cases", (caseValue, casePath) => {
      const testCase = object(caseValue, casePath);
      exact(
        testCase,
        [
          "name",
          "lineage",
          "epoch",
          "initial",
          "initialRegisterFacts",
          "feed",
          "claims",
          "attempts",
          "expectedFinal",
        ],
        casePath,
      );
      const claimsInput = object(testCase.claims, `${casePath}.claims`);
      const claims = Object.fromEntries(
        Object.entries(claimsInput).map(([name, claim]) => [
          name,
          parseClaim(claim, `${casePath}.claims.${name}`),
        ]),
      );
      const expectedFinalInput = object(testCase.expectedFinal, `${casePath}.expectedFinal`);
      exact(
        expectedFinalInput,
        ["throughCommitTs", "entryCount", "prefixDigest", "contextRoot"],
        `${casePath}.expectedFinal`,
      );
      return {
        name: text(testCase.name, `${casePath}.name`),
        lineage: parseFieldLineage(testCase.lineage, `${casePath}.lineage`),
        epoch: decimal(testCase.epoch, `${casePath}.epoch`),
        initial: parsePrefix(testCase.initial, `${casePath}.initial`),
        initialRegisterFacts: list(
          testCase.initialRegisterFacts,
          `${casePath}.initialRegisterFacts`,
          (factValue, factPath) => {
            const fact = object(factValue, factPath);
            exact(fact, ["semanticKeyHex", "priorityKeyHex", "flags", "payloadHex"], factPath);
            if (
              !Number.isInteger(fact.flags) ||
              (fact.flags as number) < 0 ||
              (fact.flags as number) > 15
            )
              throw new TypeError(`${factPath}.flags is invalid`);
            return {
              semanticKeyHex: text(fact.semanticKeyHex, `${factPath}.semanticKeyHex`),
              priorityKeyHex: fixedHex(fact.priorityKeyHex, 33, `${factPath}.priorityKeyHex`),
              flags: fact.flags as number,
              payloadHex: text(fact.payloadHex, `${factPath}.payloadHex`),
            };
          },
        ),
        feed: list(testCase.feed, `${casePath}.feed`, (entryValue, entryPath) => {
          const entry = object(entryValue, entryPath);
          exact(entry, ["committedAt", "outerOwnerHex", "entryDigest", "members"], entryPath);
          return {
            committedAt: commitTs(entry.committedAt, `${entryPath}.committedAt`),
            outerOwnerHex: fixedHex(entry.outerOwnerHex, 32, `${entryPath}.outerOwnerHex`),
            entryDigest: fixedHex(entry.entryDigest, 32, `${entryPath}.entryDigest`),
            members: list(entry.members, `${entryPath}.members`, (memberValue, memberPath) => {
              const member = object(memberValue, memberPath);
              exact(member, ["groupIdHex", "settlement", "capsule"], memberPath);
              const settlementInput = object(member.settlement, `${memberPath}.settlement`);
              exact(
                settlementInput,
                [
                  "outerOwnerHex",
                  "causalHeight",
                  "authorContextRootHex",
                  "canonicalGroupLength",
                  "groupFingerprintHex",
                  "disposition",
                  "appliedKind",
                  "factPayloadHex",
                ],
                `${memberPath}.settlement`,
              );
              const disposition =
                settlementInput.disposition === "applied" ||
                settlementInput.disposition === "invalidGroup"
                  ? settlementInput.disposition
                  : (() => {
                      throw new TypeError(`${memberPath}.settlement.disposition is unsupported`);
                    })();
              const appliedKind =
                settlementInput.appliedKind === null || settlementInput.appliedKind === "ordinary"
                  ? settlementInput.appliedKind
                  : (() => {
                      throw new TypeError(`${memberPath}.settlement.appliedKind is unsupported`);
                    })();
              if ((disposition === "applied") !== (appliedKind === "ordinary"))
                throw new TypeError(`${memberPath}.settlement applied-kind mismatch`);
              const capsuleInput = object(member.capsule, `${memberPath}.capsule`);
              exact(
                capsuleInput,
                ["family", "codec", "canonicalLength", "rootHash", "bytesHex"],
                `${memberPath}.capsule`,
              );
              return {
                groupIdHex: fixedHex(member.groupIdHex, 24, `${memberPath}.groupIdHex`),
                settlement: {
                  outerOwnerHex: fixedHex(
                    settlementInput.outerOwnerHex,
                    32,
                    `${memberPath}.settlement.outerOwnerHex`,
                  ),
                  causalHeight: decimal(
                    settlementInput.causalHeight,
                    `${memberPath}.settlement.causalHeight`,
                  ),
                  authorContextRootHex: fixedHex(
                    settlementInput.authorContextRootHex,
                    32,
                    `${memberPath}.settlement.authorContextRootHex`,
                  ),
                  canonicalGroupLength: positive(
                    settlementInput.canonicalGroupLength,
                    `${memberPath}.settlement.canonicalGroupLength`,
                  ),
                  groupFingerprintHex: fixedHex(
                    settlementInput.groupFingerprintHex,
                    32,
                    `${memberPath}.settlement.groupFingerprintHex`,
                  ),
                  disposition,
                  appliedKind,
                  factPayloadHex: text(
                    settlementInput.factPayloadHex,
                    `${memberPath}.settlement.factPayloadHex`,
                  ),
                },
                capsule: {
                  ...nodeRef(
                    {
                      family: capsuleInput.family,
                      codec: capsuleInput.codec,
                      canonicalLength: capsuleInput.canonicalLength,
                      rootHash: capsuleInput.rootHash,
                    },
                    `${memberPath}.capsule`,
                    "capsule",
                  ),
                  bytesHex: text(capsuleInput.bytesHex, `${memberPath}.capsule.bytesHex`),
                },
              };
            }),
          };
        }),
        claims,
        attempts: list(testCase.attempts, `${casePath}.attempts`, (attemptValue, attemptPath) => {
          const attempt = object(attemptValue, attemptPath);
          exact(attempt, ["claim", "fault", "expectedOutcome"], attemptPath);
          return {
            claim: text(attempt.claim, `${attemptPath}.claim`),
            fault: text(
              attempt.fault,
              `${attemptPath}.fault`,
            ) as ReceiptCase["attempts"][number]["fault"],
            expectedOutcome: text(
              attempt.expectedOutcome,
              `${attemptPath}.expectedOutcome`,
            ) as ReceiptCase["attempts"][number]["expectedOutcome"],
          };
        }),
        expectedFinal: {
          throughCommitTs: commitTs(
            expectedFinalInput.throughCommitTs,
            `${casePath}.expectedFinal.throughCommitTs`,
          ),
          entryCount: decimal(
            expectedFinalInput.entryCount,
            `${casePath}.expectedFinal.entryCount`,
          ),
          prefixDigest: fixedHex(
            expectedFinalInput.prefixDigest,
            32,
            `${casePath}.expectedFinal.prefixDigest`,
          ),
          contextRoot: text(
            expectedFinalInput.contextRoot,
            `${casePath}.expectedFinal.contextRoot`,
          ),
        },
      };
    }),
  };
  if (proof.limits.clockSemanticHashWorkPerReceipt !== proof.limits.appliedActorsPerReceipt * 129)
    throw new TypeError("receiptProof clock semantic-work bound is inconsistent");
  if (proof.limits.clockPatriciaNodesPerReceipt >= proof.limits.clockSemanticHashWorkPerReceipt)
    throw new TypeError("receiptProof physical Patricia bound must be distinct from hash work");
  return proof;
};

type ClockNode = {
  bytes: Uint8Array;
  height: bigint;
  semanticHash: Uint8Array;
  actor?: string;
  divergence?: number;
  leftRef?: string;
  rightRef?: string;
};
type ClockSnapshot = {
  root: { hash: Uint8Array; height: bigint };
  nodes: Map<string, ClockNode>;
  rootRef: string | null;
};
const emptyClockHash = (depth: number): Uint8Array => digest(u8(0x02), u8(depth));
const CLOCK_LEAF_DOMAIN = utf8("convex-crdt/clock-patricia-leaf/v1\0");
const CLOCK_BRANCH_DOMAIN = utf8("convex-crdt/clock-patricia-branch/v1\0");
const CLOCK_REF_DOMAIN = utf8("convex-crdt/clock-patricia-node-ref/v1\0");
const clockNodeRef = (value: Uint8Array): string =>
  hexDigest(CLOCK_REF_DOMAIN, u32(value.length), value);
const actorBit = (actor: string, depth: number): number =>
  (bytes(actor)[Math.floor(depth / 8)]! >> (7 - (depth % 8))) & 1;
const singletonClockHash = (leaf: ClockLeaf, startDepth: number): Uint8Array => {
  let value = digest(u8(0), bytes(leaf.actor), u64(leaf.counter), u64(leaf.height));
  for (let depth = 127; depth >= startDepth; depth -= 1)
    value =
      actorBit(leaf.actor, depth) === 0
        ? digest(u8(1), u8(depth), value, emptyClockHash(depth + 1), u64(leaf.height))
        : digest(u8(1), u8(depth), emptyClockHash(depth + 1), value, u64(leaf.height));
  return value;
};
const clockSnapshot = (leaves: ClockLeaf[]): ClockSnapshot => {
  const nodes = new Map<string, ClockNode>();
  type Built = ClockSnapshot["root"] & { ref: string; representative: string };
  const walk = (entries: ClockLeaf[], startDepth = 0): Built => {
    if (entries.length === 1) {
      const leaf = entries[0]!;
      const bytesValue = concat(
        CLOCK_LEAF_DOMAIN,
        bytes(leaf.actor),
        u64(leaf.counter),
        u64(leaf.height),
      );
      const ref = clockNodeRef(bytesValue);
      const semanticHash = singletonClockHash(leaf, startDepth);
      nodes.set(ref, { bytes: bytesValue, height: leaf.height, semanticHash, actor: leaf.actor });
      return { ref, hash: semanticHash, height: leaf.height, representative: leaf.actor };
    }
    let divergence = startDepth;
    while (
      divergence < 128 &&
      entries.every(
        (leaf) => actorBit(leaf.actor, divergence) === actorBit(entries[0]!.actor, divergence),
      )
    )
      divergence += 1;
    if (divergence === 128) throw new Error("duplicate actor leaf");
    const split = entries.findIndex((leaf) => actorBit(leaf.actor, divergence) === 1);
    if (split <= 0) throw new Error("invalid Patricia split");
    const l = walk(entries.slice(0, split), divergence + 1);
    const r = walk(entries.slice(split), divergence + 1);
    const height = l.height > r.height ? l.height : r.height;
    const prefixLength = Math.ceil(divergence / 8);
    const prefix = Buffer.from(bytes(entries[0]!.actor).slice(0, prefixLength));
    if (divergence % 8 && prefix.length)
      prefix[prefix.length - 1]! &= 0xff << (8 - (divergence % 8));
    const bytesValue = concat(
      CLOCK_BRANCH_DOMAIN,
      u8(divergence),
      u8(prefixLength),
      prefix,
      bytes(l.ref),
      l.hash,
      u64(l.height),
      bytes(r.ref),
      r.hash,
      u64(r.height),
    );
    const ref = clockNodeRef(bytesValue);
    let hash = digest(u8(1), u8(divergence), l.hash, r.hash, u64(height));
    for (let depth = divergence - 1; depth >= startDepth; depth -= 1)
      hash =
        actorBit(entries[0]!.actor, depth) === 0
          ? digest(u8(1), u8(depth), hash, emptyClockHash(depth + 1), u64(height))
          : digest(u8(1), u8(depth), emptyClockHash(depth + 1), hash, u64(height));
    nodes.set(ref, {
      bytes: bytesValue,
      height,
      semanticHash: hash,
      divergence,
      leftRef: l.ref,
      rightRef: r.ref,
    });
    return { ref, hash, height, representative: entries[0]!.actor };
  };
  if (leaves.length === 0)
    return { root: { hash: emptyClockHash(0), height: 0n }, nodes, rootRef: null };
  const sorted = [...leaves].sort((left, right) =>
    Buffer.compare(bytes(left.actor), bytes(right.actor)),
  );
  const root = walk(sorted);
  return { root, nodes, rootRef: root.ref };
};

const clockTransition = (
  beforeLeaves: ClockLeaf[],
  afterLeaves: ClockLeaf[],
  changedActors: Set<string>,
  corruptPath = false,
) => {
  const before = clockSnapshot(beforeLeaves);
  const after = clockSnapshot(afterLeaves);
  if (corruptPath && before.rootRef !== null) {
    const root = before.nodes.get(before.rootRef)!;
    root.bytes = Uint8Array.from(root.bytes);
    root.bytes[root.bytes.length - 1] ^= 1;
  }
  const reads = new Map<string, number>();
  for (const actor of changedActors) {
    let ref = before.rootRef;
    let startDepth = 0;
    let expectedHash = before.root.hash;
    let expectedHeight = before.root.height;
    while (ref !== null) {
      const node = before.nodes.get(ref);
      if (!node || clockNodeRef(node.bytes) !== ref) throw new Error("clock node missing");
      reads.set(ref, node.bytes.length);
      if (
        Buffer.from(node.bytes.subarray(0, CLOCK_LEAF_DOMAIN.length)).equals(
          Buffer.from(CLOCK_LEAF_DOMAIN),
        )
      ) {
        if (node.bytes.length !== CLOCK_LEAF_DOMAIN.length + 32)
          throw new Error("clock Patricia leaf framing mismatch");
        const storedActor = hex(
          node.bytes.subarray(CLOCK_LEAF_DOMAIN.length, CLOCK_LEAF_DOMAIN.length + 16),
        );
        const counter = new DataView(
          node.bytes.buffer,
          node.bytes.byteOffset + CLOCK_LEAF_DOMAIN.length + 16,
          8,
        ).getBigUint64(0);
        const height = new DataView(
          node.bytes.buffer,
          node.bytes.byteOffset + CLOCK_LEAF_DOMAIN.length + 24,
          8,
        ).getBigUint64(0);
        const hash = singletonClockHash({ actor: storedActor, counter, height }, startDepth);
        if (!Buffer.from(hash).equals(Buffer.from(expectedHash)) || height !== expectedHeight)
          throw new Error("clock Patricia leaf summary mismatch");
        // A different terminal actor is the canonical Patricia non-membership
        // proof for a new actor that shares the compressed path to this leaf.
        break;
      }
      if (
        !Buffer.from(node.bytes.subarray(0, CLOCK_BRANCH_DOMAIN.length)).equals(
          Buffer.from(CLOCK_BRANCH_DOMAIN),
        )
      )
        throw new Error("clock Patricia branch domain mismatch");
      const divergence = node.bytes[CLOCK_BRANCH_DOMAIN.length]!;
      const prefixLength = node.bytes[CLOCK_BRANCH_DOMAIN.length + 1]!;
      const headerLength = CLOCK_BRANCH_DOMAIN.length + 2 + prefixLength;
      if (
        divergence < startDepth ||
        divergence >= 128 ||
        prefixLength !== Math.ceil(divergence / 8) ||
        node.bytes.length !== headerLength + 144
      )
        throw new Error("clock Patricia branch framing mismatch");
      const queryActor = bytes(actor);
      const storedPrefix = node.bytes.slice(CLOCK_BRANCH_DOMAIN.length + 2, headerLength);
      if (
        divergence % 8 !== 0 &&
        (storedPrefix[storedPrefix.length - 1]! & ((1 << (8 - (divergence % 8))) - 1)) !== 0
      )
        throw new Error("clock Patricia branch prefix is not canonically masked");
      const leftRef = hex(node.bytes.slice(headerLength, headerLength + 32));
      const leftHash = node.bytes.slice(headerLength + 32, headerLength + 64);
      const leftHeight = new DataView(
        node.bytes.buffer,
        node.bytes.byteOffset + headerLength + 64,
        8,
      ).getBigUint64(0);
      const rightOffset = headerLength + 72;
      const rightRef = hex(node.bytes.slice(rightOffset, rightOffset + 32));
      const rightHash = node.bytes.slice(rightOffset + 32, rightOffset + 64);
      const rightHeight = new DataView(
        node.bytes.buffer,
        node.bytes.byteOffset + rightOffset + 64,
        8,
      ).getBigUint64(0);
      const height = leftHeight > rightHeight ? leftHeight : rightHeight;
      let hash = digest(u8(1), u8(divergence), leftHash, rightHash, u64(height));
      for (let depth = divergence - 1; depth >= startDepth; depth -= 1)
        hash =
          ((storedPrefix[Math.floor(depth / 8)]! >> (7 - (depth % 8))) & 1) === 0
            ? digest(u8(1), u8(depth), hash, emptyClockHash(depth + 1), u64(height))
            : digest(u8(1), u8(depth), emptyClockHash(depth + 1), hash, u64(height));
      if (!Buffer.from(hash).equals(Buffer.from(expectedHash)) || height !== expectedHeight)
        throw new Error("clock Patricia branch summary mismatch");
      const expectedPrefix = Buffer.from(queryActor.slice(0, prefixLength));
      if (divergence % 8 && expectedPrefix.length)
        expectedPrefix[expectedPrefix.length - 1]! &= 0xff << (8 - (divergence % 8));
      // A mismatch inside a compressed prefix proves that the actor is absent;
      // the verified subtree summary is still authoritative and no child read
      // is required before inserting the new leaf.
      if (!Buffer.from(storedPrefix).equals(expectedPrefix)) break;
      const right = actorBit(actor, divergence) === 1;
      ref = right ? rightRef : leftRef;
      expectedHash = right ? rightHash : leftHash;
      expectedHeight = right ? rightHeight : leftHeight;
      startDepth = divergence + 1;
    }
  }
  const writes = new Map([...after.nodes].filter(([hash]) => !before.nodes.has(hash)));
  return { after, reads, writes };
};

const clockTree = (leaves: ClockLeaf[]): ClockSnapshot["root"] => clockSnapshot(leaves).root;

export const deriveLiteralContextRoot = (
  lineage: FieldLineage,
  epoch: string,
  leaves: ClockLeaf[],
): string => {
  const tree = clockTree(leaves);
  return `cc1_${hexDigest(u8(3), DOMAIN_CONTEXT, scope(lineage, epoch), tree.hash, u64(tree.height))}`;
};

const decodeVarint = (input: Uint8Array, offset: number): [number, number] => {
  let result = 0;
  let shift = 0;
  for (let index = 0; index < 5; index += 1) {
    const octet = input[offset + index];
    if (octet === undefined) throw new Error("truncated varint");
    result += (octet & 0x7f) * 2 ** shift;
    if ((octet & 0x80) === 0) {
      if (index > 0 && octet === 0) throw new Error("noncanonical varint");
      return [result, offset + index + 1];
    }
    shift += 7;
  }
  throw new Error("varint overflow");
};

const capsuleDigest = (capsule: Capsule): string => {
  const value = bytes(capsule.bytesHex);
  return hexDigest(
    utf8("convex-crdt/node-content/v1\0"),
    u8(5),
    u16(capsule.codec),
    u32(value.length),
    value,
  );
};

const settlementPayload = (settlement: Settlement): Uint8Array =>
  concat(
    bytes(settlement.outerOwnerHex),
    u64(BigInt(settlement.causalHeight)),
    bytes(settlement.authorContextRootHex),
    u32(settlement.canonicalGroupLength),
    bytes(settlement.groupFingerprintHex),
    u8(settlement.disposition === "applied" ? 0 : 5),
    ...(settlement.appliedKind === null ? [] : [u8(0)]),
  );

const priorityKey = (groupIdHex: string, causalHeight: string): string => {
  const group = bytes(groupIdHex);
  return Buffer.from(concat(u64(BigInt(causalHeight)), group, u8(0))).toString("hex");
};

const decodeCapsule = (
  lineage: FieldLineage,
  epoch: string,
  member: Member,
): { records: number; bytes: number; registerFacts: RegisterFact[] } => {
  const input = bytes(member.capsule.bytesHex);
  if (member.capsule.codec !== 1 || member.capsule.canonicalLength !== input.length)
    throw new Error("capsule NodeRef length mismatch");
  if (capsuleDigest(member.capsule) !== member.capsule.rootHash)
    throw new Error("capsule NodeRef digest mismatch");
  const prefix = concat(DOMAIN_CAPSULE, scope(lineage, epoch), bytes(member.groupIdHex));
  if (!Buffer.from(input.slice(0, prefix.length)).equals(Buffer.from(prefix)))
    throw new Error("capsule scope or group mismatch");
  let offset = prefix.length;
  const delta = input[offset++];
  const settlementBytes = settlementPayload(member.settlement);
  if (Buffer.from(settlementBytes).toString("hex") !== member.settlement.factPayloadHex)
    throw new Error("settlement fact payload mismatch");
  if (member.settlement.disposition === "invalidGroup") {
    if (delta !== 0 || offset !== input.length) throw new Error("rejected capsule must be empty");
    return { records: 0, bytes: input.length, registerFacts: [] };
  }
  if (delta !== 1) throw new Error("proof applied capsule must be ordinary");
  let count: number;
  [count, offset] = decodeVarint(input, offset);
  if (count === 0 || count > 256) throw new Error("invalid capsule record count");
  const registerFacts: RegisterFact[] = [];
  for (let index = 0; index < count; index += 1) {
    let length: number;
    [length, offset] = decodeVarint(input, offset);
    const end = offset + length;
    if (!Number.isSafeInteger(end) || end > input.length)
      throw new Error("truncated capsule record");
    const tag = input[offset++];
    if (tag === 0x80) {
      if (offset !== end) throw new Error("noEffect record has trailing bytes");
      continue;
    }
    if (tag !== 0x82 || input[offset++] !== 0)
      throw new Error("receipt proof accepts only root registerCandidate or noEffect records");
    const valueStart = offset;
    if (input[offset++] !== 3) throw new Error("receipt proof register value must be a string");
    let stringLength: number;
    [stringLength, offset] = decodeVarint(input, offset);
    const stringEnd = offset + stringLength;
    if (!Number.isSafeInteger(stringEnd) || stringEnd > end)
      throw new Error("truncated registerCandidate string");
    offset = stringEnd;
    if (offset !== end) throw new Error("registerCandidate record length mismatch");
    registerFacts.push({
      semanticKeyHex: "00",
      priorityKeyHex: priorityKey(member.groupIdHex, member.settlement.causalHeight),
      flags: 0,
      payloadHex: Buffer.from(input.slice(valueStart, end)).toString("hex"),
    });
  }
  if (offset !== input.length) throw new Error("capsule trailing bytes");
  return { records: count, bytes: input.length, registerFacts };
};

const dispositionTag = (value: Settlement["disposition"]): number => (value === "applied" ? 0 : 5);
const feedEntryDigest = (lineage: FieldLineage, epoch: string, entry: FeedEntry): string =>
  hexDigest(
    DOMAIN_ENTRY,
    scope(lineage, epoch),
    i64(BigInt(entry.committedAt)),
    bytes(entry.outerOwnerHex),
    u16(entry.members.length),
    ...entry.members.flatMap((member) => [
      bytes(member.groupIdHex),
      u8(dispositionTag(member.settlement.disposition)),
      bytes(member.capsule.rootHash),
    ]),
  );

const equalNode = (left: NodeRef, right: NodeRef): boolean =>
  left.family === right.family &&
  left.codec === right.codec &&
  left.canonicalLength === right.canonicalLength &&
  left.rootHash === right.rootHash;

export const executeReceiptCase = (
  testCase: ReceiptCase,
  limits: ReceiptProof["limits"],
  mutant?: ReceiptClockMutant,
): { attempts: ReceiptAttemptTrace[]; final: ReceiptCase["expectedFinal"] } => {
  let confirmed = structuredClone(testCase.initial);
  let confirmedFacts = structuredClone(testCase.initialRegisterFacts);
  if (
    deriveLiteralContextRoot(testCase.lineage, testCase.epoch, confirmed.clockLeaves) !==
    confirmed.contextRoot
  )
    throw new Error("initial literal clock does not reproduce context root");
  const traces: ReceiptAttemptTrace[] = [];

  for (const attempt of testCase.attempts) {
    const claim = testCase.claims[attempt.claim];
    if (!claim) throw new Error(`unknown claim ${attempt.claim}`);
    if (
      confirmed.throughCommitTs !== null &&
      BigInt(claim.upperCommitTs) <= BigInt(confirmed.throughCommitTs)
    ) {
      traces.push({
        outcome: "duplicate",
        documentsRead: 1,
        documentsWritten: 0,
        canonicalBytesDecoded: 0,
        recordsDecoded: 0,
        immutableClockNodesRead: 0,
        immutableClockNodesWritten: 0,
      });
      continue;
    }
    const entries = testCase.feed.filter(
      (entry) =>
        (confirmed.throughCommitTs === null ||
          BigInt(entry.committedAt) > BigInt(confirmed.throughCommitTs)) &&
        BigInt(entry.committedAt) <= BigInt(claim.upperCommitTs),
    );
    const members = entries.flatMap((entry) => entry.members);
    if (
      entries.length > limits.feedEntriesPerReceipt ||
      members.length > limits.feedMembersPerReceipt
    )
      throw new Error("receipt exceeds entry/member bound");
    let decodedBytes = 0;
    let recordsDecoded = 0;
    let prefixDigest = confirmed.prefixDigest;
    const beforeLeaves = structuredClone(confirmed.clockLeaves);
    const leaves = structuredClone(beforeLeaves);
    const attemptFacts = structuredClone(confirmedFacts);
    const appliedActors = new Set<string>();
    const readAccesses = ["prefix"];
    let stateArtifactsWritten = 0;
    let foldedStateRoot = confirmed.stateRoot;
    let foldedDirectoryRoot = confirmed.pageDirectoryRoot;
    let foldedOrderDirectoryRoot = confirmed.orderDirectoryRoot;
    let valid = attempt.fault !== "claimCount";
    for (const [entryIndex, entry] of entries.entries()) {
      readAccesses.push(`feed:${entry.committedAt}`);
      valid &&= feedEntryDigest(testCase.lineage, testCase.epoch, entry) === entry.entryDigest;
      valid &&= claim.entries[entryIndex]?.entryDigest === entry.entryDigest;
      valid &&= claim.entries[entryIndex]?.capsuleDigests.length === entry.members.length;
      for (const [memberIndex, member] of entry.members.entries()) {
        readAccesses.push(`settlement:${member.groupIdHex}`, `capsule:${member.capsule.rootHash}`);
        valid &&= member.settlement.outerOwnerHex === entry.outerOwnerHex;
        const decoded = decodeCapsule(testCase.lineage, testCase.epoch, member);
        decodedBytes += decoded.bytes;
        recordsDecoded += decoded.records;
        valid &&=
          claim.entries[entryIndex]?.capsuleDigests[memberIndex] === member.capsule.rootHash;
        if (member.settlement.disposition !== "applied") continue;
        const group = bytes(member.groupIdHex);
        const actor = Buffer.from(group.slice(0, 16)).toString("hex");
        appliedActors.add(actor);
        const counter = new DataView(group.buffer, group.byteOffset + 16, 8).getBigUint64(0);
        const existing = leaves.find((leaf) => leaf.actor === actor);
        if (existing) {
          existing.counter = counter;
          existing.height = BigInt(member.settlement.causalHeight);
        } else {
          leaves.push({ actor, counter, height: BigInt(member.settlement.causalHeight) });
        }
        attemptFacts.push(...decoded.registerFacts);
      }
      prefixDigest = hexDigest(DOMAIN_STEP, bytes(prefixDigest), bytes(entry.entryDigest));
    }
    const clock = clockTransition(
      beforeLeaves,
      leaves,
      appliedActors,
      mutant === "corruptClockPath",
    );
    if (mutant === "corruptClockPath" && clock.writes.size > 0) {
      const [rootHash] = clock.writes.keys();
      const node = clock.after.nodes.get(rootHash!)!;
      node.bytes = Uint8Array.from(node.bytes);
      node.bytes[node.bytes.length - 1] ^= 1;
    }
    const clockWrites =
      mutant === "fullClockRebuild"
        ? new Map([...clock.after.nodes].map(([rootHash, node]) => [rootHash, node] as const))
        : mutant === "syntheticClockWriteLabels" || mutant === "semanticHashWorkAsPhysicalWrites"
          ? new Map(
              Array.from(
                { length: mutant === "semanticHashWorkAsPhysicalWrites" ? 129 : clock.writes.size },
                (_, index) =>
                  [
                    `synthetic-${index}`,
                    [...clock.writes.values()][index % Math.max(1, clock.writes.size)]!,
                  ] as const,
              ),
            )
          : clock.writes;
    for (const [rootHash, node] of clockWrites)
      if (!/^[0-9a-f]{64}$/.test(rootHash) || clockNodeRef(node.bytes) !== rootHash)
        throw new Error("clock writes must be content-addressed canonical nodes");
    const contextRoot = `cc1_${hexDigest(
      u8(3),
      DOMAIN_CONTEXT,
      scope(testCase.lineage, testCase.epoch),
      clock.after.root.hash,
      u64(clock.after.root.height),
    )}`;
    if (attemptFacts.length !== confirmedFacts.length) {
      readAccesses.push(
        "state-root",
        "directory-root",
        "register-history-tree",
        "register-history-leaf",
      );
      const folded = deriveRegisterState(testCase.lineage, testCase.epoch, attemptFacts);
      foldedStateRoot = folded.stateRoot;
      foldedDirectoryRoot = folded.directoryRoot;
      stateArtifactsWritten =
        folded.history.length + folded.projection.length + folded.directoryNodes.length + 2;
    }
    valid &&= claim.pageEntryCount === entries.length;
    valid &&= claim.entries.length === entries.length;
    valid &&=
      BigInt(claim.result.entryCount) === BigInt(confirmed.entryCount) + BigInt(entries.length);
    valid &&= claim.result.prefixDigest === prefixDigest;
    valid &&= claim.result.contextRoot === contextRoot;
    valid &&= equalNode(claim.result.stateRoot, foldedStateRoot);
    valid &&= equalNode(claim.result.pageDirectoryRoot, foldedDirectoryRoot);
    valid &&= equalNode(claim.result.orderDirectoryRoot, foldedOrderDirectoryRoot);
    valid &&= decodedBytes <= limits.decodedCapsuleBytesPerReceipt;
    valid &&= appliedActors.size <= limits.appliedActorsPerReceipt;
    valid &&= clockWrites.size <= limits.clockPatriciaNodesPerReceipt;
    valid &&= appliedActors.size * 129 <= limits.clockSemanticHashWorkPerReceipt;
    const traceBase = {
      documentsRead: readAccesses.length + clock.reads.size,
      canonicalBytesDecoded: decodedBytes,
      recordsDecoded,
      immutableClockNodesRead: clock.reads.size,
      immutableClockNodesWritten: clockWrites.size,
    };
    const publicationWrites = [
      "confirmed-prefix",
      ...[...clockWrites.keys()].map((rootHash) => `clock-node:${rootHash}`),
      ...Array.from({ length: stateArtifactsWritten }, (_, index) => `state-artifact:${index}`),
    ];
    if (!valid) {
      traces.push({ ...traceBase, outcome: "claimMismatch", documentsWritten: 0 });
      continue;
    }
    if (attempt.fault === "beforePublication") {
      traces.push({ ...traceBase, outcome: "crashedBeforePublication", documentsWritten: 0 });
      continue;
    }
    confirmed = {
      throughCommitTs: claim.upperCommitTs,
      entryCount: claim.result.entryCount,
      prefixDigest,
      clockLeaves: leaves,
      contextRoot,
      stateRoot: confirmed.stateRoot,
      pageDirectoryRoot: foldedDirectoryRoot,
      orderDirectoryRoot: foldedOrderDirectoryRoot,
    };
    confirmed.stateRoot = foldedStateRoot;
    confirmedFacts = attemptFacts;
    traces.push({
      ...traceBase,
      outcome: attempt.fault === "afterPublicationResponseLost" ? "lostResponse" : "advanced",
      documentsWritten: publicationWrites.length,
    });
  }
  return {
    attempts: traces,
    final: {
      throughCommitTs: confirmed.throughCommitTs,
      entryCount: confirmed.entryCount,
      prefixDigest: confirmed.prefixDigest,
      contextRoot: confirmed.contextRoot,
    },
  };
};

/** Recomputes every claimed after-image from the literal feed prefix. */
export const deriveReceiptClaimResults = (
  testCase: ReceiptCase,
): Record<string, Claim["result"]> => {
  const result: Record<string, Claim["result"]> = {};
  for (const [name, claim] of Object.entries(testCase.claims)) {
    const leaves = structuredClone(testCase.initial.clockLeaves);
    const facts = structuredClone(testCase.initialRegisterFacts);
    let prefixDigest = testCase.initial.prefixDigest;
    let entryCount = BigInt(testCase.initial.entryCount);
    for (const entry of testCase.feed) {
      if (BigInt(entry.committedAt) > BigInt(claim.upperCommitTs)) continue;
      prefixDigest = hexDigest(DOMAIN_STEP, bytes(prefixDigest), bytes(entry.entryDigest));
      entryCount += 1n;
      for (const member of entry.members) {
        const decoded = decodeCapsule(testCase.lineage, testCase.epoch, member);
        if (member.settlement.disposition !== "applied") continue;
        const group = bytes(member.groupIdHex);
        const actor = Buffer.from(group.slice(0, 16)).toString("hex");
        const counter = new DataView(group.buffer, group.byteOffset + 16, 8).getBigUint64(0);
        const existing = leaves.find((leaf) => leaf.actor === actor);
        const height = BigInt(member.settlement.causalHeight);
        if (existing) Object.assign(existing, { counter, height });
        else leaves.push({ actor, counter, height });
        facts.push(...decoded.registerFacts);
      }
    }
    const folded =
      facts.length === 0
        ? {
            stateRoot: testCase.initial.stateRoot,
            directoryRoot: testCase.initial.pageDirectoryRoot,
          }
        : deriveRegisterState(testCase.lineage, testCase.epoch, facts);
    result[name] = {
      entryCount: entryCount.toString(10),
      prefixDigest,
      contextRoot: deriveLiteralContextRoot(testCase.lineage, testCase.epoch, leaves),
      stateRoot: folded.stateRoot,
      pageDirectoryRoot: folded.directoryRoot,
      orderDirectoryRoot: testCase.initial.orderDirectoryRoot,
    };
  }
  return result;
};

const fieldLabel = ({ table, rowId, field }: FieldAddress): string => `${table}/${rowId}/${field}`;
const appRow = ({ table, rowId }: FieldAddress): string => `appRow:${table}/${rowId}`;
const clockLabel = (field: FieldAddress, epoch: string): string => `${fieldLabel(field)}:${epoch}`;
const transactionTrace = (
  transaction: OccTransaction,
  mutant?: OccClockMutant,
): TransactionTrace => {
  const reads = new Set<string>();
  const writes = new Set<string>();
  const feeds = new Set<string>();
  const clockReads = new Set<string>();
  const clockWrites = new Map<string, ClockNode>();
  const clocks = new Map<string, ClockLeaf[]>();
  const persistedClockNodes = new Map<string, ClockNode>();
  for (const clock of transaction.initialClocks) {
    const label = clockLabel(clock.field, clock.epoch);
    if (clocks.has(label)) throw new Error("duplicate initial OCC clock");
    clocks.set(label, structuredClone(clock.leaves));
    for (const [rootHash, node] of clockSnapshot(clock.leaves).nodes)
      persistedClockNodes.set(rootHash, node);
  }
  for (const [index, call] of transaction.calls.entries()) {
    const field = fieldLabel(call.field);
    reads.add(appRow(call.field));
    reads.add(`fieldLifecycle:${field}`);
    if (call.type === "admission") {
      const label = clockLabel(call.field, call.epoch);
      const before = clocks.get(label) ?? [];
      const existing = before.find((leaf) => leaf.actor === call.actor);
      const expectedCounter = existing ? existing.counter + 1n : 1n;
      const maximumHeight = before.reduce(
        (maximum, leaf) => (leaf.height > maximum ? leaf.height : maximum),
        0n,
      );
      if (BigInt(call.counter) !== expectedCounter || BigInt(call.height) !== maximumHeight + 1n)
        throw new Error("OCC admission clock transition is not literal and contiguous");
      const after = structuredClone(before);
      if (existing) {
        const target = after.find((leaf) => leaf.actor === call.actor)!;
        target.counter = BigInt(call.counter);
        target.height = BigInt(call.height);
      } else {
        after.push({
          actor: call.actor,
          counter: BigInt(call.counter),
          height: BigInt(call.height),
        });
      }
      const transition = clockTransition(before, after, new Set([call.actor]));
      for (const [rootHash] of transition.reads) clockReads.add(rootHash);
      const candidateWrites =
        mutant === "syntheticClockWriteFormula"
          ? Array.from(
              { length: 129 },
              (_, depth) =>
                [
                  `synthetic-${transaction.id}-${index}-${depth}`,
                  { bytes: new Uint8Array(), height: 0n, semanticHash: new Uint8Array(32) },
                ] as const,
            )
          : [...transition.after.nodes].filter(([rootHash]) => !persistedClockNodes.has(rootHash));
      for (const [rootHash, node] of candidateWrites) {
        if (!/^[0-9a-f]{64}$/.test(rootHash) || clockNodeRef(node.bytes) !== rootHash)
          throw new Error("OCC clock writes must be content-addressed canonical nodes");
        clockWrites.set(rootHash, node);
        persistedClockNodes.set(rootHash, node);
      }
      clocks.set(label, after);
      reads.add(`actorGuard:${field}:${call.epoch}:${call.actor}`);
      reads.add(`settlement:${field}:${call.group}`);
      reads.add(`contextPublication:${field}:${call.epoch}:${call.group}:author`);
      writes.add(`actorGuard:${field}:${call.epoch}:${call.actor}`);
      writes.add(`settlement:${field}:${call.group}`);
      writes.add(`capsule:${transaction.id}:${index}`);
      writes.add(`contextPublication:${field}:${call.epoch}:${call.group}:result`);
      writes.add(`replicaField:${field}:${call.epoch}:${call.replica}`);
      writes.add(`replicaAhead:${field}:${call.epoch}:${call.replica}:${call.group}`);
      const feed = `feed:${transaction.id}:${field}:${call.epoch}`;
      writes.add(feed);
      feeds.add(feed);
      if (call.plainRowWrite) writes.add(appRow(call.field));
    } else if (call.type === "restore") {
      writes.add(appRow(call.field));
      writes.add(`fieldLifecycle:${field}`);
      writes.add(`originOwner:${field}:${call.toEpoch}`);
    } else {
      reads.add(`replicaField:${field}:${call.epoch}:${call.replica}`);
      writes.add(`replicaField:${field}:${call.epoch}:${call.replica}`);
      writes.add(`checkpoint:${transaction.id}:${field}:${call.epoch}`);
    }
  }
  return {
    id: transaction.id,
    readKeys: [...reads].sort(),
    writeKeys: [...writes].sort(),
    feedWrites: [...feeds].sort(),
    immutableClockNodeReadKeys: [...clockReads].sort(),
    immutableClockNodeWriteKeys: [...clockWrites.keys()].sort(),
    immutableClockNodesRead: clockReads.size,
    immutableClockNodesWritten: clockWrites.size,
    documentsWritten: writes.size + clockWrites.size,
  };
};

export const parseOccCases = (value: unknown): OccCases => {
  const input = object(value, "occCases");
  exact(
    input,
    [
      "clockNodeHashWorkPerAppliedMemberUpperBound",
      "maximumReceiptAppliedActors",
      "maximumClockNodeHashWorkPerReceipt",
      "transactions",
      "comparisons",
      "expectedMultiFieldFeedWrites",
    ],
    "occCases",
  );
  const parseField = (fieldValue: unknown, fieldPath: string): FieldAddress => {
    const field = object(fieldValue, fieldPath);
    exact(field, ["table", "rowId", "field"], fieldPath);
    return {
      table: text(field.table, `${fieldPath}.table`),
      rowId: text(field.rowId, `${fieldPath}.rowId`),
      field: text(field.field, `${fieldPath}.field`),
    };
  };
  const parseClockLeaf = (value: unknown, path: string): ClockLeaf => {
    const leaf = object(value, path);
    exact(leaf, ["actor", "counter", "height"], path);
    return {
      actor: fixedHex(leaf.actor, 16, `${path}.actor`),
      counter: BigInt(decimal(leaf.counter, `${path}.counter`)),
      height: BigInt(decimal(leaf.height, `${path}.height`)),
    };
  };
  const parseCall = (value: unknown, path: string): OccCall => {
    const call = object(value, path);
    const type = text(call.type, `${path}.type`);
    if (type === "admission") {
      exact(
        call,
        [
          "type",
          "field",
          "epoch",
          "actor",
          "counter",
          "height",
          "replica",
          "group",
          "plainRowWrite",
        ],
        path,
      );
      if (typeof call.plainRowWrite !== "boolean")
        throw new TypeError(`${path}.plainRowWrite must be boolean`);
      return {
        type,
        field: parseField(call.field, `${path}.field`),
        epoch: decimal(call.epoch, `${path}.epoch`),
        actor: fixedHex(call.actor, 16, `${path}.actor`),
        counter: decimal(call.counter, `${path}.counter`),
        height: decimal(call.height, `${path}.height`),
        replica: text(call.replica, `${path}.replica`),
        group: text(call.group, `${path}.group`),
        plainRowWrite: call.plainRowWrite,
      };
    }
    if (type === "restore") {
      exact(call, ["type", "field", "fromEpoch", "toEpoch"], path);
      return {
        type,
        field: parseField(call.field, `${path}.field`),
        fromEpoch: decimal(call.fromEpoch, `${path}.fromEpoch`),
        toEpoch: decimal(call.toEpoch, `${path}.toEpoch`),
      };
    }
    if (type === "checkpoint") {
      exact(call, ["type", "field", "epoch", "replica"], path);
      return {
        type,
        field: parseField(call.field, `${path}.field`),
        epoch: decimal(call.epoch, `${path}.epoch`),
        replica: text(call.replica, `${path}.replica`),
      };
    }
    throw new TypeError(`${path}.type is unsupported`);
  };
  const result: OccCases = {
    clockNodeHashWorkPerAppliedMemberUpperBound: positive(
      input.clockNodeHashWorkPerAppliedMemberUpperBound,
      "occCases.clockNodeHashWorkPerAppliedMemberUpperBound",
    ),
    maximumReceiptAppliedActors: positive(
      input.maximumReceiptAppliedActors,
      "occCases.maximumReceiptAppliedActors",
    ),
    maximumClockNodeHashWorkPerReceipt: positive(
      input.maximumClockNodeHashWorkPerReceipt,
      "occCases.maximumClockNodeHashWorkPerReceipt",
    ),
    transactions: list(input.transactions, "occCases.transactions", (value, path) => {
      const transaction = object(value, path);
      exact(transaction, ["id", "initialClocks", "calls"], path);
      return {
        id: text(transaction.id, `${path}.id`),
        initialClocks: list(transaction.initialClocks, `${path}.initialClocks`, (value, path) => {
          const clock = object(value, path);
          exact(clock, ["field", "epoch", "leaves"], path);
          return {
            field: parseField(clock.field, `${path}.field`),
            epoch: decimal(clock.epoch, `${path}.epoch`),
            leaves: list(clock.leaves, `${path}.leaves`, parseClockLeaf),
          };
        }),
        calls: list(transaction.calls, `${path}.calls`, parseCall),
      };
    }),
    comparisons: list(input.comparisons, "occCases.comparisons", (value, path) => {
      const comparison = object(value, path);
      exact(comparison, ["left", "right", "expectedConflicts"], path);
      return {
        left: text(comparison.left, `${path}.left`),
        right: text(comparison.right, `${path}.right`),
        expectedConflicts: list(comparison.expectedConflicts, `${path}.expectedConflicts`, text),
      };
    }),
    expectedMultiFieldFeedWrites: list(
      input.expectedMultiFieldFeedWrites,
      "occCases.expectedMultiFieldFeedWrites",
      text,
    ),
  };
  if (
    result.clockNodeHashWorkPerAppliedMemberUpperBound !== 129 ||
    result.maximumClockNodeHashWorkPerReceipt !==
      result.clockNodeHashWorkPerAppliedMemberUpperBound * result.maximumReceiptAppliedActors
  )
    throw new TypeError("occCases sparse-clock hash-work bound is inconsistent");
  return result;
};

export const executeOccCases = (
  fixture: OccCases,
  mutant?: OccClockMutant,
): { transactions: TransactionTrace[]; comparisons: string[][] } => {
  const transactions = fixture.transactions.map((transaction) =>
    transactionTrace(transaction, mutant),
  );
  const byId = new Map(transactions.map((transaction) => [transaction.id, transaction]));
  const comparisons = fixture.comparisons.map(({ left, right }) => {
    const leftTrace = byId.get(left);
    const rightTrace = byId.get(right);
    if (!leftTrace || !rightTrace) throw new Error("OCC comparison names an unknown transaction");
    const leftReads = new Set(leftTrace.readKeys);
    const leftWrites = new Set(leftTrace.writeKeys);
    const rightReads = new Set(rightTrace.readKeys);
    const rightWrites = new Set(rightTrace.writeKeys);
    return [
      ...new Set([
        ...leftTrace.writeKeys.filter((key) => rightReads.has(key) || rightWrites.has(key)),
        ...rightTrace.writeKeys.filter((key) => leftReads.has(key) || leftWrites.has(key)),
      ]),
    ].sort();
  });
  return { transactions, comparisons };
};

export const parseCommitTsWitness = (value: unknown): CommitTsWitness => {
  const input = object(value, "commitTsWitness");
  exact(
    input,
    [
      "status",
      "convexVersion",
      "waves",
      "namespaces",
      "baton",
      "rowFields",
      "assertions",
      "forbiddenClocks",
    ],
    "commitTsWitness",
  );
  const waves = list(input.waves, "commitTsWitness.waves", positive);
  const namespaces = list(input.namespaces, "commitTsWitness.namespaces", text);
  if (waves.length !== 2 || waves[0] !== 384 || waves[1] !== 384)
    throw new TypeError("commitTsWitness must retain two 384-write waves");
  if (namespaces.join("\0") !== "component\0root")
    throw new TypeError("commitTsWitness namespaces are not canonical");
  if (input.status !== "requires-real-deployment")
    throw new TypeError("commitTsWitness cannot claim local proof");
  return {
    status: input.status,
    convexVersion: input.convexVersion as "1.45.0",
    waves: [waves[0]!, waves[1]!],
    namespaces: ["component", "root"],
    baton: input.baton as "one-deployment-owned-row",
    rowFields: list(input.rowFields, "commitTsWitness.rowFields", text),
    assertions: list(input.assertions, "commitTsWitness.assertions", text),
    forbiddenClocks: list(input.forbiddenClocks, "commitTsWitness.forbiddenClocks", text),
  };
};
