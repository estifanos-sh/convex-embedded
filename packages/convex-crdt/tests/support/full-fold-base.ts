import { createHash } from "node:crypto";

type FieldLineage =
  | { kind: "final"; table: string; hostedRowId: string; field: string }
  | { kind: "provisional"; digestHex: string };
export type Scope = { lineage: FieldLineage; epoch: string };
export type FullFoldFixture = {
  format: string;
  status: string;
  canonicalRoots: CanonicalRootVector[];
  splitScopeRestore: SplitScopeRestore;
};

type SplitScopeRestore = {
  lineage: FieldLineage;
  sourceEpoch: string;
  restoredEpoch: string;
  actorClockRootHashHex: string;
  actorClockRootHeight: string;
  sourceRoots: { stateRoot: NodeRef; pageDirectoryRoot: NodeRef; orderDirectoryRoot: NodeRef };
  restoredRoots: { stateRoot: NodeRef; pageDirectoryRoot: NodeRef; orderDirectoryRoot: NodeRef };
  nestedRestoreRoots: {
    stateRoot: NodeRef;
    pageDirectoryRoot: NodeRef;
    orderDirectoryRoot: NodeRef;
  };
  boundedTransitions: {
    restoreStatePageOrderNodeWrites: 0;
    firstPostRestoreEdit: {
      sourceOrderDirectoryRootHex: string;
      restoredOrderDirectoryRootHex: string;
      editedOrderDirectoryRootHex: string;
      nodesRead: number;
      nodesWritten: number;
    };
    wholeLineageRewriteMutant: { nodesWritten: number };
    staleOldEpoch: {
      presentedEpoch: string;
      activeEpoch: string;
      disposition: "staleEpoch";
      settlementCausalScopeHex: string;
      currentCausalScopeWrites: 0;
    };
  };
  expected: {
    stateScopeHex: string;
    sourceCausalScopeHex: string;
    restoredCausalScopeHex: string;
    sourceContextDigestHex: string;
    restoredContextDigestHex: string;
    byteIdenticalRootReuse: boolean;
    nestedOverlayDepth: 0;
  };
};

export const deriveStaleRestoreAdmission = (
  vector: SplitScopeRestore,
): SplitScopeRestore["boundedTransitions"]["staleOldEpoch"] => {
  if (vector.sourceEpoch === vector.restoredEpoch) throw new Error("restore epochs must differ");
  const stateScope = canonicalLineageKey(vector.lineage);
  return {
    presentedEpoch: vector.sourceEpoch,
    activeEpoch: vector.restoredEpoch,
    disposition: "staleEpoch",
    settlementCausalScopeHex: Buffer.from(
      canonicalConcat(stateScope, canonicalU64(vector.sourceEpoch)),
    ).toString("hex"),
    currentCausalScopeWrites: 0,
  };
};

type NodeRef = {
  family: "clock" | "state" | "directory" | "settlement" | "visibility" | "register";
  codec: number;
  canonicalLength: number;
  rootHash: string;
};
type SettlementFact = {
  groupIdHex: string;
  outerOwnerHex: string;
  causalHeight: string;
  authorContextRootHex: string;
  canonicalGroupLength: number;
  groupFingerprintHex: string;
  disposition: number;
  appliedKind: null | "ordinary" | "visibility";
};
type RestoreOrigin = {
  revId: string;
  sourceEpoch: string;
  sourceThroughCommitTs: string | null;
  sourceEntryCount: string;
  sourcePrefixDigestHex: string;
  sourceContextRootHex: string;
  sourceClockRoot: NodeRef;
  sourceMaximumHeight: string;
  sourceStateRoot: NodeRef;
  sourcePageDirectoryRoot: NodeRef;
  sourceOrderDirectoryRoot: NodeRef;
  sourceSettlementRoot: NodeRef;
  sourceRetentionRootHex: string;
  sourceSemanticRootHex: string;
};
export type CanonicalRootVector = {
  name: string;
  scope: Scope;
  throughCommitTs: string | null;
  entryCount: string;
  prefixDigestHex: string;
  contextRootHex: string;
  clockRoot: NodeRef;
  maximumHeight: string;
  stateRoot: NodeRef;
  pageDirectoryRoot: NodeRef;
  orderDirectoryRoot: NodeRef;
  settlementFacts: SettlementFact[];
  generatedSettlementFacts: { count: number; firstActorByte: number };
  rootKind: number;
  restoreOrigin: RestoreOrigin | null;
  expected: CanonicalRoots;
};
export type CanonicalRoots = {
  settlementPages: {
    prefixBits: number;
    prefixHex: string;
    recordCount: number;
    nodeRef: NodeRef;
  }[];
  settlementTreeNodes: {
    kind: "leaf" | "branch";
    prefixBits: number;
    prefixHex: string;
    recordCount: number;
    nodeRef: NodeRef;
  }[];
  settlementTreeRoot: NodeRef;
  settlementRootBytesHex: string;
  settlementRoot: NodeRef;
  rootKindHex: string;
  restoreOriginBytesHex: string;
  retentionPreimageHex: string;
  retentionRootHex: string;
  semanticPreimageHex: string;
  semanticRootHex: string;
};

const canonicalUtf8 = (value: string): Uint8Array => new TextEncoder().encode(value);
const canonicalRaw = (value: string): Uint8Array => Uint8Array.from(Buffer.from(value, "hex"));
const canonicalConcat = (...parts: Uint8Array[]): Uint8Array => {
  const output = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let offset = 0;
  for (const part of parts) {
    output.set(part, offset);
    offset += part.length;
  }
  return output;
};
const canonicalU8 = (value: number): Uint8Array => Uint8Array.of(value);
const canonicalU16 = (value: number): Uint8Array => {
  const output = new Uint8Array(2);
  new DataView(output.buffer).setUint16(0, value);
  return output;
};
const canonicalU32 = (value: number): Uint8Array => {
  const output = new Uint8Array(4);
  new DataView(output.buffer).setUint32(0, value);
  return output;
};
const canonicalU64 = (value: string): Uint8Array => {
  const output = new Uint8Array(8);
  new DataView(output.buffer).setBigUint64(0, BigInt(value));
  return output;
};
const canonicalI64 = (value: string): Uint8Array => {
  const output = new Uint8Array(8);
  new DataView(output.buffer).setBigInt64(0, BigInt(value));
  return output;
};
const canonicalVu32 = (value: number): Uint8Array => {
  const output: number[] = [];
  let remaining = value;
  do {
    let octet = remaining & 0x7f;
    remaining = Math.floor(remaining / 128);
    if (remaining !== 0) octet |= 0x80;
    output.push(octet);
  } while (remaining !== 0);
  return Uint8Array.from(output);
};
const canonicalHash = (bytes: Uint8Array): string =>
  createHash("sha256").update(bytes).digest("hex");
const canonicalLineageKey = (lineage: FieldLineage): Uint8Array => {
  const body =
    lineage.kind === "final"
      ? canonicalConcat(
          canonicalU32(canonicalUtf8(lineage.table).length),
          canonicalUtf8(lineage.table),
          canonicalU32(canonicalUtf8(lineage.hostedRowId).length),
          canonicalUtf8(lineage.hostedRowId),
          canonicalU32(canonicalUtf8(lineage.field).length),
          canonicalUtf8(lineage.field),
        )
      : canonicalRaw(lineage.digestHex);
  return canonicalRaw(
    canonicalHash(
      canonicalConcat(
        canonicalUtf8("convex-crdt/field-lineage-key/v1\0"),
        canonicalU8(lineage.kind === "final" ? 0 : 1),
        canonicalU32(body.length),
        body,
      ),
    ),
  );
};
const canonicalScope = (scope: Scope): Uint8Array =>
  canonicalConcat(canonicalLineageKey(scope.lineage), canonicalU64(scope.epoch));
const familyTag = (family: NodeRef["family"]): number =>
  ({ clock: 0, state: 1, directory: 2, settlement: 3, visibility: 4, register: 7 })[family];
const encodeCanonicalRef = (ref: NodeRef): Uint8Array =>
  canonicalConcat(
    canonicalU8(familyTag(ref.family)),
    canonicalU16(ref.codec),
    canonicalU32(ref.canonicalLength),
    canonicalRaw(ref.rootHash),
  );
const canonicalNodeRef = (family: NodeRef["family"], bytes: Uint8Array): NodeRef => ({
  family,
  codec: 1,
  canonicalLength: bytes.length,
  rootHash: canonicalHash(
    canonicalConcat(
      canonicalUtf8("convex-crdt/node-content/v1\0"),
      canonicalU8(familyTag(family)),
      canonicalU16(1),
      canonicalU32(bytes.length),
      bytes,
    ),
  ),
});
const settlementFactBytes = (fact: SettlementFact): Uint8Array => {
  const appliedKind =
    fact.appliedKind === null
      ? new Uint8Array()
      : canonicalU8(fact.appliedKind === "ordinary" ? 0 : 1);
  if ((fact.disposition === 0) !== (fact.appliedKind !== null))
    throw new Error("settlement applied-kind mismatch");
  if (fact.disposition < 0 || fact.disposition > 6)
    throw new Error("settlement disposition is not durably reachable");
  return canonicalConcat(
    canonicalRaw(fact.outerOwnerHex),
    canonicalU64(fact.causalHeight),
    canonicalRaw(fact.authorContextRootHex),
    canonicalU32(fact.canonicalGroupLength),
    canonicalRaw(fact.groupFingerprintHex),
    canonicalU8(fact.disposition),
    appliedKind,
  );
};

type EncodedSettlement = { fact: SettlementFact; route: Uint8Array; frame: Uint8Array };
const settlementRoute = (groupIdHex: string): Uint8Array =>
  canonicalRaw(
    canonicalHash(
      canonicalConcat(
        canonicalUtf8("convex-crdt/page-route/v1\0"),
        canonicalU8(3),
        canonicalRaw(groupIdHex),
      ),
    ),
  );
const settlementRouteBit = (route: Uint8Array, depth: number): number =>
  (route[Math.floor(depth / 8)]! >> (7 - (depth % 8))) & 1;
const settlementPrefix = (route: Uint8Array, bits: number): Uint8Array => {
  const prefix = route.slice(0, Math.ceil(bits / 8));
  if (bits % 8 !== 0 && prefix.length !== 0) prefix[prefix.length - 1] &= 0xff << (8 - (bits % 8));
  return prefix;
};
const encodeSettlementPage = (
  scope: Scope,
  records: EncodedSettlement[],
  prefixBits: number,
): Uint8Array => {
  let offset = 0;
  const offsets = records.map(({ frame }) => {
    const current = offset;
    offset += frame.length;
    return current;
  });
  return canonicalConcat(
    canonicalUtf8("convex-crdt/family-page/v1\0"),
    canonicalScope(scope),
    canonicalU8(3),
    canonicalU8(0),
    canonicalU16(prefixBits),
    settlementPrefix(records[0]!.route, prefixBits),
    canonicalVu32(records.length),
    ...offsets.map(canonicalU32),
    ...records.map(({ frame }) => frame),
  );
};
const partitionSettlement = (
  scope: Scope,
  records: EncodedSettlement[],
  depth = 0,
): CanonicalRoots["settlementPages"] => {
  if (records.length === 0) return [];
  const bytes = encodeSettlementPage(scope, records, depth);
  if (bytes.length <= 16_384 || records.length === 1 || depth === 256) {
    if (bytes.length > 32_768) throw new Error("settlement record exceeds page maximum");
    return [
      {
        prefixBits: depth,
        prefixHex: Buffer.from(settlementPrefix(records[0]!.route, depth)).toString("hex"),
        recordCount: records.length,
        nodeRef: canonicalNodeRef("settlement", bytes),
      },
    ];
  }
  const left = records.filter(({ route }) => settlementRouteBit(route, depth) === 0);
  const right = records.filter(({ route }) => settlementRouteBit(route, depth) === 1);
  return [
    ...partitionSettlement(scope, left, depth + 1),
    ...partitionSettlement(scope, right, depth + 1),
  ];
};
type SettlementTreeNode = CanonicalRoots["settlementTreeNodes"][number] & {
  bytes: Uint8Array;
};
const settlementPaddedPrefix = (prefixHex: string): Uint8Array => {
  const output = new Uint8Array(32);
  output.set(canonicalRaw(prefixHex));
  return output;
};
const settlementCommonPrefix = (pages: CanonicalRoots["settlementPages"]): number => {
  if (pages.length === 1) return pages[0]!.prefixBits;
  const first = settlementPaddedPrefix(pages[0]!.prefixHex);
  const last = settlementPaddedPrefix(pages.at(-1)!.prefixHex);
  const limit = Math.min(...pages.map(({ prefixBits }) => prefixBits));
  let bits = 0;
  while (bits < limit && settlementRouteBit(first, bits) === settlementRouteBit(last, bits))
    bits += 1;
  return bits;
};
const settlementTreeBytes = (
  scope: Scope,
  kind: "leaf" | "branch",
  prefixBits: number,
  prefix: Uint8Array,
  recordCount: number,
  refs: NodeRef[],
): Uint8Array =>
  canonicalConcat(
    canonicalUtf8("convex-crdt/page-tree-node/v1\0"),
    canonicalScope(scope),
    canonicalU8(3),
    canonicalU8(0),
    canonicalU8(kind === "leaf" ? 0 : 1),
    canonicalU16(prefixBits),
    prefix,
    canonicalVu32(recordCount),
    ...refs.map(encodeCanonicalRef),
  );
const buildSettlementTree = (
  scope: Scope,
  pages: CanonicalRoots["settlementPages"],
): { root: NodeRef; nodes: SettlementTreeNode[] } => {
  if (pages.length === 0) throw new Error("settlement tree cannot be empty");
  if (pages.length === 1) {
    const page = pages[0]!;
    const prefix = canonicalRaw(page.prefixHex);
    const bytes = settlementTreeBytes(scope, "leaf", page.prefixBits, prefix, page.recordCount, [
      page.nodeRef,
    ]);
    const node: SettlementTreeNode = {
      kind: "leaf",
      prefixBits: page.prefixBits,
      prefixHex: page.prefixHex,
      recordCount: page.recordCount,
      bytes,
      nodeRef: canonicalNodeRef("directory", bytes),
    };
    return { root: node.nodeRef, nodes: [node] };
  }
  const prefixBits = settlementCommonPrefix(pages);
  const leftPages = pages.filter(
    (page) => settlementRouteBit(settlementPaddedPrefix(page.prefixHex), prefixBits) === 0,
  );
  const rightPages = pages.filter(
    (page) => settlementRouteBit(settlementPaddedPrefix(page.prefixHex), prefixBits) === 1,
  );
  if (leftPages.length === 0 || rightPages.length === 0)
    throw new Error("settlement radix branch is not canonical");
  const left = buildSettlementTree(scope, leftPages);
  const right = buildSettlementTree(scope, rightPages);
  const prefix = settlementPrefix(settlementPaddedPrefix(pages[0]!.prefixHex), prefixBits);
  const recordCount = pages.reduce((sum, page) => sum + page.recordCount, 0);
  const bytes = settlementTreeBytes(scope, "branch", prefixBits, prefix, recordCount, [
    left.root,
    right.root,
  ]);
  const node: SettlementTreeNode = {
    kind: "branch",
    prefixBits,
    prefixHex: Buffer.from(prefix).toString("hex"),
    recordCount,
    bytes,
    nodeRef: canonicalNodeRef("directory", bytes),
  };
  return { root: node.nodeRef, nodes: [...left.nodes, ...right.nodes, node] };
};
const generatedSettlementFacts = (
  generator: CanonicalRootVector["generatedSettlementFacts"],
): SettlementFact[] =>
  Array.from({ length: generator.count }, (_, offset) => {
    const actorByte = generator.firstActorByte + offset;
    if (actorByte <= 0 || actorByte > 255) throw new Error("generated actor byte overflow");
    const actor = "00".repeat(15) + actorByte.toString(16).padStart(2, "0");
    const index = canonicalU16(actorByte);
    const applied = actorByte % 2 === 0;
    return {
      groupIdHex: `${actor}${"00".repeat(7)}01`,
      outerOwnerHex: actorByte.toString(16).padStart(2, "0").repeat(32),
      causalHeight: String(actorByte),
      authorContextRootHex: canonicalHash(
        canonicalConcat(canonicalUtf8("convex-crdt/generated-settlement-context/v1\0"), index),
      ),
      canonicalGroupLength: 100 + actorByte,
      groupFingerprintHex: canonicalHash(
        canonicalConcat(canonicalUtf8("convex-crdt/generated-settlement-fingerprint/v1\0"), index),
      ),
      disposition: applied ? 0 : 1,
      appliedKind: applied ? "ordinary" : null,
    };
  });

export const deriveCanonicalFullFoldRoots = (vector: CanonicalRootVector): CanonicalRoots => {
  const facts = [
    ...vector.settlementFacts,
    ...generatedSettlementFacts(vector.generatedSettlementFacts),
  ].sort((left, right) =>
    Buffer.from(left.groupIdHex, "hex").compare(Buffer.from(right.groupIdHex, "hex")),
  );
  if (new Set(facts.map(({ groupIdHex }) => groupIdHex)).size !== facts.length)
    throw new Error("duplicate settlement group identity");
  const records = facts.map((fact) => {
    const bytes = settlementFactBytes(fact);
    const route = settlementRoute(fact.groupIdHex);
    const factBytes = canonicalConcat(
      route,
      canonicalVu32(24),
      canonicalRaw(fact.groupIdHex),
      new Uint8Array(33),
      canonicalU8(0),
      canonicalVu32(bytes.length),
      bytes,
    );
    return {
      fact,
      route,
      frame: canonicalConcat(canonicalVu32(factBytes.length), factBytes),
    };
  });
  records.sort(
    (left, right) =>
      Buffer.from(left.route).compare(Buffer.from(right.route)) ||
      Buffer.from(left.fact.groupIdHex, "hex").compare(Buffer.from(right.fact.groupIdHex, "hex")),
  );
  const settlementPages = partitionSettlement(vector.scope, records);
  const settlementTree = buildSettlementTree(vector.scope, settlementPages);
  const settlementRootBytes = canonicalConcat(
    canonicalUtf8("convex-crdt/settlement-root/v1\0"),
    canonicalScope(vector.scope),
    canonicalU64(String(facts.length)),
    encodeCanonicalRef(settlementTree.root),
  );
  const settlementRoot = canonicalNodeRef("settlement", settlementRootBytes);
  const rootKind = canonicalU8(vector.rootKind);
  const restoreOriginBytes = vector.restoreOrigin
    ? (() => {
        const origin = vector.restoreOrigin;
        const rev = canonicalUtf8(origin.revId);
        return canonicalConcat(
          canonicalU16(rev.length),
          rev,
          canonicalU64(origin.sourceEpoch),
          canonicalU8(origin.sourceThroughCommitTs === null ? 0 : 1),
          ...(origin.sourceThroughCommitTs === null
            ? []
            : [canonicalI64(origin.sourceThroughCommitTs)]),
          canonicalU64(origin.sourceEntryCount),
          canonicalRaw(origin.sourcePrefixDigestHex),
          canonicalRaw(origin.sourceContextRootHex),
          encodeCanonicalRef(origin.sourceClockRoot),
          encodeCanonicalRef(origin.sourceStateRoot),
          encodeCanonicalRef(origin.sourcePageDirectoryRoot),
          encodeCanonicalRef(origin.sourceOrderDirectoryRoot),
          encodeCanonicalRef(origin.sourceSettlementRoot),
          canonicalU64(origin.sourceMaximumHeight),
          canonicalRaw(origin.sourceRetentionRootHex),
          canonicalRaw(origin.sourceSemanticRootHex),
        );
      })()
    : new Uint8Array();
  const retentionPreimage = canonicalConcat(
    canonicalUtf8("convex-crdt/epoch-retention/v1\0"),
    canonicalScope(vector.scope),
    rootKind,
    canonicalU8(vector.restoreOrigin === null ? 0 : 1),
    restoreOriginBytes,
  );
  const retentionRootHex = canonicalHash(retentionPreimage);
  const semanticPreimage = canonicalConcat(
    canonicalUtf8("convex-crdt/full-fold-base/v1\0"),
    canonicalScope(vector.scope),
    canonicalU8(vector.throughCommitTs === null ? 0 : 1),
    ...(vector.throughCommitTs === null ? [] : [canonicalI64(vector.throughCommitTs)]),
    canonicalU64(vector.entryCount),
    canonicalRaw(vector.prefixDigestHex),
    canonicalRaw(vector.contextRootHex),
    encodeCanonicalRef(vector.clockRoot),
    canonicalU64(vector.maximumHeight),
    encodeCanonicalRef(vector.stateRoot),
    encodeCanonicalRef(vector.pageDirectoryRoot),
    encodeCanonicalRef(vector.orderDirectoryRoot),
    encodeCanonicalRef(settlementRoot),
    canonicalRaw(retentionRootHex),
  );
  return {
    settlementPages,
    settlementTreeNodes: settlementTree.nodes.map(({ bytes: _bytes, ...node }) => node),
    settlementTreeRoot: settlementTree.root,
    settlementRootBytesHex: Buffer.from(settlementRootBytes).toString("hex"),
    settlementRoot,
    rootKindHex: Buffer.from(rootKind).toString("hex"),
    restoreOriginBytesHex: Buffer.from(restoreOriginBytes).toString("hex"),
    retentionPreimageHex: Buffer.from(retentionPreimage).toString("hex"),
    retentionRootHex,
    semanticPreimageHex: Buffer.from(semanticPreimage).toString("hex"),
    semanticRootHex: canonicalHash(semanticPreimage),
  };
};

export const deriveSplitScopeRestore = (
  vector: SplitScopeRestore,
): SplitScopeRestore["expected"] => {
  const stateScope = canonicalLineageKey(vector.lineage);
  const sourceCausalScope = canonicalConcat(stateScope, canonicalU64(vector.sourceEpoch));
  const restoredCausalScope = canonicalConcat(stateScope, canonicalU64(vector.restoredEpoch));
  const context = (scope: Uint8Array): string =>
    canonicalHash(
      canonicalConcat(
        canonicalU8(3),
        canonicalUtf8("convex-crdt-context/v1"),
        scope,
        canonicalRaw(vector.actorClockRootHashHex),
        canonicalU64(vector.actorClockRootHeight),
      ),
    );
  const rootsEqual = (
    left: SplitScopeRestore["sourceRoots"],
    right: SplitScopeRestore["sourceRoots"],
  ): boolean => JSON.stringify(left) === JSON.stringify(right);
  return {
    stateScopeHex: Buffer.from(stateScope).toString("hex"),
    sourceCausalScopeHex: Buffer.from(sourceCausalScope).toString("hex"),
    restoredCausalScopeHex: Buffer.from(restoredCausalScope).toString("hex"),
    sourceContextDigestHex: context(sourceCausalScope),
    restoredContextDigestHex: context(restoredCausalScope),
    byteIdenticalRootReuse:
      rootsEqual(vector.sourceRoots, vector.restoredRoots) &&
      rootsEqual(vector.sourceRoots, vector.nestedRestoreRoots),
    nestedOverlayDepth: 0,
  };
};

export const parseFullFoldFixture = (value: unknown): FullFoldFixture => {
  if (typeof value !== "object" || value === null || Array.isArray(value))
    throw new TypeError("fixture must be an object");
  const fixture = value as Record<string, unknown>;
  const keys = Object.keys(fixture).sort();
  if (keys.join(",") !== "canonicalRoots,format,splitScopeRestore,status")
    throw new TypeError("fixture has unknown or missing fields");
  if (fixture.format !== "convex-crdt-full-fold-base/v1" || fixture.status !== "reference-contract")
    throw new TypeError("unsupported full-fold fixture");
  if (!Array.isArray(fixture.canonicalRoots))
    throw new TypeError("canonicalRoots must be an array");
  return fixture as FullFoldFixture;
};
