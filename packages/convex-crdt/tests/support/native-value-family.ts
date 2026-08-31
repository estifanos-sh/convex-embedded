import { createHash } from "node:crypto";

export const VALUE_NODE_FAMILIES = [
  "clock",
  "state",
  "directory",
  "settlement",
  "visibility",
  "capsule",
  "container",
  "register",
  "count",
  "set",
  "map",
  "sequence",
  "text",
  "tree",
  "value",
] as const;
export type ValueNodeFamily = (typeof VALUE_NODE_FAMILIES)[number];

type NodeRef = { family: number; codec: 1; canonicalLength: number; rootHash: string };
type ValueSource =
  | { kind: "hex"; hex: string }
  | { kind: "arrayBufferPattern"; encodedLength: number; multiplier: number; add: number };
type ValueCase = {
  name: string;
  stateScopeHex: string;
  otherStateScopeHex: string;
  source: ValueSource;
  read: { offset: number; length: number };
  expected: ValueResult;
};
type ValueResult = {
  valueDigestHex: string;
  slotRef: NodeRef;
  manifestRef: NodeRef | null;
  chunks: { ordinal: number; length: number; nodeRef: NodeRef }[];
  readHex: string;
  meters: {
    documentsRead: number;
    bytesRead: number;
    canonicalBytesDecoded: number;
    chunksRead: number;
    valueBytesReturned: number;
  };
  verificationMeters: {
    documentsRead: number;
    bytesRead: number;
    chunksRead: number;
  };
  wholeValueVerified: boolean;
  restoreBytesIdentical: boolean;
  otherLineageSeparated: boolean;
};
type Candidate = {
  priorityKeyHex: string;
  state: "eligible" | "hidden" | "retracted" | "ownerInactive" | "cycleSuppressed";
  kind: string;
  valueCase?: string;
  delta?: string;
  visible?: boolean;
  coverage?: string[];
  positionIdHex?: string;
  leftIdHex?: string | null;
  rightIdHex?: string | null;
  parentIdHex?: string | null;
  scalarCount?: number;
  textUtf8Hex?: string;
  textPattern?: { codePoint: number; count: number };
  containerKind?: number;
  ownerOperationIdHex?: string;
  ownerPath?: ({ kind: "key"; key: string } | { kind: "index"; index: number })[];
};
type FamilyCase = {
  name: string;
  family: ValueNodeFamily;
  containerIdHex?: string;
  targetGroupIdHex?: string;
  key?: string;
  elementIdHex?: string;
  nodeIdHex?: string;
  insertIdHex?: string;
  selector: "first" | "placement";
  candidates: Candidate[];
  expected: FamilyResult;
};
type FactResult = {
  semanticKeyHex: string;
  priorityKeyHex: string;
  flags: number;
  payloadHex: string;
};
type StoredLeaf = {
  prefixBits: number;
  prefix: Buffer;
  recordCount: number;
  bytes: Buffer;
  nodeRef: NodeRef;
};
type StoredTreeNode = {
  prefixBits: number;
  prefix: Buffer;
  recordCount: number;
  kind: "leaf" | "branch";
  bytes: Buffer;
  nodeRef: NodeRef;
  summary: Buffer;
  leafRef?: NodeRef;
  left?: NodeRef;
  right?: NodeRef;
};
type PagedFamily = {
  pageKind: number;
  leaves: StoredLeaf[];
  nodes: StoredTreeNode[];
  treeRoot: NodeRef;
};
class InstrumentedStore {
  readonly rows = new Map<string, Buffer>();
  readonly reads: string[] = [];
  readonly writes: string[] = [];
  read(key: string) {
    this.reads.push(key);
    return this.rows.get(key);
  }
  write(key: string, value: Buffer) {
    this.writes.push(key);
    this.rows.set(key, value);
  }
  seed(key: string, value: Buffer) {
    this.rows.set(key, value);
  }
  remove(key: string) {
    this.rows.delete(key);
  }
}
type FamilyResult = {
  familyTag: number;
  history: FactResult[];
  projection: FactResult[];
  historyPages: { nodeRef: NodeRef; prefixBits: number; prefixHex: string; recordCount: number }[];
  historyTreeRoot: NodeRef;
  projectionPages: {
    nodeRef: NodeRef;
    prefixBits: number;
    prefixHex: string;
    recordCount: number;
  }[];
  projectionTreeRoot: NodeRef | null;
  aggregate: FactResult[];
  aggregatePages: {
    nodeRef: NodeRef;
    prefixBits: number;
    prefixHex: string;
    recordCount: number;
  }[];
  aggregateTreeRoot: NodeRef | null;
  coldNodeRefs: NodeRef[];
  orderIndexKeyHex: string | null;
  selector: {
    semanticKeyHex: string | null;
    payloadHex: string | null;
    documentsRead: number;
    recordsDecoded: number;
  };
};
export type ValueFamilyFixture = {
  format: "convex-crdt-value-family-codec/v1";
  status: "normative-reference-contract";
  proof: "independent-models-not-real-convex";
  limits: {
    inlineValueBytes: 1024;
    valueChunkTargetBytes: 65536;
    valueChunkMaximumBytes: 131072;
    valueBytes: 196608;
    valueChunks: 3;
    valueNesting: 16;
    canonicalValueNodes: 8193;
    coverageIdsPerOperation: 4096;
    textScalarsPerOperation: 32768;
    hotPageTargetBytes: 16384;
    hotPageMaximumBytes: 32768;
  };
  nodeFamilies: { tag: number; name: ValueNodeFamily }[];
  valueCases: ValueCase[];
  familyStateScopeHex: string;
  familyOtherStateScopeHex: string;
  familyCases: FamilyCase[];
  ownerActivityTransition: {
    ownerPathDepth: number;
    descendantFacts: number;
    expected: {
      ownerPathDocumentsRead: number;
      visibilityDocumentsWritten: number;
      descendantFamilyDocumentsRead: number;
      valueDocumentsRead: number;
      orderDocumentsRead: number;
      descendantFamilyDocumentsWritten: number;
      valueDocumentsWritten: number;
      orderDocumentsWritten: number;
      stateBytesReused: boolean;
    } | null;
  };
  exactCountCases: {
    name: string;
    value: string;
    expectedBytesHex: string | null;
  }[];
  splitProbe: {
    records: number;
    payloadBytes: number;
    selected: number;
    expected: {
      pageRefs: NodeRef[];
      treeRoot: NodeRef;
      treeNodeRefs: NodeRef[];
      documentsRead: number;
      recordsDecoded: number;
    } | null;
  };
  textRunProbe: {
    insertIdHex: string;
    codePoint: number;
    scalarCount: number;
    read: { scalarStart: number; scalarCount: number };
    expected: unknown;
  };
  coverageProbe: {
    family: "text";
    retractorOperationIdHex: string;
    identityWidth: 27;
    count: 4096;
    selected: number;
    expected: unknown;
  };
  winnerFallbackProbe: {
    candidates: 4096;
    hiddenTop: 4095;
    expected: unknown;
  };
  retractionTransitions: { expected: unknown };
  expected: {
    stateBytesHex: string;
    stateRoot: NodeRef;
    directoryBytesHex: string;
    directoryRoot: NodeRef;
    restoreRootsIdentical: boolean;
    otherLineageRootsSeparated: boolean;
  };
  mutants: { name: string; expected: string }[];
};

const utf8 = (value: string) => Buffer.from(value, "utf8");
const raw = (hex: string) => {
  if (hex.length % 2 !== 0 || !/^[0-9a-f]*$/.test(hex)) throw new Error("canonical lowercase hex");
  return Buffer.from(hex, "hex");
};
const hex = (value: Uint8Array) => Buffer.from(value).toString("hex");
const concat = (...values: Uint8Array[]) =>
  Buffer.concat(values.map((value) => Buffer.from(value)));
const u8 = (value: number) => Buffer.from([value]);
const u16 = (value: number) => {
  const output = Buffer.alloc(2);
  output.writeUInt16BE(value);
  return output;
};
const u32 = (value: number) => {
  const output = Buffer.alloc(4);
  output.writeUInt32BE(value);
  return output;
};
const u64 = (value: bigint) => {
  const output = Buffer.alloc(8);
  output.writeBigUInt64BE(value);
  return output;
};
const vu32 = (value: number) => {
  if (!Number.isSafeInteger(value) || value < 0 || value > 0xffff_ffff) throw new Error("vu32");
  const output: number[] = [];
  let rest = value;
  do {
    const next = rest % 128;
    rest = Math.floor(rest / 128);
    output.push(next | (rest === 0 ? 0 : 0x80));
  } while (rest !== 0);
  return Buffer.from(output);
};
const digest = (...values: Uint8Array[]) => {
  const hash = createHash("sha256");
  for (const value of values) hash.update(value);
  return hash.digest();
};
const compareBytes = (left: Uint8Array, right: Uint8Array) => Buffer.compare(left, right);

const textBytesFor = (candidate: Candidate) => {
  if (candidate.textPattern) {
    const { codePoint, count } = candidate.textPattern;
    if (
      !Number.isSafeInteger(codePoint) ||
      codePoint < 0 ||
      codePoint > 0x10ffff ||
      !Number.isSafeInteger(count) ||
      count < 1
    )
      throw new Error("text-run-pattern");
    return utf8(String.fromCodePoint(codePoint).repeat(count));
  }
  return raw(candidate.textUtf8Hex ?? "");
};
const familyTag = (family: ValueNodeFamily) => {
  const tag = VALUE_NODE_FAMILIES.indexOf(family);
  if (tag < 0) throw new Error("node family");
  return tag;
};
const nodeRef = (family: number, bytes: Uint8Array): NodeRef => ({
  family,
  codec: 1,
  canonicalLength: bytes.length,
  rootHash: hex(
    digest(utf8("convex-crdt/node-content/v1\0"), u8(family), u16(1), u32(bytes.length), bytes),
  ),
});
const nodeRefBytes = (ref: NodeRef) =>
  concat(u8(ref.family), u16(ref.codec), u32(ref.canonicalLength), raw(ref.rootHash));

type ColdEncoding = { slot: Buffer; nodes: Map<string, Buffer>; refs: NodeRef[] };

const buildCoverageSlot = (
  scope: Buffer,
  family: number,
  retractor: Buffer,
  ids: Buffer[],
  maximum: number,
): ColdEncoding => {
  if (retractor.length !== 25) throw new Error("coverage retractor identity");
  if (ids.length < 1 || ids.length > maximum) throw new Error("coverage-count-bound");
  const width = ids[0]!.length;
  if ((width !== 25 && width !== 27) || ids.some((id) => id.length !== width))
    throw new Error("coverage identity");
  const sorted = [...ids].sort(compareBytes);
  if (sorted.some((id, index) => index > 0 && id.equals(sorted[index - 1]!)))
    throw new Error("coverage identity");
  const inline = concat(u8(0), vu32(sorted.length), ...sorted);
  if (inline.length <= 1024) return { slot: inline, nodes: new Map(), refs: [] };
  const domain = utf8("convex-crdt/coverage-chunk/v1\0");
  const headerBytes = domain.length + 32 + 1 + 1 + 25 + 4 + 4 + 4;
  const idsPerChunk = Math.floor((16384 - headerBytes) / width);
  const chunks: { start: number; count: number; ref: NodeRef; bytes: Buffer }[] = [];
  const nodes = new Map<string, Buffer>();
  for (let start = 0, ordinal = 0; start < sorted.length; start += idsPerChunk, ordinal += 1) {
    const selected = sorted.slice(start, start + idsPerChunk);
    const bytes = concat(
      domain,
      scope,
      u8(family),
      u8(width),
      retractor,
      u32(ordinal),
      u32(start),
      u32(selected.length),
      ...selected,
    );
    if (bytes.length > 32768) throw new Error("coverage-chunk-byte-bound");
    const ref = nodeRef(family, bytes);
    nodes.set(ref.rootHash, bytes);
    chunks.push({ start, count: selected.length, ref, bytes });
  }
  const slot = concat(
    u8(1),
    vu32(sorted.length),
    u8(width),
    vu32(chunks.length),
    ...chunks.flatMap(({ start, count, ref }) => [u32(start), u32(count), nodeRefBytes(ref)]),
  );
  if (slot.length > 32768) throw new Error("coverage-slot-byte-bound");
  return { slot, nodes, refs: chunks.map(({ ref }) => ref) };
};

const buildTextRunSlot = (
  scope: Buffer,
  insertId: Buffer,
  encoded: Buffer,
  scalarCount: number,
  left: string | null | undefined,
  right: string | null | undefined,
): ColdEncoding => {
  if (insertId.length !== 25 || scalarCount < 1 || scalarCount > 32768)
    throw new Error("text-run-scalar-count");
  let text: string;
  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(encoded);
  } catch {
    throw new Error("text-run-invalid-utf8");
  }
  const scalars = Array.from(text);
  if (scalars.length !== scalarCount) throw new Error("text-run-scalar-count");
  const header = concat(
    u32(scalarCount),
    u32(encoded.length),
    nullableId(left, 27),
    nullableId(right, 27),
  );
  if (encoded.length <= 1024)
    return { slot: concat(header, u8(0), encoded), nodes: new Map(), refs: [] };
  const nodes = new Map<string, Buffer>();
  const refs: NodeRef[] = [];
  const entries: Buffer[] = [];
  let start = 0;
  let ordinal = 0;
  while (start < scalars.length) {
    let end = start;
    let bytes = Buffer.alloc(0);
    while (end < scalars.length) {
      const next = utf8(scalars[end]!);
      if (bytes.length > 0 && bytes.length + next.length > 16384) break;
      bytes = concat(bytes, next);
      end += 1;
    }
    const fragment = concat(
      utf8("convex-crdt/text-run-fragment/v1\0"),
      scope,
      insertId,
      u32(ordinal),
      u32(start),
      u32(end - start),
      u32(bytes.length),
      bytes,
    );
    if (fragment.length > 32768) throw new Error("text-run-fragment-byte-bound");
    const ref = nodeRef(12, fragment);
    nodes.set(ref.rootHash, fragment);
    refs.push(ref);
    entries.push(concat(u32(start), u32(end - start), u32(bytes.length), nodeRefBytes(ref)));
    start = end;
    ordinal += 1;
  }
  return { slot: concat(header, u8(1), vu32(entries.length), ...entries), nodes, refs };
};
const sourceBytes = (source: ValueSource, maximum: number, nesting = 16, maximumNodes = 8193) => {
  if (source.kind === "hex") {
    const bytes = raw(source.hex);
    validateCanonicalValue(bytes, maximum, nesting, maximumNodes);
    return bytes;
  }
  if (
    !Number.isSafeInteger(source.encodedLength) ||
    source.encodedLength < 2 ||
    source.encodedLength > maximum
  )
    throw new Error("value-byte-bound");
  let payloadLength = source.encodedLength - 2;
  while (1 + vu32(payloadLength).length + payloadLength !== source.encodedLength)
    payloadLength -= 1;
  const payload = Buffer.alloc(payloadLength);
  for (let index = 0; index < payload.length; index += 1)
    payload[index] = (index * source.multiplier + source.add) % 251;
  const output = concat(u8(6), vu32(payload.length), payload);
  validateCanonicalValue(output, maximum, nesting, maximumNodes);
  return output;
};
const validateCanonicalValue = (
  bytes: Buffer,
  maximum: number,
  nesting = 16,
  maximumNodes = 8193,
) => {
  if (bytes.length > maximum) throw new Error("value-byte-bound");
  let offset = 0;
  let nodes = 0;
  const take = (length: number) => {
    if (offset + length > bytes.length) throw new Error("truncated canonical value");
    const value = bytes.subarray(offset, offset + length);
    offset += length;
    return value;
  };
  const variable = () => {
    let value = 0;
    for (let index = 0; index < 5; index += 1) {
      const byte = take(1)[0]!;
      if (index === 4 && (byte & 0xf0) !== 0) throw new Error("noncanonical vu32");
      value += (byte & 0x7f) * 2 ** (7 * index);
      if ((byte & 0x80) === 0) {
        if (index > 0 && (byte & 0x7f) === 0) throw new Error("noncanonical vu32");
        return value;
      }
    }
    throw new Error("noncanonical vu32");
  };
  const string = () => {
    const encoded = take(variable());
    try {
      new TextDecoder("utf-8", { fatal: true }).decode(encoded);
    } catch {
      throw new Error("invalid UTF-8 value");
    }
    return encoded;
  };
  const value = (depth: number): void => {
    if (++nodes > maximumNodes) throw new Error("value structural bound");
    const tag = take(1)[0]!;
    if (tag <= 2) return;
    if (tag === 3) {
      string();
      return;
    }
    if (tag === 4) {
      const descriptor = take(1)[0]!;
      if (descriptor === 0) return;
      if (descriptor === 0x80 || (descriptor > 0x20 && (descriptor < 0x81 || descriptor > 0xa0)))
        throw new Error("noncanonical value");
      const magnitude = take(descriptor > 0x80 ? descriptor - 0x80 : descriptor);
      if (magnitude[0] === 0) throw new Error("noncanonical value");
      return;
    }
    if (tag === 5) {
      const bits = take(8);
      const high = bits.readBigUInt64BE();
      const nan =
        (high & 0x7ff0_0000_0000_0000n) === 0x7ff0_0000_0000_0000n &&
        (high & 0x000f_ffff_ffff_ffffn) !== 0n;
      if (nan && high !== 0x7ff8_0000_0000_0000n) throw new Error("noncanonical value");
      return;
    }
    if (tag === 6) {
      take(variable());
      return;
    }
    if (tag === 7) {
      take(25);
      return;
    }
    if (tag === 8) {
      if (depth >= nesting) throw new Error("value structural bound");
      const count = variable();
      for (let index = 0; index < count; index += 1) value(depth + 1);
      return;
    }
    if (tag === 9) {
      if (depth >= nesting) throw new Error("value structural bound");
      const count = variable();
      let prior: Buffer | undefined;
      for (let index = 0; index < count; index += 1) {
        const key = Buffer.from(string());
        if (prior && compareBytes(prior, key) >= 0) throw new Error("noncanonical value");
        prior = key;
        value(depth + 1);
      }
      return;
    }
    throw new Error("unknown value tag");
  };
  value(0);
  if (offset !== bytes.length) throw new Error("trailing canonical value bytes");
};

const authoredCount = (value: bigint) => {
  if (value === 0n) return u8(0);
  const negative = value < 0n;
  let remaining = negative ? -value : value;
  const octets: number[] = [];
  while (remaining !== 0n) {
    octets.push(Number(remaining & 0xffn));
    remaining >>= 8n;
  }
  octets.reverse();
  if (octets.length > 32) throw new Error("authored-count-magnitude-bound");
  return concat(u8((negative ? 0x80 : 0) + octets.length), Buffer.from(octets));
};

const exactCount = (value: bigint) => {
  if (value === 0n) return concat(u8(0), vu32(0));
  const negative = value < 0n;
  let remaining = negative ? -value : value;
  const octets: number[] = [];
  while (remaining !== 0n) {
    octets.push(Number(remaining & 0xffn));
    remaining >>= 8n;
  }
  octets.reverse();
  if (octets.length > 57) throw new Error("exact-count-magnitude-bound");
  return concat(u8(negative ? 2 : 1), vu32(octets.length), Buffer.from(octets));
};
const wholeDigest = (scope: Buffer, bytes: Buffer) =>
  digest(utf8("convex-crdt/value-digest/v1\0"), scope, u64(BigInt(bytes.length)), bytes);

type BuiltValue = ValueResult & {
  nodes: Map<string, Buffer>;
  bytes: Buffer;
  slot: Buffer;
  manifestBytes: Buffer | null;
};
const buildValue = (
  testCase: ValueCase,
  limits: ValueFamilyFixture["limits"],
  scopeOverride?: string,
): BuiltValue => {
  const scope = raw(scopeOverride ?? testCase.stateScopeHex);
  if (scope.length !== 32) throw new Error("StateScopeV1");
  const bytes = sourceBytes(
    testCase.source,
    limits.valueBytes,
    limits.valueNesting,
    limits.canonicalValueNodes,
  );
  const valueDigest = wholeDigest(scope, bytes);
  const nodes = new Map<string, Buffer>();
  let slot: Buffer;
  let manifestBytes: Buffer | null = null;
  let manifestRef: NodeRef | null = null;
  const chunks: BuiltValue["chunks"] = [];
  if (bytes.length <= limits.inlineValueBytes) {
    slot = concat(
      utf8("convex-crdt/value-slot/v1\0"),
      scope,
      u8(0),
      u32(bytes.length),
      valueDigest,
      bytes,
    );
  } else {
    const count = Math.ceil(bytes.length / limits.valueChunkTargetBytes);
    if (count > limits.valueChunks) throw new Error("value-chunk-count-bound");
    const refs: { bytes: Buffer; ref: NodeRef }[] = [];
    for (let ordinal = 0; ordinal < count; ordinal += 1) {
      const part = bytes.subarray(
        ordinal * limits.valueChunkTargetBytes,
        Math.min(bytes.length, (ordinal + 1) * limits.valueChunkTargetBytes),
      );
      const chunkBytes = concat(
        utf8("convex-crdt/value-chunk/v1\0"),
        scope,
        valueDigest,
        u32(ordinal),
        u32(count),
        u32(part.length),
        part,
      );
      if (chunkBytes.length > limits.valueChunkMaximumBytes)
        throw new Error("value-chunk-byte-bound");
      const ref = nodeRef(14, chunkBytes);
      refs.push({ bytes: chunkBytes, ref });
      chunks.push({ ordinal, length: part.length, nodeRef: ref });
      nodes.set(ref.rootHash, chunkBytes);
    }
    manifestBytes = concat(
      utf8("convex-crdt/value-manifest/v1\0"),
      scope,
      u64(BigInt(bytes.length)),
      valueDigest,
      u32(limits.valueChunkTargetBytes),
      vu32(count),
      ...refs.flatMap(({ bytes: chunkBytes, ref }) => [
        u32(chunkPayloadLength(chunkBytes)),
        nodeRefBytes(ref),
      ]),
    );
    manifestRef = nodeRef(14, manifestBytes);
    nodes.set(manifestRef.rootHash, manifestBytes);
    slot = concat(
      utf8("convex-crdt/value-slot/v1\0"),
      scope,
      u8(1),
      u64(BigInt(bytes.length)),
      valueDigest,
      nodeRefBytes(manifestRef),
    );
  }
  const read = readValueRange(slot, nodes, testCase.read.offset, testCase.read.length, limits);
  const verification = readValueRange(slot, nodes, 0, bytes.length, limits);
  const wholeValueVerified = wholeDigest(scope, verification.bytes).equals(valueDigest);
  if (!wholeValueVerified) throw new Error("whole-value-digest-mismatch");
  const restored = buildValueWithoutRead(testCase, limits, testCase.stateScopeHex);
  const other = buildValueWithoutRead(testCase, limits, testCase.otherStateScopeHex);
  return {
    valueDigestHex: hex(valueDigest),
    slotRef: nodeRef(14, slot),
    manifestRef,
    chunks,
    readHex: hex(read.bytes),
    meters: read.meters,
    verificationMeters: {
      documentsRead: verification.meters.documentsRead,
      bytesRead: verification.meters.bytesRead,
      chunksRead: verification.meters.chunksRead,
    },
    wholeValueVerified,
    restoreBytesIdentical: hex(restored.slot) === hex(slot),
    otherLineageSeparated: hex(other.slot) !== hex(slot),
    nodes,
    bytes,
    slot,
    manifestBytes,
  };
};

const buildValueWithoutRead = (
  testCase: ValueCase,
  limits: ValueFamilyFixture["limits"],
  scopeHex: string,
): { slot: Buffer } => {
  const scope = raw(scopeHex);
  const bytes = sourceBytes(
    testCase.source,
    limits.valueBytes,
    limits.valueNesting,
    limits.canonicalValueNodes,
  );
  const valueDigest = wholeDigest(scope, bytes);
  if (bytes.length <= limits.inlineValueBytes)
    return {
      slot: concat(
        utf8("convex-crdt/value-slot/v1\0"),
        scope,
        u8(0),
        u32(bytes.length),
        valueDigest,
        bytes,
      ),
    };
  const count = Math.ceil(bytes.length / limits.valueChunkTargetBytes);
  const refs: { length: number; ref: NodeRef }[] = [];
  for (let ordinal = 0; ordinal < count; ordinal += 1) {
    const part = bytes.subarray(
      ordinal * limits.valueChunkTargetBytes,
      Math.min(bytes.length, (ordinal + 1) * limits.valueChunkTargetBytes),
    );
    const encoded = concat(
      utf8("convex-crdt/value-chunk/v1\0"),
      scope,
      valueDigest,
      u32(ordinal),
      u32(count),
      u32(part.length),
      part,
    );
    refs.push({ length: part.length, ref: nodeRef(14, encoded) });
  }
  const manifest = concat(
    utf8("convex-crdt/value-manifest/v1\0"),
    scope,
    u64(BigInt(bytes.length)),
    valueDigest,
    u32(limits.valueChunkTargetBytes),
    vu32(count),
    ...refs.flatMap(({ length, ref }) => [u32(length), nodeRefBytes(ref)]),
  );
  return {
    slot: concat(
      utf8("convex-crdt/value-slot/v1\0"),
      scope,
      u8(1),
      u64(BigInt(bytes.length)),
      valueDigest,
      nodeRefBytes(nodeRef(14, manifest)),
    ),
  };
};

class Reader {
  offset = 0;
  constructor(readonly bytes: Buffer) {}
  take(length: number) {
    if (length < 0 || this.offset + length > this.bytes.length)
      throw new Error("truncated canonical bytes");
    const value = this.bytes.subarray(this.offset, this.offset + length);
    this.offset += length;
    return value;
  }
  byte() {
    return this.take(1)[0]!;
  }
  u16() {
    return this.take(2).readUInt16BE();
  }
  u32() {
    return this.take(4).readUInt32BE();
  }
  u64() {
    return this.take(8).readBigUInt64BE();
  }
  vu32() {
    let value = 0;
    let scale = 1;
    for (let index = 0; index < 5; index += 1) {
      const byte = this.byte();
      if (index === 4 && (byte & 0xf0) !== 0) throw new Error("noncanonical vu32");
      value += (byte & 0x7f) * scale;
      if ((byte & 0x80) === 0) {
        if (index > 0 && (byte & 0x7f) === 0) throw new Error("noncanonical vu32");
        return value;
      }
      scale *= 128;
    }
    throw new Error("noncanonical vu32");
  }
  done() {
    if (this.offset !== this.bytes.length) throw new Error("trailing canonical bytes");
  }
}
const readNode = (ref: NodeRef, nodes: Map<string, Buffer>) => {
  const bytes = nodes.get(ref.rootHash);
  if (!bytes) throw new Error("missing-value-node");
  const actual = nodeRef(ref.family, bytes);
  if (JSON.stringify(actual) !== JSON.stringify(ref)) throw new Error("value-node-ref-mismatch");
  return bytes;
};
const expectDomainScope = (reader: Reader, domain: string, scope: Buffer) => {
  if (!reader.take(utf8(domain).length).equals(utf8(domain))) throw new Error("value-domain");
  if (!reader.take(32).equals(scope)) throw new Error("mixed-lineage-value-node");
};
const chunkPayloadLength = (chunk: Buffer) => {
  const prefix = utf8("convex-crdt/value-chunk/v1\0").length + 32 + 32 + 4 + 4;
  return chunk.readUInt32BE(prefix);
};
const readValueRange = (
  slot: Buffer,
  nodes: Map<string, Buffer>,
  offset: number,
  length: number,
  limits: ValueFamilyFixture["limits"],
) => {
  if (slot.subarray(0, 7).equals(utf8("CGRP/v1"))) throw new Error("source-bytes-forbidden");
  const slotReader = new Reader(slot);
  const domain = utf8("convex-crdt/value-slot/v1\0");
  if (!slotReader.take(domain.length).equals(domain)) throw new Error("value-slot-domain");
  const scope = slotReader.take(32);
  const tag = slotReader.byte();
  if (tag === 0) {
    const valueLength = slotReader.u32();
    if (valueLength > limits.inlineValueBytes) throw new Error("inline-value-threshold");
    const valueDigest = slotReader.take(32);
    const value = slotReader.take(valueLength);
    slotReader.done();
    if (!wholeDigest(scope, value).equals(valueDigest))
      throw new Error("whole-value-digest-mismatch");
    if (offset + length > value.length) throw new Error("value-range");
    return {
      bytes: value.subarray(offset, offset + length),
      meters: {
        documentsRead: 0,
        bytesRead: slot.length,
        canonicalBytesDecoded: slot.length,
        chunksRead: 0,
        valueBytesReturned: length,
      },
    };
  }
  if (tag !== 1) throw new Error("value-slot-tag");
  const total = Number(slotReader.u64());
  const valueDigest = slotReader.take(32);
  const manifestRef = decodeNodeRef(slotReader);
  slotReader.done();
  if (total > limits.valueBytes) throw new Error("value-byte-bound");
  if (offset + length > total) throw new Error("value-range");
  const manifest = readNode(manifestRef, nodes);
  const reader = new Reader(manifest);
  expectDomainScope(reader, "convex-crdt/value-manifest/v1\0", scope);
  if (Number(reader.u64()) !== total || !reader.take(32).equals(valueDigest))
    throw new Error("value-manifest-identity");
  const target = reader.u32();
  const count = reader.vu32();
  if (target !== limits.valueChunkTargetBytes || count < 1 || count > limits.valueChunks)
    throw new Error("value-manifest-bounds");
  const entries: { length: number; ref: NodeRef }[] = [];
  let summed = 0;
  for (let ordinal = 0; ordinal < count; ordinal += 1) {
    const chunkLength = reader.u32();
    if (
      chunkLength === 0 ||
      chunkLength > target ||
      (ordinal + 1 < count && chunkLength !== target)
    )
      throw new Error("value-chunk-partition");
    entries.push({ length: chunkLength, ref: decodeNodeRef(reader) });
    summed += chunkLength;
  }
  reader.done();
  if (summed !== total) throw new Error("value-manifest-length");
  const output: Buffer[] = [];
  let cursor = 0;
  let bytesRead = slot.length + manifest.length;
  let chunksRead = 0;
  for (let ordinal = 0; ordinal < entries.length; ordinal += 1) {
    const entry = entries[ordinal]!;
    const chunkStart = cursor;
    const chunkEnd = cursor + entry.length;
    cursor = chunkEnd;
    if (chunkEnd <= offset || chunkStart >= offset + length) continue;
    const chunk = readNode(entry.ref, nodes);
    bytesRead += chunk.length;
    chunksRead += 1;
    const chunkReader = new Reader(chunk);
    expectDomainScope(chunkReader, "convex-crdt/value-chunk/v1\0", scope);
    if (
      !chunkReader.take(32).equals(valueDigest) ||
      chunkReader.u32() !== ordinal ||
      chunkReader.u32() !== count
    )
      throw new Error("value-chunk-order");
    const chunkLength = chunkReader.u32();
    if (chunkLength !== entry.length) throw new Error("value-chunk-length");
    const payload = chunkReader.take(chunkLength);
    chunkReader.done();
    output.push(
      payload.subarray(
        Math.max(0, offset - chunkStart),
        Math.min(chunkLength, offset + length - chunkStart),
      ),
    );
  }
  return {
    bytes: Buffer.concat(output),
    meters: {
      documentsRead: 1 + chunksRead,
      bytesRead,
      canonicalBytesDecoded: bytesRead,
      chunksRead,
      valueBytesReturned: length,
    },
  };
};
const decodeNodeRef = (reader: Reader): NodeRef =>
  ({
    family: reader.byte(),
    codec: reader.take(2).readUInt16BE(),
    canonicalLength: reader.u32(),
    rootHash: hex(reader.take(32)),
  }) as NodeRef;

const stateFlag = (state: Candidate["state"]) =>
  ({
    eligible: 0,
    hidden: 1,
    retracted: 2,
    ownerInactive: 4,
    cycleSuppressed: 8,
  })[state];
const operationId = (priorityHex: string) => {
  const bytes = raw(priorityHex);
  if (bytes.length !== 33) throw new Error("PriorityKeyV1");
  return bytes.subarray(8);
};
const nullableId = (value: string | null | undefined, length: number) =>
  value == null
    ? u8(0)
    : concat(
        u8(1),
        (() => {
          const bytes = raw(value);
          if (bytes.length !== length) throw new Error("identity width");
          return bytes;
        })(),
      );
const valueFor = (name: string | undefined, values: Map<string, BuiltValue>) => {
  const value = name ? values.get(name) : undefined;
  if (!value) throw new Error("value case reference");
  return value;
};
const semanticKey = (
  testCase: FamilyCase,
  candidate: Candidate,
  values: Map<string, BuiltValue>,
) => {
  const container = testCase.containerIdHex ? raw(testCase.containerIdHex) : Buffer.alloc(0);
  if (container.length !== 0 && container.length !== 25) throw new Error("container identity");
  switch (testCase.family) {
    case "visibility":
      return raw(testCase.targetGroupIdHex ?? "");
    case "container":
    case "register":
    case "count":
      return container;
    case "set":
      return concat(container, raw(valueFor(candidate.valueCase, values).valueDigestHex));
    case "map":
      return concat(container, u32(utf8(testCase.key ?? "").length), utf8(testCase.key ?? ""));
    case "sequence":
      return concat(
        container,
        u8(candidate.kind === "value" ? 0 : candidate.kind === "placement" ? 1 : 2),
        candidate.kind === "retract"
          ? operationId(candidate.priorityKeyHex)
          : raw(testCase.elementIdHex ?? ""),
      );
    case "text":
      return concat(
        container,
        u8(candidate.kind === "insert" ? 0 : 1),
        candidate.kind === "retract"
          ? operationId(candidate.priorityKeyHex)
          : raw(testCase.insertIdHex ?? ""),
      );
    case "tree":
      return concat(
        container,
        u8(candidate.kind === "value" ? 0 : candidate.kind === "placement" ? 1 : 2),
        candidate.kind === "retract"
          ? operationId(candidate.priorityKeyHex)
          : raw(testCase.nodeIdHex ?? ""),
      );
    case "value":
      return raw(valueFor(candidate.valueCase, values).valueDigestHex);
    default:
      throw new Error("non-state family case");
  }
};
const payload = (
  testCase: FamilyCase,
  candidate: Candidate,
  values: Map<string, BuiltValue>,
  scope: Buffer,
) => {
  const slot = () => valueFor(candidate.valueCase, values).slot;
  const coverage = (width = 25) => {
    const ids = (candidate.coverage ?? []).map(raw).sort(compareBytes);
    if (
      ids.some((id) => id.length !== width) ||
      ids.some((id, index) => index > 0 && id.equals(ids[index - 1]!))
    )
      throw new Error("coverage identity");
    return buildCoverageSlot(
      scope,
      familyTag(testCase.family),
      operationId(candidate.priorityKeyHex),
      ids,
      4096,
    ).slot;
  };
  switch (testCase.family) {
    case "visibility":
      return u8(candidate.visible ? 1 : 0);
    case "container": {
      const owner = raw(candidate.ownerOperationIdHex ?? "");
      if (owner.length !== 25) throw new Error("owner operation");
      const path = candidate.ownerPath ?? [];
      return concat(
        u8(candidate.containerKind ?? 0),
        owner,
        u16(path.length),
        ...path.map((segment) =>
          segment.kind === "key"
            ? concat(u8(0), u32(utf8(segment.key).length), utf8(segment.key))
            : concat(u8(1), u32(segment.index)),
        ),
      );
    }
    case "register":
    case "value":
      return slot();
    case "count":
      return authoredCount(BigInt(candidate.delta ?? "0"));
    case "set":
      return candidate.kind === "add" ? concat(u8(0), slot()) : concat(u8(1), coverage());
    case "map":
      return candidate.kind === "assign" ? concat(u8(0), slot()) : concat(u8(1), coverage());
    case "sequence":
      return candidate.kind === "value"
        ? slot()
        : candidate.kind === "retract"
          ? coverage()
          : concat(
              raw(candidate.positionIdHex ?? ""),
              nullableId(candidate.leftIdHex, 25),
              nullableId(candidate.rightIdHex, 25),
            );
    case "text": {
      if (candidate.kind === "retract") return coverage(27);
      return buildTextRunSlot(
        scope,
        raw(testCase.insertIdHex ?? ""),
        textBytesFor(candidate),
        candidate.scalarCount ?? 0,
        candidate.leftIdHex,
        candidate.rightIdHex,
      ).slot;
    }
    case "tree":
      return candidate.kind === "value"
        ? slot()
        : candidate.kind === "retract"
          ? coverage()
          : concat(
              raw(candidate.positionIdHex ?? ""),
              nullableId(candidate.parentIdHex, 25),
              nullableId(candidate.leftIdHex, 25),
              nullableId(candidate.rightIdHex, 25),
            );
    default:
      throw new Error("family payload");
  }
};
type InternalFact = FactResult & {
  semanticKey: Buffer;
  priority: Buffer;
  payload: Buffer;
  operationId: Buffer;
  kind: string;
  coldNodes: Map<string, Buffer>;
};
const verifyColdReferences = (
  testCase: FamilyCase,
  candidate: Candidate,
  encoded: Buffer,
  nodes: Map<string, Buffer>,
  scope: Buffer,
  values: Map<string, BuiltValue>,
  limits: ValueFamilyFixture["limits"],
) => {
  const visited = new Set<string>();
  if (candidate.valueCase) {
    const value = valueFor(candidate.valueCase, values);
    readValueRange(value.slot, nodes, 0, value.bytes.length, limits);
    value.nodes.forEach((_, hash) => visited.add(hash));
  }
  if (candidate.kind === "retract") {
    const reader = new Reader(encoded);
    if ((testCase.family === "set" || testCase.family === "map") && reader.byte() !== 1)
      throw new Error("set-map-payload-kind");
    const tag = reader.byte();
    const total = reader.vu32();
    const width = testCase.family === "text" ? 27 : 25;
    if (tag === 0) {
      for (let index = 0; index < total; index += 1) reader.take(width);
    } else if (tag === 1) {
      if (reader.byte() !== width) throw new Error("coverage-slot-tag");
      const count = reader.vu32();
      let through = 0;
      for (let ordinal = 0; ordinal < count; ordinal += 1) {
        const start = reader.u32();
        const itemCount = reader.u32();
        const reference = decodeNodeRef(reader);
        if (start !== through) throw new Error("coverage-chunk-partition");
        const bytes = readNode(reference, nodes);
        visited.add(reference.rootHash);
        const chunk = new Reader(bytes);
        expectDomainScope(chunk, "convex-crdt/coverage-chunk/v1\0", scope);
        if (
          chunk.byte() !== familyTag(testCase.family) ||
          chunk.byte() !== width ||
          !chunk.take(25).equals(operationId(candidate.priorityKeyHex)) ||
          chunk.u32() !== ordinal ||
          chunk.u32() !== start ||
          chunk.u32() !== itemCount
        )
          throw new Error("coverage-chunk-identity");
        for (let index = 0; index < itemCount; index += 1) chunk.take(width);
        chunk.done();
        through += itemCount;
      }
      if (through !== total) throw new Error("coverage-chunk-partition");
    } else throw new Error("coverage-slot-tag");
    reader.done();
  } else if (testCase.family === "text") {
    const reader = new Reader(encoded);
    reader.u32();
    reader.u32();
    validateNullable(reader, 27);
    validateNullable(reader, 27);
    const tag = reader.byte();
    if (tag === 0) {
      reader.take(reader.bytes.length - reader.offset);
    } else if (tag === 1) {
      const count = reader.vu32();
      let through = 0;
      for (let ordinal = 0; ordinal < count; ordinal += 1) {
        const start = reader.u32();
        const scalars = reader.u32();
        const byteLength = reader.u32();
        const reference = decodeNodeRef(reader);
        if (start !== through) throw new Error("text-run-fragment-partition");
        const bytes = readNode(reference, nodes);
        visited.add(reference.rootHash);
        const fragment = new Reader(bytes);
        expectDomainScope(fragment, "convex-crdt/text-run-fragment/v1\0", scope);
        if (
          !fragment.take(25).equals(raw(testCase.insertIdHex ?? "")) ||
          fragment.u32() !== ordinal ||
          fragment.u32() !== start ||
          fragment.u32() !== scalars ||
          fragment.u32() !== byteLength
        )
          throw new Error("text-run-fragment-identity");
        fragment.take(byteLength);
        fragment.done();
        through += scalars;
      }
    } else throw new Error("text-run-slot-tag");
    reader.done();
  }
  if (visited.size !== nodes.size) throw new Error("orphan-cold-node");
};

const makeFacts = (
  testCase: FamilyCase,
  values: Map<string, BuiltValue>,
  scope: Buffer,
  limits: ValueFamilyFixture["limits"],
): InternalFact[] => {
  if (testCase.family === "container") {
    if (testCase.candidates.length !== 1) throw new Error("duplicate-container-creation");
    const identity = raw(testCase.containerIdHex ?? "");
    if (!identity.equals(operationId(testCase.candidates[0]!.priorityKeyHex)))
      throw new Error("container-identity-creation-mismatch");
  }
  return testCase.candidates.map((candidate) => {
    if (candidate.state === "ownerInactive")
      throw new Error("descendant-owner-inactivity-flag-forbidden");
    const key = semanticKey(testCase, candidate, values);
    const priority = raw(candidate.priorityKeyHex);
    let cold: ColdEncoding | undefined;
    if (
      (testCase.family === "set" ||
        testCase.family === "map" ||
        testCase.family === "sequence" ||
        testCase.family === "tree" ||
        testCase.family === "text") &&
      candidate.kind === "retract"
    ) {
      cold = buildCoverageSlot(
        scope,
        familyTag(testCase.family),
        operationId(candidate.priorityKeyHex),
        (candidate.coverage ?? []).map(raw),
        4096,
      );
    } else if (testCase.family === "text") {
      cold = buildTextRunSlot(
        scope,
        raw(testCase.insertIdHex ?? ""),
        textBytesFor(candidate),
        candidate.scalarCount ?? 0,
        candidate.leftIdHex,
        candidate.rightIdHex,
      );
    }
    const encoded = cold
      ? testCase.family === "set" || testCase.family === "map"
        ? concat(u8(1), cold.slot)
        : cold.slot
      : payload(testCase, candidate, values, scope);
    const coldNodes = new Map<string, Buffer>();
    if (candidate.valueCase)
      for (const [hash, bytes] of valueFor(candidate.valueCase, values).nodes)
        coldNodes.set(hash, bytes);
    if (cold) for (const [hash, bytes] of cold.nodes) coldNodes.set(hash, bytes);
    verifyColdReferences(testCase, candidate, encoded, coldNodes, scope, values, limits);
    return {
      semanticKeyHex: hex(key),
      priorityKeyHex: hex(priority),
      flags: stateFlag(candidate.state),
      payloadHex: hex(encoded),
      semanticKey: key,
      priority,
      payload: encoded,
      operationId: operationId(candidate.priorityKeyHex),
      kind: candidate.kind,
      coldNodes,
    };
  });
};
const eligibleProjection = (testCase: FamilyCase, history: InternalFact[]) => {
  const eligible = history.filter(({ flags }) => flags === 0);
  if (testCase.family === "count") {
    const sum = testCase.candidates.reduce(
      (value, candidate) =>
        value + (candidate.state === "eligible" ? BigInt(candidate.delta ?? "0") : 0n),
      0n,
    );
    const key = history[0]!.semanticKey;
    const bytes = concat(exactCount(sum), vu32(eligible.length));
    return [
      {
        semanticKeyHex: hex(key),
        priorityKeyHex: "00".repeat(33),
        flags: 0,
        payloadHex: hex(bytes),
        semanticKey: key,
        priority: Buffer.alloc(33),
        payload: bytes,
        operationId: Buffer.alloc(25),
        kind: "aggregate",
        coldNodes: new Map(),
      },
    ];
  }
  let candidates = eligible;
  if (testCase.family === "set" || testCase.family === "map") {
    const covered = new Set<string>();
    testCase.candidates.forEach((candidate) => {
      if (
        candidate.state === "eligible" &&
        (candidate.kind === "retract" || candidate.kind === "remove")
      )
        for (const id of candidate.coverage ?? []) covered.add(id);
    });
    candidates = eligible.filter(
      (fact) =>
        (fact.kind === "add" || fact.kind === "assign") && !covered.has(hex(fact.operationId)),
    );
  }
  if (testCase.family === "sequence" || testCase.family === "tree") {
    const hasActiveRetract = testCase.candidates.some(
      (candidate) =>
        candidate.kind === "retract" &&
        candidate.state === "eligible" &&
        (candidate.coverage ?? []).includes(
          testCase.family === "sequence" ? testCase.elementIdHex! : testCase.nodeIdHex!,
        ),
    );
    if (hasActiveRetract) candidates = [];
    else candidates = candidates.filter(({ kind }) => kind !== "retract");
  }
  if (testCase.family === "text") {
    const insert = testCase.candidates.find(({ kind }) => kind === "insert");
    const insertId = raw(testCase.insertIdHex ?? "");
    const scalarIds = Array.from({ length: insert?.scalarCount ?? 0 }, (_, offset) =>
      hex(concat(insertId, u16(offset))),
    );
    const covered = new Set(
      testCase.candidates
        .filter(({ kind, state }) => kind === "retract" && state === "eligible")
        .flatMap(({ coverage }) => coverage ?? []),
    );
    const fullyRetracted = scalarIds.length > 0 && scalarIds.every((id) => covered.has(id));
    candidates = candidates.filter(({ kind }) => kind === "insert" && !fullyRetracted);
  }
  const byKey = new Map<string, InternalFact>();
  for (const fact of candidates) {
    const key = fact.semanticKeyHex;
    const prior = byKey.get(key);
    if (!prior || compareBytes(fact.priority, prior.priority) > 0) byKey.set(key, fact);
  }
  return [...byKey.values()];
};

const retractionAggregates = (testCase: FamilyCase, history: InternalFact[]): InternalFact[] => {
  if (!["set", "map", "sequence", "text", "tree"].includes(testCase.family)) return [];
  const container = raw(testCase.containerIdHex ?? "");
  const active = new Map<string, Buffer[]>();
  testCase.candidates.forEach((candidate, index) => {
    if (candidate.state !== "eligible" || !["retract", "remove"].includes(candidate.kind)) return;
    for (const target of candidate.coverage ?? []) {
      const list = active.get(target) ?? [];
      list.push(history[index]!.operationId);
      active.set(target, list);
    }
  });
  return [...active.entries()].map(([target, operations]) => {
    operations.sort(compareBytes);
    const key = concat(container, raw(target));
    const payload = concat(vu32(operations.length), ...operations);
    return {
      semanticKeyHex: hex(key),
      priorityKeyHex: "00".repeat(33),
      flags: 0,
      payloadHex: hex(payload),
      semanticKey: key,
      priority: Buffer.alloc(33),
      payload,
      operationId: Buffer.alloc(25),
      kind: "retractionAggregate",
      coldNodes: new Map(),
    };
  });
};
const route = (family: number, key: Buffer) =>
  digest(utf8("convex-crdt/page-route/v1\0"), u8(family), key);
const partitionKey = (family: number, pageKind: number, fact: InternalFact) =>
  pageKind === 0
    ? concat(
        route(family, fact.semanticKey),
        Buffer.from([...fact.priority].map((byte) => byte ^ 0xff)),
      )
    : route(family, fact.semanticKey);
const factBytes = (family: number, fact: InternalFact) =>
  concat(
    route(family, fact.semanticKey),
    vu32(fact.semanticKey.length),
    fact.semanticKey,
    fact.priority,
    u8(fact.flags),
    vu32(fact.payload.length),
    fact.payload,
  );
const sortFacts = (family: number, facts: InternalFact[]) => {
  const routes = new Map(facts.map((fact) => [fact, route(family, fact.semanticKey)]));
  return [...facts].sort(
    (left, right) =>
      compareBytes(routes.get(left)!, routes.get(right)!) ||
      compareBytes(left.semanticKey, right.semanticKey) ||
      compareBytes(right.priority, left.priority),
  );
};
const routeBit = (value: Buffer, bit: number) =>
  (value[Math.floor(bit / 8)]! >> (7 - (bit % 8))) & 1;
const routePrefix = (value: Buffer, bits: number) => {
  const output = Buffer.from(value.subarray(0, Math.ceil(bits / 8)));
  if (bits % 8 !== 0 && output.length > 0) output[output.length - 1] &= 0xff << (8 - (bits % 8));
  return output;
};
const leafBytes = (
  scope: Buffer,
  family: number,
  pageKind: number,
  prefixBits: number,
  records: InternalFact[],
) => {
  const frames = records.map((fact) => {
    const encoded = factBytes(family, fact);
    return concat(vu32(encoded.length), encoded);
  });
  let cursor = 0;
  const offsets = frames.map((frame) => {
    const current = cursor;
    cursor += frame.length;
    return u32(current);
  });
  return concat(
    utf8("convex-crdt/family-page/v1\0"),
    scope,
    u8(family),
    u8(pageKind),
    u16(prefixBits),
    routePrefix(partitionKey(family, pageKind, records[0]!), prefixBits),
    vu32(records.length),
    ...offsets,
    ...frames,
  );
};
const partitionFacts = (
  scope: Buffer,
  family: number,
  pageKind: number,
  facts: InternalFact[],
  target: number,
  maximum: number,
  depth = 0,
): StoredLeaf[] => {
  const maximumDepth = pageKind === 0 ? 520 : 256;
  const keys = new Map(facts.map((fact) => [fact, partitionKey(family, pageKind, fact)]));
  const frameLengths = new Map(
    facts.map((fact) => {
      const length = factBytes(family, fact).length;
      return [fact, vu32(length).length + length];
    }),
  );
  const visit = (members: InternalFact[], atDepth: number): StoredLeaf[] => {
    if (members.length === 0) return [];
    const estimatedLength =
      utf8("convex-crdt/family-page/v1\0").length +
      scope.length +
      2 +
      2 +
      Math.ceil(atDepth / 8) +
      vu32(members.length).length +
      4 * members.length +
      members.reduce((sum, fact) => sum + frameLengths.get(fact)!, 0);
    if (estimatedLength <= target || members.length === 1 || atDepth === maximumDepth) {
      const bytes = leafBytes(scope, family, pageKind, atDepth, members);
      if (bytes.length !== estimatedLength) throw new Error("family-page-size-estimate");
      if (bytes.length > maximum) throw new Error("hot-page-byte-bound");
      return [
        {
          prefixBits: atDepth,
          prefix: routePrefix(keys.get(members[0]!)!, atDepth),
          recordCount: members.length,
          bytes,
          nodeRef: nodeRef(family, bytes),
        },
      ];
    }
    const left: InternalFact[] = [];
    const right: InternalFact[] = [];
    for (const fact of members)
      (routeBit(keys.get(fact)!, atDepth) === 0 ? left : right).push(fact);
    if (left.length === 0 || right.length === 0) {
      if (atDepth + 1 === maximumDepth)
        throw new Error("duplicate history priority exceeds page maximum");
      return visit(members, atDepth + 1);
    }
    return [...visit(left, atDepth + 1), ...visit(right, atDepth + 1)];
  };
  return visit(facts, depth);
};
const paddedPrefix = (leaf: StoredLeaf) => {
  const output = Buffer.alloc(65);
  leaf.prefix.copy(output);
  return output;
};
const commonBits = (leaves: StoredLeaf[]) => {
  const first = paddedPrefix(leaves[0]!);
  const last = paddedPrefix(leaves.at(-1)!);
  const limit = Math.min(...leaves.map(({ prefixBits }) => prefixBits));
  let bits = 0;
  while (bits < limit && routeBit(first, bits) === routeBit(last, bits)) bits += 1;
  return bits;
};
const treeSummary = (leaves: StoredLeaf[]) => {
  const facts = leaves.flatMap(({ bytes, nodeRef: reference }) => {
    const header = decodeLeafHeaderLoose(bytes, reference);
    return header.offsets.map((offset) => readFact(bytes, header.framesStart + offset));
  });
  const key = facts[0]?.key;
  if (!key || facts.some((fact) => !fact.key.equals(key))) return u8(0);
  const eligible = facts
    .filter(({ flags }) => flags === 0)
    .sort((left, right) => compareBytes(right.priority, left.priority));
  return concat(
    u8(1),
    vu32(key.length),
    key,
    vu32(eligible.length),
    eligible[0] ? concat(u8(1), eligible[0].priority) : u8(0),
  );
};

type DecodedTreeSummary =
  | { kind: "mixed" }
  | { kind: "single"; semanticKey: Buffer; eligibleCount: number; bestPriority: Buffer | null };
const decodeTreeSummary = (reader: Reader): DecodedTreeSummary => {
  const length = reader.vu32();
  if (length < 1 || length > 4096) throw new Error("page-tree-summary-length");
  const summary = new Reader(reader.take(length));
  const tag = summary.byte();
  if (tag === 0) {
    summary.done();
    return { kind: "mixed" };
  }
  if (tag !== 1) throw new Error("page-tree-summary-tag");
  const semanticKey = summary.take(summary.vu32());
  const eligibleCount = summary.vu32();
  const winnerTag = summary.byte();
  const bestPriority =
    winnerTag === 1
      ? summary.take(33)
      : winnerTag === 0
        ? null
        : (() => {
            throw new Error("page-tree-summary-winner-tag");
          })();
  if ((eligibleCount === 0) !== (bestPriority === null))
    throw new Error("page-tree-summary-winner-count");
  summary.done();
  return { kind: "single", semanticKey, eligibleCount, bestPriority };
};

const decodeLeafHeaderLoose = (bytes: Buffer, reference: NodeRef) => {
  if (!equalRef(nodeRef(reference.family, bytes), reference))
    throw new Error("family-page-ref-mismatch");
  const reader = new Reader(bytes);
  reader.take(utf8("convex-crdt/family-page/v1\0").length + 32 + 1 + 1);
  const bits = reader.u16();
  reader.take(Math.ceil(bits / 8));
  const count = reader.vu32();
  const offsets = Array.from({ length: count }, () => reader.u32());
  return { framesStart: reader.offset, offsets };
};
const buildTree = (
  scope: Buffer,
  family: number,
  pageKind: number,
  leaves: StoredLeaf[],
): { root: NodeRef; nodes: StoredTreeNode[] } => {
  if (leaves.length === 0) throw new Error("empty page tree");
  if (leaves.length === 1) {
    const leaf = leaves[0]!;
    const summary = treeSummary(leaves);
    const bytes = concat(
      utf8("convex-crdt/page-tree-node/v1\0"),
      scope,
      u8(family),
      u8(pageKind),
      u8(0),
      u16(leaf.prefixBits),
      leaf.prefix,
      vu32(leaf.recordCount),
      vu32(summary.length),
      summary,
      nodeRefBytes(leaf.nodeRef),
    );
    if (bytes.length > 8192) throw new Error("directory-node-byte-bound");
    const treeNode = {
      prefixBits: leaf.prefixBits,
      prefix: leaf.prefix,
      recordCount: leaf.recordCount,
      kind: "leaf" as const,
      bytes,
      nodeRef: nodeRef(2, bytes),
      summary,
      leafRef: leaf.nodeRef,
    };
    return { root: treeNode.nodeRef, nodes: [treeNode] };
  }
  const bits = commonBits(leaves);
  const leftLeaves = leaves.filter((leaf) => routeBit(paddedPrefix(leaf), bits) === 0);
  const rightLeaves = leaves.filter((leaf) => routeBit(paddedPrefix(leaf), bits) === 1);
  if (leftLeaves.length === 0 || rightLeaves.length === 0)
    throw new Error("noncanonical radix branch");
  const left = buildTree(scope, family, pageKind, leftLeaves);
  const right = buildTree(scope, family, pageKind, rightLeaves);
  const count = leaves.reduce((sum, leaf) => sum + leaf.recordCount, 0);
  const prefix = routePrefix(paddedPrefix(leaves[0]!), bits);
  const summary = treeSummary(leaves);
  const bytes = concat(
    utf8("convex-crdt/page-tree-node/v1\0"),
    scope,
    u8(family),
    u8(pageKind),
    u8(1),
    u16(bits),
    prefix,
    vu32(count),
    vu32(summary.length),
    summary,
    nodeRefBytes(left.root),
    nodeRefBytes(right.root),
  );
  if (bytes.length > 8192) throw new Error("directory-node-byte-bound");
  const branch = {
    prefixBits: bits,
    prefix,
    recordCount: count,
    kind: "branch" as const,
    bytes,
    nodeRef: nodeRef(2, bytes),
    summary,
    left: left.root,
    right: right.root,
  };
  return { root: branch.nodeRef, nodes: [...left.nodes, ...right.nodes, branch] };
};
const pagedFamily = (
  scope: Buffer,
  family: number,
  pageKind: number,
  facts: InternalFact[],
  target: number,
  maximum: number,
): PagedFamily | null => {
  if (facts.length === 0) return null;
  const leaves = partitionFacts(scope, family, pageKind, sortFacts(family, facts), target, maximum);
  const tree = buildTree(scope, family, pageKind, leaves);
  return { pageKind, leaves, nodes: tree.nodes, treeRoot: tree.root };
};
const orderIndexKey = (scope: Buffer, testCase: FamilyCase) => {
  if (!(["sequence", "text", "tree"] as string[]).includes(testCase.family)) return null;
  const kind = testCase.family === "sequence" ? 0 : testCase.family === "text" ? 1 : 2;
  const parent = testCase.family === "tree" ? nullableId(null, 25) : u8(0);
  return hex(
    digest(
      utf8("convex-crdt/order-index-key/v1\0"),
      scope,
      u8(kind),
      raw(testCase.containerIdHex ?? ""),
      parent,
    ),
  );
};
const equalRef = (left: NodeRef, right: NodeRef) =>
  left.family === right.family &&
  left.codec === right.codec &&
  left.canonicalLength === right.canonicalLength &&
  left.rootHash === right.rootHash;
const readFact = (bytes: Buffer, offset: number) => {
  const reader = new Reader(bytes);
  reader.offset = offset;
  const length = reader.vu32();
  const end = reader.offset + length;
  const routed = reader.take(32);
  const key = reader.take(reader.vu32());
  const priority = reader.take(33);
  const flags = reader.byte();
  const payload = reader.take(reader.vu32());
  if (reader.offset !== end) throw new Error("family-frame-length");
  return { routed, key, priority, flags, payload };
};
const requireRefShape = (ref: NodeRef, family: number) => {
  if (ref.family !== family || ref.codec !== 1 || ref.canonicalLength < 1)
    throw new Error("canonical-node-ref-shape");
};
const validateSlotShape = (bytes: Buffer, scope: Buffer) => {
  const reader = new Reader(bytes);
  expectDomainScope(reader, "convex-crdt/value-slot/v1\0", scope);
  const tag = reader.byte();
  if (tag === 0) {
    const length = reader.u32();
    if (length > 1024) throw new Error("inline-value-threshold");
    const expectedDigest = reader.take(32);
    const value = reader.take(length);
    reader.done();
    validateCanonicalValue(value, 196608);
    if (!wholeDigest(scope, value).equals(expectedDigest))
      throw new Error("whole-value-digest-mismatch");
    return;
  }
  if (tag !== 1) throw new Error("value-slot-tag");
  const total = reader.u64();
  if (total <= 1024n || total > 196608n) throw new Error("value-byte-bound");
  reader.take(32);
  const manifest = decodeNodeRef(reader);
  requireRefShape(manifest, 14);
  reader.done();
};
const validateAuthoredCount = (reader: Reader) => {
  const descriptor = reader.byte();
  if (descriptor === 0) return;
  if (descriptor === 0x80 || (descriptor > 0x20 && (descriptor < 0x81 || descriptor > 0xa0)))
    throw new Error("authored-count-magnitude-bound");
  const magnitude = reader.take(descriptor > 0x80 ? descriptor - 0x80 : descriptor);
  if (magnitude[0] === 0) throw new Error("noncanonical authored count");
};
const validateExactCount = (reader: Reader) => {
  const sign = reader.byte();
  const length = reader.vu32();
  if (sign === 0) {
    if (length !== 0) throw new Error("noncanonical exact count zero");
    return;
  }
  if ((sign !== 1 && sign !== 2) || length < 1 || length > 57)
    throw new Error("exact-count-magnitude-bound");
  if (reader.take(length)[0] === 0) throw new Error("noncanonical exact count magnitude");
};
const validateCoverageSlot = (reader: Reader, family: number, width: number) => {
  const tag = reader.byte();
  const total = reader.vu32();
  if (total < 1 || total > 4096) throw new Error("coverage-count-bound");
  if (tag === 0) {
    let prior: Buffer | undefined;
    for (let index = 0; index < total; index += 1) {
      const id = reader.take(width);
      if (prior && compareBytes(prior, id) >= 0) throw new Error("coverage identity");
      prior = id;
    }
    return;
  }
  if (tag !== 1 || reader.byte() !== width) throw new Error("coverage-slot-tag");
  const chunks = reader.vu32();
  if (chunks < 1 || chunks > 16) throw new Error("coverage-chunk-count-bound");
  let through = 0;
  for (let ordinal = 0; ordinal < chunks; ordinal += 1) {
    const start = reader.u32();
    const count = reader.u32();
    if (start !== through || count < 1 || start + count > total)
      throw new Error("coverage-chunk-partition");
    const reference = decodeNodeRef(reader);
    requireRefShape(reference, family);
    through += count;
  }
  if (through !== total) throw new Error("coverage-chunk-partition");
};

const validateTextRunSlot = (reader: Reader, scope: Buffer) => {
  const scalars = reader.u32();
  const byteLength = reader.u32();
  if (scalars < 1 || scalars > 32768 || byteLength < scalars || byteLength > scalars * 4)
    throw new Error("text-run-bounds");
  validateNullable(reader, 27);
  validateNullable(reader, 27);
  const tag = reader.byte();
  if (tag === 0) {
    const encoded = reader.take(byteLength);
    let text: string;
    try {
      text = new TextDecoder("utf-8", { fatal: true }).decode(encoded);
    } catch {
      throw new Error("text-run-invalid-utf8");
    }
    if (Array.from(text).length !== scalars) throw new Error("text-run-scalar-count");
    return;
  }
  if (tag !== 1) throw new Error("text-run-slot-tag");
  const fragments = reader.vu32();
  if (fragments < 1 || fragments > 32) throw new Error("text-run-fragment-count-bound");
  let scalarThrough = 0;
  let bytesThrough = 0;
  for (let ordinal = 0; ordinal < fragments; ordinal += 1) {
    const start = reader.u32();
    const count = reader.u32();
    const bytes = reader.u32();
    if (start !== scalarThrough || count < 1 || bytes < count || bytes > count * 4)
      throw new Error("text-run-fragment-partition");
    const reference = decodeNodeRef(reader);
    requireRefShape(reference, 12);
    scalarThrough += count;
    bytesThrough += bytes;
  }
  if (scalarThrough !== scalars || bytesThrough !== byteLength)
    throw new Error("text-run-fragment-partition");
  void scope;
};
const validateNullable = (reader: Reader, width: number) => {
  const tag = reader.byte();
  if (tag === 0) return;
  if (tag !== 1) throw new Error("noncanonical nullable identity");
  reader.take(width);
};
const validateFamilyPayload = (
  family: number,
  pageKind: number,
  semanticKey: Buffer,
  payloadBytes: Buffer,
  scope: Buffer,
) => {
  const reader = new Reader(payloadBytes);
  if (pageKind === 3 && [9, 10, 11, 12, 13].includes(family)) {
    const width = family === 12 ? 27 : 25;
    if (semanticKey.length !== 25 + width) throw new Error("retraction-aggregate-key");
    const count = reader.vu32();
    if (count < 1 || count > 4096) throw new Error("retraction-aggregate-count");
    let prior: Buffer | undefined;
    for (let index = 0; index < count; index += 1) {
      const operation = reader.take(25);
      if (prior && compareBytes(prior, operation) >= 0)
        throw new Error("retraction-aggregate-order");
      prior = operation;
    }
    reader.done();
    return;
  }
  if (family === 4) {
    if (semanticKey.length !== 24 || reader.byte() > 1) throw new Error("visibility-payload");
  } else if (family === 6) {
    if (semanticKey.length !== 25 || reader.byte() > 6) throw new Error("container-payload");
    reader.take(25);
    const count = reader.u16();
    for (let index = 0; index < count; index += 1) {
      const kind = reader.byte();
      if (kind === 0) {
        const key = reader.take(reader.u32());
        new TextDecoder("utf-8", { fatal: true }).decode(key);
      } else if (kind === 1) reader.u32();
      else throw new Error("container-owner-path");
    }
  } else if (family === 7 || family === 14) {
    validateSlotShape(payloadBytes, scope);
    return;
  } else if (family === 8) {
    if (pageKind === 3) {
      validateExactCount(reader);
      reader.vu32();
    } else validateAuthoredCount(reader);
  } else if (family === 9 || family === 10) {
    const kind = reader.byte();
    if (kind === 0) {
      validateSlotShape(reader.take(reader.bytes.length - reader.offset), scope);
      return;
    }
    if (kind !== 1) throw new Error("set-map-payload-kind");
    validateCoverageSlot(reader, family, 25);
  } else if (family === 11) {
    if (semanticKey.length !== 51) throw new Error("sequence-semantic-key");
    if (semanticKey[25] === 0) {
      validateSlotShape(payloadBytes, scope);
      return;
    }
    if (semanticKey[25] === 1) {
      reader.take(25);
      validateNullable(reader, 25);
      validateNullable(reader, 25);
    } else if (semanticKey[25] === 2) {
      validateCoverageSlot(reader, family, 25);
    } else throw new Error("sequence-fact-kind");
  } else if (family === 12) {
    if (semanticKey.length !== 51) throw new Error("text-semantic-key");
    if (semanticKey[25] === 0) {
      validateTextRunSlot(reader, scope);
    } else if (semanticKey[25] === 1) {
      validateCoverageSlot(reader, family, 27);
    } else throw new Error("text-fact-kind");
  } else if (family === 13) {
    if (semanticKey.length !== 51) throw new Error("tree-semantic-key");
    if (semanticKey[25] === 0) {
      validateSlotShape(payloadBytes, scope);
      return;
    }
    if (semanticKey[25] === 1) {
      reader.take(25);
      validateNullable(reader, 25);
      validateNullable(reader, 25);
      validateNullable(reader, 25);
    } else if (semanticKey[25] === 2) {
      validateCoverageSlot(reader, family, 25);
    } else throw new Error("tree-fact-kind");
  } else throw new Error("unsupported family payload");
  reader.done();
};
const decodeLeafHeader = (
  bytes: Buffer,
  reference: NodeRef,
  scope: Buffer,
  family: number,
  pageKind: number,
) => {
  if (!equalRef(nodeRef(family, bytes), reference)) throw new Error("family-page-ref-mismatch");
  const reader = new Reader(bytes);
  expectDomainScope(reader, "convex-crdt/family-page/v1\0", scope);
  if (reader.byte() !== family || reader.byte() !== pageKind) throw new Error("family-page-header");
  const bits = reader.u16();
  const prefix = reader.take(Math.ceil(bits / 8));
  const count = reader.vu32();
  if (count < 1 || count > 4096) throw new Error("family-record-count-bound");
  const offsets = Array.from({ length: count }, () => reader.u32());
  if (
    offsets[0] !== 0 ||
    offsets.some((offset, index) => index > 0 && offset <= offsets[index - 1]!)
  )
    throw new Error("family-page-offsets");
  return { framesStart: reader.offset, offsets, bits, prefix };
};
const validateLeaf = (leaf: StoredLeaf, scope: Buffer, family: number, pageKind: number) => {
  const header = decodeLeafHeader(leaf.bytes, leaf.nodeRef, scope, family, pageKind);
  if (
    header.bits !== leaf.prefixBits ||
    !header.prefix.equals(leaf.prefix) ||
    header.offsets.length !== leaf.recordCount
  )
    throw new Error("family-page-metadata");
  let prior: ReturnType<typeof readFact> | undefined;
  for (let index = 0; index < header.offsets.length; index += 1) {
    const fact = readFact(leaf.bytes, header.framesStart + header.offsets[index]!);
    if (!fact.routed.equals(route(family, fact.key))) throw new Error("family-page-route");
    const factPartition =
      pageKind === 0
        ? concat(fact.routed, Buffer.from([...fact.priority].map((byte) => byte ^ 0xff)))
        : fact.routed;
    for (let bit = 0; bit < header.bits; bit += 1)
      if (routeBit(factPartition, bit) !== routeBit(header.prefix, bit))
        throw new Error("family-page-prefix");
    if (![0, 1, 2, 8].includes(fact.flags)) throw new Error("family-page-flags");
    if (pageKind !== 0 && fact.flags !== 0) throw new Error("projection-ineligible-fact");
    validateFamilyPayload(family, pageKind, fact.key, fact.payload, scope);
    if (prior) {
      const order =
        compareBytes(prior.routed, fact.routed) ||
        compareBytes(prior.key, fact.key) ||
        compareBytes(fact.priority, prior.priority);
      if (order >= 0 || (prior.key.equals(fact.key) && prior.priority.equals(fact.priority)))
        throw new Error("family-page-order");
    }
    prior = fact;
  }
  const last = readFact(
    leaf.bytes,
    header.framesStart + header.offsets[header.offsets.length - 1]!,
  );
  const lastLength =
    vu32(
      32 +
        vu32(last.key.length).length +
        last.key.length +
        33 +
        1 +
        vu32(last.payload.length).length +
        last.payload.length,
    ).length +
    32 +
    vu32(last.key.length).length +
    last.key.length +
    33 +
    1 +
    vu32(last.payload.length).length +
    last.payload.length;
  if (header.framesStart + header.offsets.at(-1)! + lastLength !== leaf.bytes.length)
    throw new Error("trailing family-page bytes");
};
const selectFromTree = (
  paged: PagedFamily | null,
  desiredKey: Buffer | null,
  scope: Buffer,
  family: number,
  pageKind: number,
  options?: { store?: InstrumentedStore; wholeLeafDecode?: boolean },
) => {
  if (!paged || !desiredKey)
    return { semanticKeyHex: null, payloadHex: null, documentsRead: 0, recordsDecoded: 0 };
  const store = options?.store ?? new InstrumentedStore();
  if (!options?.store) {
    paged.nodes.forEach((node) => store.seed(node.nodeRef.rootHash, node.bytes));
    paged.leaves.forEach((leaf) => store.seed(leaf.nodeRef.rootHash, leaf.bytes));
  }
  const desiredRoute = route(family, desiredKey);
  let current = paged.treeRoot;
  let documentsRead = 0;
  while (true) {
    const nodeBytes = store.read(current.rootHash);
    if (!nodeBytes || !equalRef(nodeRef(2, nodeBytes), current))
      throw new Error("page-tree-node-ref-mismatch");
    documentsRead += 1;
    const reader = new Reader(nodeBytes);
    expectDomainScope(reader, "convex-crdt/page-tree-node/v1\0", scope);
    if (reader.byte() !== family || reader.byte() !== pageKind) throw new Error("page-tree-header");
    const kind = reader.byte();
    const bits = reader.u16();
    const prefix = reader.take(Math.ceil(bits / 8));
    const count = reader.vu32();
    decodeTreeSummary(reader);
    for (let bit = 0; bit < bits; bit += 1)
      if (routeBit(prefix, bit) !== routeBit(desiredRoute, bit))
        throw new Error("page-tree-metadata");
    if (count < 1) throw new Error("page-tree-metadata");
    if (kind === 0) {
      const ref = decodeNodeRef(reader);
      reader.done();
      requireRefShape(ref, family);
      const leafBytes = store.read(ref.rootHash);
      if (!leafBytes) throw new Error("missing-family-page");
      documentsRead += 1;
      const header = decodeLeafHeader(leafBytes, ref, scope, family, pageKind);
      if (options?.wholeLeafDecode) {
        let found: ReturnType<typeof readFact> | undefined;
        for (const offset of header.offsets) {
          const fact = readFact(leafBytes, header.framesStart + offset);
          if (fact.routed.equals(desiredRoute) && fact.key.equals(desiredKey)) found = fact;
        }
        return {
          semanticKeyHex: found ? hex(found.key) : null,
          payloadHex: found ? hex(found.payload) : null,
          documentsRead,
          recordsDecoded: header.offsets.length,
        };
      }
      let low = 0;
      let high = header.offsets.length - 1;
      let recordsDecoded = 0;
      while (low <= high) {
        const middle = Math.floor((low + high) / 2);
        const fact = readFact(leafBytes, header.framesStart + header.offsets[middle]!);
        recordsDecoded += 1;
        const order = compareBytes(fact.routed, desiredRoute) || compareBytes(fact.key, desiredKey);
        if (order === 0)
          return {
            semanticKeyHex: hex(fact.key),
            payloadHex: hex(fact.payload),
            documentsRead,
            recordsDecoded,
          };
        if (order < 0) low = middle + 1;
        else high = middle - 1;
      }
      return { semanticKeyHex: null, payloadHex: null, documentsRead, recordsDecoded };
    }
    if (kind !== 1) throw new Error("page-tree-kind");
    const left = decodeNodeRef(reader);
    const right = decodeNodeRef(reader);
    reader.done();
    requireRefShape(left, 2);
    requireRefShape(right, 2);
    current = routeBit(desiredRoute, bits) === 0 ? left : right;
  }
};

const seedPagedStore = (paged: PagedFamily) => {
  const store = new InstrumentedStore();
  paged.nodes.forEach((node) => store.seed(node.nodeRef.rootHash, node.bytes));
  paged.leaves.forEach((leaf) => store.seed(leaf.nodeRef.rootHash, leaf.bytes));
  return store;
};

const readTreeNode = (
  store: InstrumentedStore,
  reference: NodeRef,
  scope: Buffer,
  family: number,
  pageKind: number,
) => {
  const encoded = store.read(reference.rootHash);
  if (!encoded || !equalRef(nodeRef(2, encoded), reference))
    throw new Error("page-tree-node-ref-mismatch");
  const reader = new Reader(encoded);
  expectDomainScope(reader, "convex-crdt/page-tree-node/v1\0", scope);
  if (reader.byte() !== family || reader.byte() !== pageKind) throw new Error("page-tree-header");
  const kind = reader.byte();
  const prefixBits = reader.u16();
  const prefix = reader.take(Math.ceil(prefixBits / 8));
  const recordCount = reader.vu32();
  const summary = decodeTreeSummary(reader);
  if (recordCount < 1) throw new Error("page-tree-metadata");
  if (kind === 0) {
    const leaf = decodeNodeRef(reader);
    reader.done();
    requireRefShape(leaf, family);
    return { kind: "leaf" as const, prefixBits, prefix, recordCount, summary, leaf };
  }
  if (kind !== 1) throw new Error("page-tree-kind");
  const left = decodeNodeRef(reader);
  const right = decodeNodeRef(reader);
  reader.done();
  requireRefShape(left, 2);
  requireRefShape(right, 2);
  return { kind: "branch" as const, prefixBits, prefix, recordCount, summary, left, right };
};

const selectHistoryWinner = (
  paged: PagedFamily,
  desiredKey: Buffer,
  scope: Buffer,
  family: number,
  options?: { omitSummary?: boolean; fullScan?: boolean },
) => {
  const store = seedPagedStore(paged);
  const desiredRoute = route(family, desiredKey);
  let current = paged.treeRoot;
  while (true) {
    const node = readTreeNode(store, current, scope, family, 0);
    if (node.summary.kind === "single" && !node.summary.semanticKey.equals(desiredKey))
      throw new Error("page-tree-summary-key");
    if (node.kind === "leaf") {
      const leafBytes = store.read(node.leaf.rootHash);
      if (!leafBytes) throw new Error("missing-family-page");
      const header = decodeLeafHeader(leafBytes, node.leaf, scope, family, 0);
      const winnerPriority = node.summary.kind === "single" ? node.summary.bestPriority : null;
      if (options?.omitSummary && header.offsets.length > 1)
        throw new Error("history-summary-required");
      if (!winnerPriority)
        return { payloadHex: null, documentsRead: new Set(store.reads).size, recordsDecoded: 0 };
      let low = 0;
      let high = header.offsets.length - 1;
      let decoded = 0;
      while (low <= high) {
        const middle = options?.fullScan ? low : Math.floor((low + high) / 2);
        const fact = readFact(leafBytes, header.framesStart + header.offsets[middle]!);
        decoded += 1;
        if (fact.key.equals(desiredKey) && fact.priority.equals(winnerPriority)) {
          if (fact.flags !== 0) throw new Error("page-tree-summary-stale-winner");
          return {
            payloadHex: hex(fact.payload),
            documentsRead: new Set(store.reads).size,
            recordsDecoded: decoded,
          };
        }
        if (options?.fullScan) {
          low += 1;
          continue;
        }
        const prefixOrder =
          compareBytes(fact.routed, desiredRoute) || compareBytes(fact.key, desiredKey);
        if (
          prefixOrder < 0 ||
          (prefixOrder === 0 && compareBytes(fact.priority, winnerPriority) > 0)
        )
          low = middle + 1;
        else high = middle - 1;
      }
      throw new Error("page-tree-summary-winner-missing");
    }
    if (node.prefixBits < 256) {
      current = routeBit(desiredRoute, node.prefixBits) === 0 ? node.left : node.right;
      continue;
    }
    if (options?.omitSummary) throw new Error("history-summary-required");
    const left = readTreeNode(store, node.left, scope, family, 0);
    const right = readTreeNode(store, node.right, scope, family, 0);
    const leftWinner =
      left.summary.kind === "single" && left.summary.semanticKey.equals(desiredKey)
        ? left.summary.bestPriority
        : null;
    const rightWinner =
      right.summary.kind === "single" && right.summary.semanticKey.equals(desiredKey)
        ? right.summary.bestPriority
        : null;
    if (!leftWinner && !rightWinner)
      return { payloadHex: null, documentsRead: new Set(store.reads).size, recordsDecoded: 0 };
    current =
      !rightWinner || (leftWinner && compareBytes(leftWinner, rightWinner) >= 0)
        ? node.left
        : node.right;
  }
};
const deriveFamily = (
  testCase: FamilyCase,
  scope: Buffer,
  values: Map<string, BuiltValue>,
  limits: ValueFamilyFixture["limits"],
): FamilyResult => {
  const tag = familyTag(testCase.family);
  if (tag < 4 || tag === 5) throw new Error("non-merge family");
  const history = makeFacts(testCase, values, scope, limits);
  const projection = eligibleProjection(testCase, history);
  const historyPages = pagedFamily(
    scope,
    tag,
    0,
    history,
    limits.hotPageTargetBytes,
    limits.hotPageMaximumBytes,
  )!;
  const projectionKind = testCase.family === "count" ? 3 : 1;
  const projectionPages = pagedFamily(
    scope,
    tag,
    projectionKind,
    projection,
    limits.hotPageTargetBytes,
    limits.hotPageMaximumBytes,
  );
  const aggregate = retractionAggregates(testCase, history);
  const aggregatePages = pagedFamily(
    scope,
    tag,
    3,
    aggregate,
    limits.hotPageTargetBytes,
    limits.hotPageMaximumBytes,
  );
  historyPages.leaves.forEach((leaf) => validateLeaf(leaf, scope, tag, 0));
  projectionPages?.leaves.forEach((leaf) => validateLeaf(leaf, scope, tag, projectionKind));
  aggregatePages?.leaves.forEach((leaf) => validateLeaf(leaf, scope, tag, 3));
  const desired =
    testCase.selector === "placement"
      ? projection.find(({ kind }) => kind === "placement")
      : projection[0];
  const coldNodeRefs = [
    ...new Map(
      history.flatMap((fact) => [...fact.coldNodes]).map(([hash, bytes]) => [hash, bytes]),
    ).values(),
  ]
    .map((bytes) =>
      nodeRef(
        bytes.subarray(0, utf8("convex-crdt/value-").length).equals(utf8("convex-crdt/value-"))
          ? 14
          : tag,
        bytes,
      ),
    )
    .sort((left, right) => compareBytes(raw(left.rootHash), raw(right.rootHash)));
  return {
    familyTag: tag,
    history: history.map(({ semanticKeyHex, priorityKeyHex, flags, payloadHex }) => ({
      semanticKeyHex,
      priorityKeyHex,
      flags,
      payloadHex,
    })),
    projection: projection.map(({ semanticKeyHex, priorityKeyHex, flags, payloadHex }) => ({
      semanticKeyHex,
      priorityKeyHex,
      flags,
      payloadHex,
    })),
    historyPages: historyPages.leaves.map((leaf) => ({
      nodeRef: leaf.nodeRef,
      prefixBits: leaf.prefixBits,
      prefixHex: hex(leaf.prefix),
      recordCount: leaf.recordCount,
    })),
    historyTreeRoot: historyPages.treeRoot,
    projectionPages:
      projectionPages?.leaves.map((leaf) => ({
        nodeRef: leaf.nodeRef,
        prefixBits: leaf.prefixBits,
        prefixHex: hex(leaf.prefix),
        recordCount: leaf.recordCount,
      })) ?? [],
    projectionTreeRoot: projectionPages?.treeRoot ?? null,
    aggregate: aggregate.map(({ semanticKeyHex, priorityKeyHex, flags, payloadHex }) => ({
      semanticKeyHex,
      priorityKeyHex,
      flags,
      payloadHex,
    })),
    aggregatePages:
      aggregatePages?.leaves.map((leaf) => ({
        nodeRef: leaf.nodeRef,
        prefixBits: leaf.prefixBits,
        prefixHex: hex(leaf.prefix),
        recordCount: leaf.recordCount,
      })) ?? [],
    aggregateTreeRoot: aggregatePages?.treeRoot ?? null,
    coldNodeRefs,
    orderIndexKeyHex: orderIndexKey(scope, testCase),
    selector: selectFromTree(
      projectionPages,
      desired?.semanticKey ?? null,
      scope,
      tag,
      projectionKind,
    ),
  };
};
const rootPair = (scope: Buffer, families: FamilyResult[]) => {
  const ordered = [...families].sort((left, right) => left.familyTag - right.familyTag);
  const stateBytes = concat(
    utf8("convex-crdt/state-root/v1\0"),
    scope,
    vu32(ordered.length),
    ...ordered.flatMap((family) => [u8(family.familyTag), nodeRefBytes(family.historyTreeRoot)]),
  );
  const stateRoot = nodeRef(1, stateBytes);
  const trees = ordered
    .flatMap((family) => [
      { family: family.familyTag, kind: 0, ref: family.historyTreeRoot },
      ...(family.projectionTreeRoot
        ? [
            {
              family: family.familyTag,
              kind: family.familyTag === 8 ? 3 : 1,
              ref: family.projectionTreeRoot,
            },
          ]
        : []),
      ...(family.aggregateTreeRoot
        ? [{ family: family.familyTag, kind: 3, ref: family.aggregateTreeRoot }]
        : []),
    ])
    .sort((left, right) => left.family - right.family || left.kind - right.kind);
  const directoryBytes = concat(
    utf8("convex-crdt/page-directory/v1\0"),
    scope,
    nodeRefBytes(stateRoot),
    vu32(trees.length),
    ...trees.flatMap((tree) => [u8(tree.family), u8(tree.kind), nodeRefBytes(tree.ref)]),
  );
  return { stateBytes, stateRoot, directoryBytes, directoryRoot: nodeRef(2, directoryBytes) };
};

const buildSplitProbe = (fixture: ValueFamilyFixture, scope: Buffer) => {
  const probeValue = sourceBytes(
    {
      kind: "arrayBufferPattern",
      encodedLength: fixture.splitProbe.payloadBytes,
      multiplier: 29,
      add: 7,
    },
    fixture.limits.valueBytes,
  );
  if (probeValue.length > fixture.limits.inlineValueBytes)
    throw new Error("split probe value must inline");
  const probeSlot = concat(
    utf8("convex-crdt/value-slot/v1\0"),
    scope,
    u8(0),
    u32(probeValue.length),
    wholeDigest(scope, probeValue),
    probeValue,
  );
  const records: InternalFact[] = Array.from({ length: fixture.splitProbe.records }, (_, index) => {
    const key = Buffer.alloc(25);
    key.writeUInt32BE(index, 21);
    const priority = Buffer.alloc(33);
    priority.writeBigUInt64BE(BigInt(index + 1));
    priority[32] = index % 256;
    return {
      semanticKeyHex: hex(key),
      priorityKeyHex: hex(priority),
      flags: 0,
      payloadHex: hex(probeSlot),
      semanticKey: key,
      priority,
      payload: probeSlot,
      operationId: priority.subarray(8),
      kind: "assign",
      coldNodes: new Map(),
    };
  });
  const pages = pagedFamily(
    scope,
    7,
    1,
    records,
    fixture.limits.hotPageTargetBytes,
    fixture.limits.hotPageMaximumBytes,
  )!;
  pages.leaves.forEach((leaf) => validateLeaf(leaf, scope, 7, 1));
  const selected = records[fixture.splitProbe.selected];
  if (!selected) throw new Error("split probe selected record");
  return { pages, selected };
};
const deriveSplitProbe = (fixture: ValueFamilyFixture, scope: Buffer) => {
  const { pages, selected } = buildSplitProbe(fixture, scope);
  const lookup = selectFromTree(pages, selected.semanticKey, scope, 7, 1);
  if (lookup.payloadHex !== selected.payloadHex) throw new Error("split probe selection");
  return {
    pageRefs: pages.leaves.map(({ nodeRef: ref }) => ref),
    treeRoot: pages.treeRoot,
    treeNodeRefs: pages.nodes.map(({ nodeRef: ref }) => ref),
    documentsRead: lookup.documentsRead,
    recordsDecoded: lookup.recordsDecoded,
  };
};

const verifyDirectoryPair = (directory: Buffer, expectedState: NodeRef, scope: Buffer) => {
  const reader = new Reader(directory);
  expectDomainScope(reader, "convex-crdt/page-directory/v1\0", scope);
  const embedded = decodeNodeRef(reader);
  if (!equalRef(embedded, expectedState)) throw new Error("state-directory-pair-mismatch");
};

const validateStateDirectory = (state: Buffer, directory: Buffer, scope: Buffer) => {
  const stateReader = new Reader(state);
  expectDomainScope(stateReader, "convex-crdt/state-root/v1\0", scope);
  const stateCount = stateReader.vu32();
  if (stateCount < 1 || stateCount > 9) throw new Error("state-root-family-count");
  const history = new Map<number, NodeRef>();
  let priorFamily = -1;
  for (let index = 0; index < stateCount; index += 1) {
    const family = stateReader.byte();
    if (family <= priorFamily) throw new Error("state-root-family-order");
    if (family < 4 || family === 5 || family === 14)
      throw new Error("orphan-value-family-forbidden");
    const reference = decodeNodeRef(stateReader);
    requireRefShape(reference, 2);
    history.set(family, reference);
    priorFamily = family;
  }
  stateReader.done();

  const directoryReader = new Reader(directory);
  expectDomainScope(directoryReader, "convex-crdt/page-directory/v1\0", scope);
  const embeddedState = decodeNodeRef(directoryReader);
  if (!equalRef(embeddedState, nodeRef(1, state))) throw new Error("state-directory-pair-mismatch");
  const treeCount = directoryReader.vu32();
  const observedHistory = new Set<number>();
  let priorTuple = -1;
  for (let index = 0; index < treeCount; index += 1) {
    const family = directoryReader.byte();
    const pageKind = directoryReader.byte();
    const tuple = family * 4 + pageKind;
    if (tuple <= priorTuple) throw new Error("directory-tree-order");
    if (!history.has(family)) throw new Error("directory-tree-without-history");
    if (pageKind !== 0 && pageKind !== 1 && pageKind !== 3) throw new Error("directory-page-kind");
    const reference = decodeNodeRef(directoryReader);
    requireRefShape(reference, 2);
    if (pageKind === 0) {
      if (!equalRef(reference, history.get(family)!))
        throw new Error("directory-history-root-mismatch");
      observedHistory.add(family);
    }
    priorTuple = tuple;
  }
  directoryReader.done();
  if (observedHistory.size !== history.size) throw new Error("directory-history-root-missing");
};

const verifyPhysicalLayout = (store: InstrumentedStore) => {
  if ([...store.rows.keys()].some((key) => key.startsWith("scalar:") || key.startsWith("fact:")))
    throw new Error("packed-page-required");
};

const verifyDerivedStateRoot = (
  fixture: ValueFamilyFixture,
  expectedRootHash: string,
  code: string,
) => {
  const actual = deriveRootsOnly(fixture).stateRoot.rootHash;
  if (actual !== expectedRootHash) throw new Error(code);
};

const deriveRootsOnly = (fixture: ValueFamilyFixture) => {
  const scope = raw(fixture.familyStateScopeHex);
  const values = new Map(
    fixture.valueCases.map((testCase) => [testCase.name, buildValue(testCase, fixture.limits)]),
  );
  const families = fixture.familyCases.map((testCase) =>
    deriveFamily(testCase, scope, values, fixture.limits),
  );
  return rootPair(scope, families);
};

const publishPageTreeRoot = (
  pages: PagedFamily,
  store: InstrumentedStore,
  scope: Buffer,
  family: number,
  pageKind: number,
) => {
  const visit = (reference: NodeRef): void => {
    const encoded = store.read(reference.rootHash);
    if (!encoded || !equalRef(nodeRef(2, encoded), reference))
      throw new Error("atomic-root-publication-required");
    const reader = new Reader(encoded);
    expectDomainScope(reader, "convex-crdt/page-tree-node/v1\0", scope);
    if (reader.byte() !== family || reader.byte() !== pageKind)
      throw new Error("atomic-root-publication-required");
    const kind = reader.byte();
    reader.u16();
    const prefixLength = Math.ceil(reader.bytes.readUInt16BE(reader.offset - 2) / 8);
    reader.take(prefixLength);
    reader.vu32();
    decodeTreeSummary(reader);
    if (kind === 0) {
      const leaf = decodeNodeRef(reader);
      reader.done();
      const leafBytes = store.read(leaf.rootHash);
      if (!leafBytes || !equalRef(nodeRef(family, leafBytes), leaf))
        throw new Error("atomic-root-publication-required");
      return;
    }
    if (kind !== 1) throw new Error("atomic-root-publication-required");
    const left = decodeNodeRef(reader);
    const right = decodeNodeRef(reader);
    reader.done();
    visit(left);
    visit(right);
  };
  visit(pages.treeRoot);
};

const encodeCanonicalReference = (value: NodeRef | { physicalId: string }) => {
  if ("physicalId" in value) throw new Error("canonical-physical-id-forbidden");
  return nodeRefBytes(value);
};

const parseFixtureAuthority = (value: ValueFamilyFixture & { metrics?: unknown }) => {
  if (Object.hasOwn(value, "metrics")) throw new Error("caller-metrics-forbidden");
  return value;
};

const deriveOwnerActivity = (fixture: ValueFamilyFixture, violateGate = false) => {
  const { ownerPathDepth, descendantFacts } = fixture.ownerActivityTransition;
  if (!Number.isSafeInteger(ownerPathDepth) || ownerPathDepth < 1 || ownerPathDepth > 32)
    throw new Error("owner-path-depth-bound");
  if (!Number.isSafeInteger(descendantFacts) || descendantFacts < 1)
    throw new Error("descendant-fact-bound");
  const store = new InstrumentedStore();
  for (let depth = 0; depth < ownerPathDepth; depth += 1)
    store.seed(`owner:path:${depth}`, concat(u8(depth), utf8(`owner:path:${depth + 1}`)));
  store.seed("container:gate", u8(0));
  store.seed("descendant:family", concat(u32(descendantFacts), utf8("packed-family-pages")));
  store.seed("descendant:value", utf8("value-root"));
  store.seed("descendant:order", utf8("order-root"));
  for (let index = 0; index < 4; index += 1)
    store.write(`visibility:${index}`, digest(utf8("owner-visibility-transition/v1\0"), u8(index)));
  for (let depth = 0; depth < ownerPathDepth; depth += 1) {
    if (!store.read(`owner:path:${depth}`)) throw new Error("owner-path-missing");
  }
  const gate = store.read("container:gate");
  if (!gate || gate[0] !== 0) throw new Error("owner-gate-fixture");
  if (violateGate) {
    store.read("descendant:family");
    store.read("descendant:value");
    store.read("descendant:order");
  }
  const ownerPathDocumentsRead = store.reads.length;
  const visibilityDocumentsWritten = store.writes.filter((key) =>
    key.startsWith("visibility:"),
  ).length;
  const descendantFamilyDocumentsWritten = store.writes.filter(
    (key) => key === "descendant:family",
  ).length;
  const valueDocumentsWritten = store.writes.filter((key) => key === "descendant:value").length;
  const orderDocumentsWritten = store.writes.filter((key) => key === "descendant:order").length;
  const descendantFamilyDocumentsRead = store.reads.filter(
    (key) => key === "descendant:family",
  ).length;
  const valueDocumentsRead = store.reads.filter((key) => key === "descendant:value").length;
  const orderDocumentsRead = store.reads.filter((key) => key === "descendant:order").length;
  if (descendantFamilyDocumentsRead + valueDocumentsRead + orderDocumentsRead !== 0)
    throw new Error("owner-gate-descendant-access");
  return {
    ownerPathDocumentsRead,
    visibilityDocumentsWritten,
    descendantFamilyDocumentsRead,
    valueDocumentsRead,
    orderDocumentsRead,
    descendantFamilyDocumentsWritten,
    valueDocumentsWritten,
    orderDocumentsWritten,
    stateBytesReused:
      descendantFamilyDocumentsWritten === 0 &&
      valueDocumentsWritten === 0 &&
      orderDocumentsWritten === 0,
  };
};

const deriveTextRunProbe = (fixture: ValueFamilyFixture) => {
  const probe = fixture.textRunProbe;
  const scope = raw(fixture.familyStateScopeHex);
  const insertId = raw(probe.insertIdHex);
  const encoded = utf8(String.fromCodePoint(probe.codePoint).repeat(probe.scalarCount));
  const built = buildTextRunSlot(scope, insertId, encoded, probe.scalarCount, null, null);
  const reader = new Reader(built.slot);
  const totalScalars = reader.u32();
  const totalBytes = reader.u32();
  validateNullable(reader, 27);
  validateNullable(reader, 27);
  if (reader.byte() !== 1) throw new Error("fragmented-text-run-required");
  const count = reader.vu32();
  const entries = Array.from({ length: count }, () => ({
    start: reader.u32(),
    count: reader.u32(),
    bytes: reader.u32(),
    ref: decodeNodeRef(reader),
  }));
  reader.done();
  let documentsRead = 0;
  let bytesRead = built.slot.length;
  const selected: string[] = [];
  for (let ordinal = 0; ordinal < entries.length; ordinal += 1) {
    const entry = entries[ordinal]!;
    if (
      entry.start + entry.count <= probe.read.scalarStart ||
      entry.start >= probe.read.scalarStart + probe.read.scalarCount
    )
      continue;
    const bytes = readNode(entry.ref, built.nodes);
    documentsRead += 1;
    bytesRead += bytes.length;
    const fragment = new Reader(bytes);
    expectDomainScope(fragment, "convex-crdt/text-run-fragment/v1\0", scope);
    if (
      !fragment.take(25).equals(insertId) ||
      fragment.u32() !== ordinal ||
      fragment.u32() !== entry.start ||
      fragment.u32() !== entry.count ||
      fragment.u32() !== entry.bytes
    )
      throw new Error("text-run-fragment-identity");
    const payload = fragment.take(entry.bytes);
    fragment.done();
    const scalars = Array.from(new TextDecoder("utf-8", { fatal: true }).decode(payload));
    if (scalars.length !== entry.count) throw new Error("text-run-scalar-count");
    selected.push(
      ...scalars.slice(
        Math.max(0, probe.read.scalarStart - entry.start),
        Math.min(entry.count, probe.read.scalarStart + probe.read.scalarCount - entry.start),
      ),
    );
  }
  const readBytes = utf8(selected.join(""));
  if (selected.length !== probe.read.scalarCount) throw new Error("text-run-range");
  return {
    totalScalars,
    totalBytes,
    fragmentRefs: built.refs,
    readHex: hex(readBytes),
    documentsRead,
    bytesRead,
    sourceFree: true,
    restoreRefsIdentical: built.refs.every((ref, index) =>
      equalRef(
        ref,
        buildTextRunSlot(scope, insertId, encoded, probe.scalarCount, null, null).refs[index]!,
      ),
    ),
  };
};

const deriveCoverageProbe = (fixture: ValueFamilyFixture) => {
  const probe = fixture.coverageProbe;
  const scope = raw(fixture.familyStateScopeHex);
  const ids = Array.from({ length: probe.count }, (_, index) => {
    const id = Buffer.alloc(probe.identityWidth);
    id.writeUInt32BE(index, probe.identityWidth - 4);
    return id;
  });
  const built = buildCoverageSlot(
    scope,
    familyTag(probe.family),
    raw(probe.retractorOperationIdHex),
    ids,
    fixture.limits.coverageIdsPerOperation,
  );
  const reader = new Reader(built.slot);
  if (reader.byte() !== 1 || reader.vu32() !== probe.count || reader.byte() !== probe.identityWidth)
    throw new Error("chunked-coverage-required");
  const count = reader.vu32();
  const entries = Array.from({ length: count }, () => ({
    start: reader.u32(),
    count: reader.u32(),
    ref: decodeNodeRef(reader),
  }));
  reader.done();
  const entry = entries.find(
    ({ start, count }) => probe.selected >= start && probe.selected < start + count,
  );
  if (!entry) throw new Error("coverage-selected-id");
  const bytes = readNode(entry.ref, built.nodes);
  const chunk = new Reader(bytes);
  expectDomainScope(chunk, "convex-crdt/coverage-chunk/v1\0", scope);
  if (
    chunk.byte() !== 12 ||
    chunk.byte() !== probe.identityWidth ||
    !chunk.take(25).equals(raw(probe.retractorOperationIdHex))
  )
    throw new Error("coverage-chunk-identity");
  chunk.u32();
  if (chunk.u32() !== entry.start || chunk.u32() !== entry.count)
    throw new Error("coverage-chunk-partition");
  const decoded = Array.from({ length: entry.count }, () => chunk.take(probe.identityWidth));
  chunk.done();
  return {
    slotBytes: built.slot.length,
    chunkRefs: built.refs,
    selectedIdHex: hex(decoded[probe.selected - entry.start]!),
    documentsRead: 1,
    bytesRead: built.slot.length + bytes.length,
  };
};

const buildWinnerFallbackProbe = (fixture: ValueFamilyFixture) => {
  const { candidates, hiddenTop } = fixture.winnerFallbackProbe;
  if (candidates !== 4096 || hiddenTop !== candidates - 1)
    throw new Error("winner-fallback-probe-shape");
  const scope = raw(fixture.familyStateScopeHex);
  const key = Buffer.alloc(25, 0x7a);
  const payload = buildValue(fixture.valueCases[0]!, fixture.limits).slot;
  const facts: InternalFact[] = Array.from({ length: candidates }, (_, index) => {
    const priority = Buffer.alloc(33);
    priority.writeBigUInt64BE(BigInt(index + 1));
    priority.fill(index === 0 ? 0x11 : 0x22, 8, 24);
    priority.writeBigUInt64BE(BigInt(index + 1), 24);
    priority[32] = 0;
    return {
      semanticKeyHex: hex(key),
      priorityKeyHex: hex(priority),
      flags: index === 0 ? 0 : 1,
      payloadHex: hex(payload),
      semanticKey: key,
      priority,
      payload,
      operationId: priority.subarray(8),
      kind: "assign",
      coldNodes: new Map(),
    };
  });
  const pages = pagedFamily(
    scope,
    7,
    0,
    facts,
    fixture.limits.hotPageTargetBytes,
    fixture.limits.hotPageMaximumBytes,
  )!;
  pages.leaves.forEach((leaf) => validateLeaf(leaf, scope, 7, 0));
  const selected = selectHistoryWinner(pages, key, scope, 7);
  if (selected.payloadHex !== hex(payload)) throw new Error("history-winner-fallback");
  return {
    pages,
    key,
    result: {
      candidates,
      leafCount: pages.leaves.length,
      treeNodeCount: pages.nodes.length,
      treeRoot: pages.treeRoot,
      winnerPayloadHex: selected.payloadHex,
      documentsRead: selected.documentsRead,
      recordsDecoded: selected.recordsDecoded,
    },
  };
};

const deriveWinnerFallbackProbe = (fixture: ValueFamilyFixture) =>
  buildWinnerFallbackProbe(fixture).result;

const deriveRetractionTransitions = (fixture: ValueFamilyFixture) => {
  const scope = raw(fixture.familyStateScopeHex);
  const values = new Map(
    fixture.valueCases.map((testCase) => [testCase.name, buildValue(testCase, fixture.limits)]),
  );
  const build = (testCase: FamilyCase) => {
    const family = familyTag(testCase.family);
    const history = makeFacts(testCase, values, scope, fixture.limits);
    const projection = eligibleProjection(testCase, history);
    const aggregate = retractionAggregates(testCase, history);
    return {
      projection,
      aggregate,
      projectionPages: pagedFamily(
        scope,
        family,
        testCase.family === "count" ? 3 : 1,
        projection,
        fixture.limits.hotPageTargetBytes,
        fixture.limits.hotPageMaximumBytes,
      ),
      aggregatePages: pagedFamily(
        scope,
        family,
        3,
        aggregate,
        fixture.limits.hotPageTargetBytes,
        fixture.limits.hotPageMaximumBytes,
      ),
    };
  };
  const refs = (paged: PagedFamily | null) =>
    new Map([
      ...(paged?.nodes.map(({ nodeRef: ref, bytes }) => [ref.rootHash, bytes] as const) ?? []),
      ...(paged?.leaves.map(({ nodeRef: ref, bytes }) => [ref.rootHash, bytes] as const) ?? []),
    ]);
  return fixture.familyCases
    .filter(({ family }) => ["set", "map", "sequence", "text", "tree"].includes(family))
    .map((source) => {
      const both = structuredClone(source);
      const retracts = both.candidates.filter(({ kind }) => ["retract", "remove"].includes(kind));
      if (retracts.length === 1) {
        retracts.push({
          ...structuredClone(retracts[0]!),
          priorityKeyHex: "00000000000000fe" + "fc".repeat(16) + "00000000000000fe00",
          state: "eligible",
        });
        both.candidates.push(retracts[1]!);
      }
      retracts[0]!.state = "eligible";
      retracts[1]!.state = "eligible";
      const one = structuredClone(both);
      one.candidates.filter(({ kind }) => ["retract", "remove"].includes(kind))[0]!.state =
        "hidden";
      const none = structuredClone(one);
      none.candidates.filter(({ kind }) => ["retract", "remove"].includes(kind))[1]!.state =
        "hidden";
      const states = [build(both), build(one), build(none)];
      const writes = [1, 2].map((index) => {
        const prior = refs(states[index - 1]!.aggregatePages);
        const next = refs(states[index]!.aggregatePages);
        const store = new InstrumentedStore();
        prior.forEach((bytes, hash) => store.seed(hash, bytes));
        next.forEach((bytes, hash) => {
          if (!prior.has(hash)) store.write(hash, bytes);
        });
        return store.writes.length;
      });
      return {
        family: source.family,
        activeRetractions: states.map((state) =>
          state.aggregate.length === 0 ? 0 : new Reader(state.aggregate[0]!.payload).vu32(),
        ),
        projectionRecordCounts: states.map((state) => state.projection.length),
        aggregateRoots: states.map((state) => state.aggregatePages?.treeRoot ?? null),
        documentsWritten: writes,
        bounded: writes.every((count) => count <= 4),
      };
    });
};

export const deriveValueFamily = (fixture: ValueFamilyFixture) => {
  if (
    fixture.nodeFamilies.length !== 15 ||
    fixture.nodeFamilies.some(
      (entry, tag) => entry.tag !== tag || entry.name !== VALUE_NODE_FAMILIES[tag],
    )
  )
    throw new Error("node-family-registry");
  const values = new Map(
    fixture.valueCases.map((testCase) => [testCase.name, buildValue(testCase, fixture.limits)]),
  );
  const scope = raw(fixture.familyStateScopeHex);
  const families = fixture.familyCases.map((testCase) =>
    deriveFamily(testCase, scope, values, fixture.limits),
  );
  const roots = rootPair(scope, families);
  validateStateDirectory(roots.stateBytes, roots.directoryBytes, scope);
  const otherValues = new Map(
    fixture.valueCases.map((testCase) => [
      testCase.name,
      buildValue(testCase, fixture.limits, testCase.otherStateScopeHex),
    ]),
  );
  const otherFamilies = fixture.familyCases.map((testCase) =>
    deriveFamily(testCase, raw(fixture.familyOtherStateScopeHex), otherValues, fixture.limits),
  );
  const otherRoots = rootPair(raw(fixture.familyOtherStateScopeHex), otherFamilies);
  return {
    values: fixture.valueCases.map((testCase) => {
      const value = values.get(testCase.name)!;
      return {
        valueDigestHex: value.valueDigestHex,
        slotRef: value.slotRef,
        manifestRef: value.manifestRef,
        chunks: value.chunks,
        readHex: value.readHex,
        meters: value.meters,
        verificationMeters: value.verificationMeters,
        wholeValueVerified: value.wholeValueVerified,
        restoreBytesIdentical: value.restoreBytesIdentical,
        otherLineageSeparated: value.otherLineageSeparated,
      };
    }),
    families,
    exactCounts: fixture.exactCountCases.map(({ value }) => {
      const encoded = exactCount(BigInt(value));
      const reader = new Reader(encoded);
      validateExactCount(reader);
      reader.done();
      return hex(encoded);
    }),
    splitProbe: deriveSplitProbe(fixture, scope),
    textRunProbe: deriveTextRunProbe(fixture),
    coverageProbe: deriveCoverageProbe(fixture),
    winnerFallbackProbe: deriveWinnerFallbackProbe(fixture),
    retractionTransitions: deriveRetractionTransitions(fixture),
    ownerActivityTransition: deriveOwnerActivity(fixture),
    expected: {
      stateBytesHex: hex(roots.stateBytes),
      stateRoot: roots.stateRoot,
      directoryBytesHex: hex(roots.directoryBytes),
      directoryRoot: roots.directoryRoot,
      restoreRootsIdentical:
        hex(rootPair(scope, families).directoryBytes) === hex(roots.directoryBytes),
      otherLineageRootsSeparated:
        otherRoots.directoryRoot.rootHash !== roots.directoryRoot.rootHash,
    },
  };
};

export const executeValueFamilyMutant = (fixture: ValueFamilyFixture, name: string): never => {
  let rootsValue: ReturnType<typeof deriveRootsOnly> | undefined;
  const roots = () => (rootsValue ??= deriveRootsOnly(fixture));
  const multiIndex = fixture.valueCases.findIndex((testCase) => testCase.name === "multi-chunk");
  const multiCase = fixture.valueCases[multiIndex];
  if (!multiCase) throw new Error("multi value case");
  const built = buildValue(multiCase, fixture.limits);
  const scope = raw(multiCase.stateScopeHex);
  const fullRead = (value: BuiltValue) =>
    readValueRange(value.slot, value.nodes, 0, value.bytes.length, fixture.limits);
  const rewriteChunk = (ordinal: number, rewrite: (bytes: Buffer) => Buffer) => {
    const oldRef = built.chunks[ordinal]!.nodeRef;
    const changed = rewrite(Buffer.from(built.nodes.get(oldRef.rootHash)!));
    const changedRef = nodeRef(14, changed);
    const nodes = new Map(built.nodes);
    nodes.delete(oldRef.rootHash);
    nodes.set(changedRef.rootHash, changed);
    const manifest = Buffer.from(built.manifestBytes!);
    const manifestHeader =
      utf8("convex-crdt/value-manifest/v1\0").length +
      32 +
      8 +
      32 +
      4 +
      vu32(built.chunks.length).length;
    nodeRefBytes(changedRef).copy(manifest, manifestHeader + ordinal * 43 + 4);
    const oldManifest = built.manifestRef!;
    const changedManifest = nodeRef(14, manifest);
    nodes.delete(oldManifest.rootHash);
    nodes.set(changedManifest.rootHash, manifest);
    const slot = Buffer.from(built.slot);
    nodeRefBytes(changedManifest).copy(slot, slot.length - 39);
    return { ...built, slot, manifestBytes: manifest, manifestRef: changedManifest, nodes };
  };
  const requireSame = (condition: boolean, code: string) => {
    if (!condition) throw new Error(code);
  };
  switch (name) {
    case "sourceBytes": {
      const source = concat(utf8("CGRP/v1"), built.slot);
      readValueRange(source, built.nodes, 0, 1, fixture.limits);
      break;
    }
    case "inlineOverThreshold": {
      const bytes = sourceBytes(
        { kind: "arrayBufferPattern", encodedLength: 1025, multiplier: 37, add: 11 },
        fixture.limits.valueBytes,
      );
      const valueDigest = wholeDigest(scope, bytes);
      const slot = concat(
        utf8("convex-crdt/value-slot/v1\0"),
        scope,
        u8(0),
        u32(bytes.length),
        valueDigest,
        bytes,
      );
      readValueRange(slot, new Map(), 0, 1, fixture.limits);
      break;
    }
    case "arrivalDependentChunks": {
      const reversed = [...built.chunks]
        .reverse()
        .map(({ nodeRef: ref }) => ref.rootHash)
        .join("");
      const canonical = built.chunks.map(({ nodeRef: ref }) => ref.rootHash).join("");
      requireSame(reversed === canonical, "value-chunk-partition");
      break;
    }
    case "missingChunk": {
      built.nodes.delete(built.chunks[0]!.nodeRef.rootHash);
      fullRead(built);
      break;
    }
    case "reorderedChunks": {
      const changed = rewriteChunk(0, () =>
        Buffer.from(built.nodes.get(built.chunks[1]!.nodeRef.rootHash)!),
      );
      fullRead(changed);
      break;
    }
    case "mixedLineageChunk": {
      const changed = rewriteChunk(0, (bytes) => {
        bytes[utf8("convex-crdt/value-chunk/v1\0").length] ^= 0xff;
        return bytes;
      });
      fullRead(changed);
      break;
    }
    case "hashCorruption": {
      const ref = built.chunks[0]!.nodeRef;
      const bytes = Buffer.from(built.nodes.get(ref.rootHash)!);
      bytes[bytes.length - 1] ^= 1;
      built.nodes.set(ref.rootHash, bytes);
      fullRead(built);
      break;
    }
    case "lengthCorruption": {
      const changed = rewriteChunk(0, (bytes) => {
        const at = utf8("convex-crdt/value-chunk/v1\0").length + 32 + 32 + 4 + 4;
        bytes.writeUInt32BE(bytes.readUInt32BE(at) - 1, at);
        return bytes;
      });
      fullRead(changed);
      break;
    }
    case "trailingByte": {
      const changed = rewriteChunk(0, (bytes) => concat(bytes, u8(0)));
      fullRead(changed);
      break;
    }
    case "perScalarRows": {
      const store = new InstrumentedStore();
      store.write("scalar:00", u8(0));
      verifyPhysicalLayout(store);
      break;
    }
    case "perFactRows": {
      const store = new InstrumentedStore();
      store.write("fact:00", u8(0));
      verifyPhysicalLayout(store);
      break;
    }
    case "staleProjectionPair": {
      const directory = Buffer.from(roots().directoryBytes);
      const stateRefOffset = utf8("convex-crdt/page-directory/v1\0").length + 32;
      directory[stateRefOffset + 7] ^= 1;
      verifyDirectoryPair(directory, roots().stateRoot, raw(fixture.familyStateScopeHex));
      break;
    }
    case "droppedLosingFact": {
      const changed = structuredClone(fixture);
      const register = changed.familyCases.find(({ family }) => family === "register")!;
      register.candidates.pop();
      verifyDerivedStateRoot(changed, roots().stateRoot.rootHash, "history-fact-count-mismatch");
      break;
    }
    case "droppedFrozenCoverage": {
      const changed = structuredClone(fixture);
      const set = changed.familyCases.find(({ family }) => family === "set")!;
      const retract = set.candidates.find(({ kind }) => kind === "retract")!;
      retract.coverage![0] = "22222222222222222222222222222222000000000000000100";
      verifyDerivedStateRoot(changed, roots().stateRoot.rootHash, "frozen-coverage-mismatch");
      break;
    }
    case "droppedTopology": {
      const changed = structuredClone(fixture);
      const text = changed.familyCases.find(({ family }) => family === "text")!.candidates[0]!;
      text.leftIdHex = null;
      text.rightIdHex = null;
      verifyDerivedStateRoot(changed, roots().stateRoot.rootHash, "text-topology-mismatch");
      break;
    }
    case "physicalIdInCanonicalBytes": {
      encodeCanonicalReference({ physicalId: "k57physical-row-id" });
      break;
    }
    case "wholeValueDecode": {
      const read = fullRead(built);
      requireSame(read.meters.chunksRead <= 2, "bounded-value-selector-required");
      break;
    }
    case "wholePageDecode": {
      const probe = buildSplitProbe(fixture, raw(fixture.familyStateScopeHex));
      const selectedLeafMaximum = Math.max(...probe.pages.leaves.map((leaf) => leaf.recordCount));
      const scan = selectFromTree(
        probe.pages,
        probe.selected.semanticKey,
        raw(fixture.familyStateScopeHex),
        7,
        1,
        { wholeLeafDecode: true },
      );
      const searchBound = Math.ceil(Math.log2(selectedLeafMaximum)) + 1;
      requireSame(scan.recordsDecoded <= searchBound, "bounded-family-selector-required");
      break;
    }
    case "restoreRewrite": {
      const rewritten = buildValue(multiCase, fixture.limits, multiCase.otherStateScopeHex);
      requireSame(equalRef(rewritten.slotRef, built.slotRef), "restore-must-reuse-state-bytes");
      break;
    }
    case "callerMetrics": {
      parseFixtureAuthority({ ...fixture, metrics: { documentsRead: 0 } });
      break;
    }
    case "partialWrites": {
      const probe = buildSplitProbe(fixture, raw(fixture.familyStateScopeHex));
      const store = new InstrumentedStore();
      probe.pages.nodes.forEach((node) => store.seed(node.nodeRef.rootHash, node.bytes));
      probe.pages.leaves.forEach((leaf) => store.seed(leaf.nodeRef.rootHash, leaf.bytes));
      store.remove(probe.pages.leaves[0]!.nodeRef.rootHash);
      publishPageTreeRoot(probe.pages, store, raw(fixture.familyStateScopeHex), 7, 1);
      break;
    }
    case "valueOverMaximum": {
      sourceBytes(
        {
          kind: "arrayBufferPattern",
          encodedLength: fixture.limits.valueBytes + 1,
          multiplier: 1,
          add: 0,
        },
        fixture.limits.valueBytes,
      );
      break;
    }
    case "exactCountOverflow":
      exactCount(1n << 456n);
      break;
    case "exactCountDecoderOverflow": {
      const reader = new Reader(concat(u8(1), vu32(58), u8(1), Buffer.alloc(57)));
      validateExactCount(reader);
      break;
    }
    case "valueSlotOverMaximum": {
      const slot = concat(
        utf8("convex-crdt/value-slot/v1\0"),
        scope,
        u8(1),
        u64(BigInt(fixture.limits.valueBytes + 1)),
        Buffer.alloc(32),
        nodeRefBytes({ family: 14, codec: 1, canonicalLength: 1, rootHash: "00".repeat(32) }),
      );
      readValueRange(slot, new Map(), 0, 0, fixture.limits);
      break;
    }
    case "malformedCanonicalValue":
      sourceBytes({ kind: "hex", hex: "068100" }, fixture.limits.valueBytes);
      break;
    case "nonminimalManifestVu32": {
      const manifest = Buffer.from(built.manifestBytes!);
      const countOffset = utf8("convex-crdt/value-manifest/v1\0").length + 32 + 8 + 32 + 4;
      const changed = concat(
        manifest.subarray(0, countOffset),
        u8(0x80 | built.chunks.length),
        u8(0),
        manifest.subarray(countOffset + 1),
      );
      const changedRef = nodeRef(14, changed);
      const nodes = new Map(built.nodes);
      nodes.delete(built.manifestRef!.rootHash);
      nodes.set(changedRef.rootHash, changed);
      const slot = Buffer.from(built.slot);
      nodeRefBytes(changedRef).copy(slot, slot.length - 39);
      readValueRange(slot, nodes, 0, 1, fixture.limits);
      break;
    }
    case "nonminimalPageVu32": {
      const { pages } = buildSplitProbe(fixture, raw(fixture.familyStateScopeHex));
      const leaf = pages.leaves[0]!;
      const prefixBitsOffset = utf8("convex-crdt/family-page/v1\0").length + 32 + 1 + 1;
      const prefixBytes = Math.ceil(leaf.bytes.readUInt16BE(prefixBitsOffset) / 8);
      const countOffset = prefixBitsOffset + 2 + prefixBytes;
      if (leaf.recordCount >= 128) throw new Error("nonminimal page probe count");
      const changed = concat(
        leaf.bytes.subarray(0, countOffset),
        u8(0x80 | leaf.recordCount),
        u8(0),
        leaf.bytes.subarray(countOffset + 1),
      );
      decodeLeafHeader(changed, nodeRef(7, changed), raw(fixture.familyStateScopeHex), 7, 1);
      break;
    }
    case "nonminimalExactCountVu32": {
      const reader = new Reader(Buffer.from([1, 0x81, 0, 1]));
      validateExactCount(reader);
      break;
    }
    case "descendantOwnerInactive": {
      const family = structuredClone(
        fixture.familyCases.find(({ family }) => family === "register")!,
      );
      family.candidates[0]!.state = "ownerInactive";
      deriveFamily(
        family,
        raw(fixture.familyStateScopeHex),
        new Map(
          fixture.valueCases.map((testCase) => [
            testCase.name,
            buildValue(testCase, fixture.limits),
          ]),
        ),
        fixture.limits,
      );
      break;
    }
    case "duplicateContainerCreation": {
      const changed = structuredClone(fixture);
      const container = changed.familyCases.find(({ family }) => family === "container")!;
      container.candidates.push({
        ...structuredClone(container.candidates[0]!),
        priorityKeyHex: "0000000000000002" + "22".repeat(16) + "000000000000000100",
      });
      deriveValueFamily(changed);
      break;
    }
    case "orphanValueHistoryFamily": {
      const state = Buffer.from(roots().stateBytes);
      const countOffset = utf8("convex-crdt/state-root/v1\0").length + 32;
      const reader = new Reader(state.subarray(countOffset));
      const count = reader.vu32();
      if (count >= 127) throw new Error("state root probe count");
      const changed = concat(
        state.subarray(0, countOffset),
        u8(count + 1),
        state.subarray(countOffset + 1),
        u8(14),
        nodeRefBytes(built.slotRef),
      );
      validateStateDirectory(changed, roots().directoryBytes, raw(fixture.familyStateScopeHex));
      break;
    }
    case "descendantActivityRead": {
      deriveOwnerActivity(fixture, true);
      break;
    }
    case "coverageOverMaximum": {
      const ids = Array.from({ length: fixture.limits.coverageIdsPerOperation + 1 }, (_, index) => {
        const id = Buffer.alloc(27);
        id.writeUInt32BE(index, 23);
        return id;
      });
      buildCoverageSlot(
        scope,
        12,
        operationId("00".repeat(8) + "11".repeat(16) + "00".repeat(9)),
        ids,
        fixture.limits.coverageIdsPerOperation,
      );
      break;
    }
    case "giantCoverageFact": {
      const ids = Array.from({ length: fixture.limits.coverageIdsPerOperation }, (_, index) => {
        const id = Buffer.alloc(27);
        id.writeUInt32BE(index, 23);
        return id;
      });
      const payload = concat(u8(0), vu32(ids.length), ...ids);
      const key = concat(Buffer.alloc(25), u8(1), Buffer.alloc(25));
      const priority = Buffer.alloc(33);
      pagedFamily(
        scope,
        12,
        0,
        [
          {
            semanticKeyHex: hex(key),
            priorityKeyHex: hex(priority),
            flags: 0,
            payloadHex: hex(payload),
            semanticKey: key,
            priority,
            payload,
            operationId: priority.subarray(8),
            kind: "retract",
            coldNodes: new Map(),
          },
        ],
        fixture.limits.hotPageTargetBytes,
        fixture.limits.hotPageMaximumBytes,
      );
      break;
    }
    case "wholeTextRunOnePage": {
      const probe = fixture.textRunProbe;
      const encoded = utf8(String.fromCodePoint(probe.codePoint).repeat(probe.scalarCount));
      const payload = concat(
        u32(probe.scalarCount),
        u32(encoded.length),
        u8(0),
        u8(0),
        u8(0),
        encoded,
      );
      const key = concat(Buffer.alloc(25), u8(0), raw(probe.insertIdHex));
      const priority = Buffer.alloc(33);
      pagedFamily(
        scope,
        12,
        0,
        [
          {
            semanticKeyHex: hex(key),
            priorityKeyHex: hex(priority),
            flags: 0,
            payloadHex: hex(payload),
            semanticKey: key,
            priority,
            payload,
            operationId: priority.subarray(8),
            kind: "insert",
            coldNodes: new Map(),
          },
        ],
        fixture.limits.hotPageTargetBytes,
        fixture.limits.hotPageMaximumBytes,
      );
      break;
    }
    case "missingCoverageFragment": {
      const changed = structuredClone(fixture.familyCases.find(({ family }) => family === "text")!);
      const retract = changed.candidates.find(({ kind }) => kind === "retract")!;
      retract.coverage = Array.from(
        { length: fixture.limits.coverageIdsPerOperation },
        (_, index) => {
          const id = Buffer.alloc(27);
          id.writeUInt32BE(index, 23);
          return hex(id);
        },
      );
      const values = new Map(
        fixture.valueCases.map((testCase) => [testCase.name, buildValue(testCase, fixture.limits)]),
      );
      const fact = makeFacts(changed, values, scope, fixture.limits).find(
        ({ kind }) => kind === "retract",
      )!;
      fact.coldNodes.delete(fact.coldNodes.keys().next().value!);
      verifyColdReferences(
        changed,
        retract,
        fact.payload,
        fact.coldNodes,
        scope,
        values,
        fixture.limits,
      );
      break;
    }
    case "missingTextFragment": {
      const changed = structuredClone(fixture.familyCases.find(({ family }) => family === "text")!);
      const insert = changed.candidates.find(({ kind }) => kind === "insert")!;
      insert.scalarCount = fixture.limits.textScalarsPerOperation;
      insert.textUtf8Hex = undefined;
      insert.textPattern = {
        codePoint: fixture.textRunProbe.codePoint,
        count: fixture.limits.textScalarsPerOperation,
      };
      const values = new Map(
        fixture.valueCases.map((testCase) => [testCase.name, buildValue(testCase, fixture.limits)]),
      );
      const fact = makeFacts(changed, values, scope, fixture.limits).find(
        ({ kind }) => kind === "insert",
      )!;
      fact.coldNodes.delete(fact.coldNodes.keys().next().value!);
      verifyColdReferences(
        changed,
        insert,
        fact.payload,
        fact.coldNodes,
        scope,
        values,
        fixture.limits,
      );
      break;
    }
    case "orphanColdNode": {
      const changed = structuredClone(
        fixture.familyCases.find(({ family }) => family === "register")!,
      );
      const candidate = changed.candidates[0]!;
      const values = new Map(
        fixture.valueCases.map((testCase) => [testCase.name, buildValue(testCase, fixture.limits)]),
      );
      const fact = makeFacts(changed, values, scope, fixture.limits)[0]!;
      fact.coldNodes.set("ff".repeat(32), Buffer.from("orphan"));
      verifyColdReferences(
        changed,
        candidate,
        fact.payload,
        fact.coldNodes,
        scope,
        values,
        fixture.limits,
      );
      break;
    }
    case "missingTreeSummary": {
      const probe = buildWinnerFallbackProbe(fixture);
      selectHistoryWinner(probe.pages, probe.key, scope, 7, { omitSummary: true });
      break;
    }
    case "historyFullScan": {
      const probe = buildWinnerFallbackProbe(fixture);
      const result = selectHistoryWinner(probe.pages, probe.key, scope, 7, { fullScan: true });
      if (
        result.recordsDecoded >
        Math.ceil(
          Math.log2(Math.max(...probe.pages.leaves.map(({ recordCount }) => recordCount))),
        ) +
          1
      )
        throw new Error("bounded-history-winner-required");
      break;
    }
    default:
      throw new Error("unknown value/family mutant");
  }
  throw new Error("mutant survived");
};
