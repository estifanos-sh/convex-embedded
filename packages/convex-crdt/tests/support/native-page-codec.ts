import { createHash } from "node:crypto";

export type RegisterFact = {
  semanticKeyHex: string;
  priorityKeyHex: string;
  flags: number;
  payloadHex: string;
};
export type FieldLineage =
  | { kind: "final"; table: string; hostedRowId: string; field: string }
  | { kind: "provisional"; digestHex: string };
type PageConfig = {
  lineage: FieldLineage;
  epoch: string;
  family: "register";
  targetBytes: number;
  maximumBytes: number;
  boundaryTargets: number[];
  records: RegisterFact[];
  expected: PageResult;
  mutants: string[];
};
type Ref = { family: string; codec: number; canonicalLength: number; rootHash: string };
type Leaf = {
  kind: "history" | "projection";
  prefixBits: number;
  prefixHex: string;
  recordCount: number;
  bytesHex: string;
  nodeRef: Ref;
};
type PageTreeNode = {
  kind: "leaf" | "branch";
  pageKind: "history" | "projection";
  prefixBits: number;
  prefixHex: string;
  recordCount: number;
  bytesHex: string;
  nodeRef: Ref;
};
export type PageResult = {
  history: Leaf[];
  projection: Leaf[];
  directoryNodes: PageTreeNode[];
  historyTreeRoot: Ref;
  projectionTreeRoot: Ref;
  stateRoot: Ref;
  stateBytesHex: string;
  directoryRoot: Ref;
  directoryBytesHex: string;
  selector: { semanticKeyHex: string; payloadHex: string; recordsDecoded: number };
};

const encoder = new TextEncoder();
const utf8 = (value: string): Uint8Array => encoder.encode(value);
const raw = (value: string): Uint8Array => Uint8Array.from(Buffer.from(value, "hex"));
const concat = (...parts: Uint8Array[]): Uint8Array => {
  const result = new Uint8Array(parts.reduce((length, part) => length + part.length, 0));
  let offset = 0;
  for (const part of parts) {
    result.set(part, offset);
    offset += part.length;
  }
  return result;
};
const hash = (...parts: Uint8Array[]): Uint8Array => {
  const digest = createHash("sha256");
  for (const part of parts) digest.update(part);
  return digest.digest();
};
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
const vu32 = (value: number): Uint8Array => {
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
const stateScope = (lineage: FieldLineage): Uint8Array => {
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
      : raw(lineage.digestHex);
  const lineageKey = hash(
    utf8("convex-crdt/field-lineage-key/v1\0"),
    u8(lineage.kind === "final" ? 0 : 1),
    u32(body.length),
    body,
  );
  return lineageKey;
};
const nodeRef = (family: number, familyName: string, bytes: Uint8Array): Ref => ({
  family: familyName,
  codec: 1,
  canonicalLength: bytes.length,
  rootHash: Buffer.from(
    hash(utf8("convex-crdt/node-content/v1\0"), u8(family), u16(1), u32(bytes.length), bytes),
  ).toString("hex"),
});
const encodeRef = (ref: Ref): Uint8Array => {
  const family = { state: 1, directory: 2, register: 7 }[ref.family];
  if (family === undefined) throw new Error("unsupported page reference family");
  return concat(u8(family), u16(ref.codec), u32(ref.canonicalLength), raw(ref.rootHash));
};
const route = (semanticKeyHex: string): Uint8Array =>
  hash(utf8("convex-crdt/page-route/v1\0"), u8(7), raw(semanticKeyHex));
const routeBit = (value: Uint8Array, depth: number): number =>
  (value[Math.floor(depth / 8)]! >> (7 - (depth % 8))) & 1;
const prefixBytes = (routeValue: Uint8Array, bits: number): Uint8Array => {
  const result = routeValue.slice(0, Math.ceil(bits / 8));
  if (bits % 8 !== 0 && result.length !== 0) result[result.length - 1] &= 0xff << (8 - (bits % 8));
  return result;
};
const frame = (fact: RegisterFact): Uint8Array => {
  const key = raw(fact.semanticKeyHex);
  const payload = raw(fact.payloadHex);
  const body = concat(
    route(fact.semanticKeyHex),
    vu32(key.length),
    key,
    raw(fact.priorityKeyHex),
    u8(fact.flags),
    vu32(payload.length),
    payload,
  );
  return concat(vu32(body.length), body);
};
const leafBytes = (
  config: PageConfig,
  kind: "history" | "projection",
  bits: number,
  records: RegisterFact[],
): Uint8Array => {
  const frames = records.map(frame);
  let offset = 0;
  const offsets = frames.map((encoded) => {
    const current = offset;
    offset += encoded.length;
    return current;
  });
  return concat(
    utf8("convex-crdt/family-page/v1\0"),
    stateScope(config.lineage),
    u8(7),
    u8(kind === "history" ? 0 : 1),
    u16(bits),
    prefixBytes(route(records[0]!.semanticKeyHex), bits),
    vu32(records.length),
    ...offsets.map(u32),
    ...frames,
  );
};

const compareBytes = (left: Uint8Array, right: Uint8Array): number =>
  Buffer.from(left).compare(Buffer.from(right));
const canonicalRecords = (records: RegisterFact[]): RegisterFact[] =>
  [...records].sort((left, right) => {
    const routeOrder = compareBytes(route(left.semanticKeyHex), route(right.semanticKeyHex));
    if (routeOrder !== 0) return routeOrder;
    const keyOrder = compareBytes(raw(left.semanticKeyHex), raw(right.semanticKeyHex));
    if (keyOrder !== 0) return keyOrder;
    return -compareBytes(raw(left.priorityKeyHex), raw(right.priorityKeyHex));
  });

const partition = (
  config: PageConfig,
  kind: "history" | "projection",
  records: RegisterFact[],
  depth = 0,
): Leaf[] => {
  if (records.length === 0) return [];
  const encoded = leafBytes(config, kind, depth, records);
  if (encoded.length <= config.targetBytes || records.length === 1 || depth === 256) {
    if (encoded.length > config.maximumBytes)
      throw new Error("one canonical record exceeds page maximum");
    const ref = nodeRef(7, "register", encoded);
    return [
      {
        kind,
        prefixBits: depth,
        prefixHex: Buffer.from(prefixBytes(route(records[0]!.semanticKeyHex), depth)).toString(
          "hex",
        ),
        recordCount: records.length,
        bytesHex: Buffer.from(encoded).toString("hex"),
        nodeRef: ref,
      },
    ];
  }
  const left = records.filter((record) => routeBit(route(record.semanticKeyHex), depth) === 0);
  const right = records.filter((record) => routeBit(route(record.semanticKeyHex), depth) === 1);
  return [
    ...partition(config, kind, left, depth + 1),
    ...partition(config, kind, right, depth + 1),
  ];
};

const winners = (records: RegisterFact[], mutant?: string): RegisterFact[] => {
  const byKey = new Map<string, RegisterFact[]>();
  for (const record of records) {
    const values = byKey.get(record.semanticKeyHex) ?? [];
    values.push(record);
    byKey.set(record.semanticKeyHex, values);
  }
  return [...byKey.values()].flatMap((values) => {
    const candidates =
      mutant === "firstPriorityFalseWinner" ? values : values.filter(({ flags }) => flags === 0);
    return canonicalRecords(candidates).slice(0, 1);
  });
};

const paddedPrefix = (leaf: Leaf | PageTreeNode): Uint8Array => {
  const output = new Uint8Array(32);
  output.set(raw(leaf.prefixHex));
  return output;
};
const commonPrefixBits = (leaves: Leaf[]): number => {
  if (leaves.length === 1) return leaves[0]!.prefixBits;
  const first = paddedPrefix(leaves[0]!);
  const last = paddedPrefix(leaves.at(-1)!);
  const limit = Math.min(...leaves.map(({ prefixBits }) => prefixBits));
  let bits = 0;
  while (bits < limit && routeBit(first, bits) === routeBit(last, bits)) bits += 1;
  return bits;
};
const encodeTreeLeaf = (config: PageConfig, leaf: Leaf): Uint8Array =>
  concat(
    utf8("convex-crdt/page-tree-node/v1\0"),
    stateScope(config.lineage),
    u8(7),
    u8(leaf.kind === "history" ? 0 : 1),
    u8(0),
    u16(leaf.prefixBits),
    raw(leaf.prefixHex),
    vu32(leaf.recordCount),
    encodeRef(leaf.nodeRef),
  );
const encodeTreeBranch = (
  config: PageConfig,
  kind: Leaf["kind"],
  prefixBits: number,
  prefix: Uint8Array,
  recordCount: number,
  left: Ref,
  right: Ref,
): Uint8Array =>
  concat(
    utf8("convex-crdt/page-tree-node/v1\0"),
    stateScope(config.lineage),
    u8(7),
    u8(kind === "history" ? 0 : 1),
    u8(1),
    u16(prefixBits),
    prefix,
    vu32(recordCount),
    encodeRef(left),
    encodeRef(right),
  );
const buildPageTree = (
  config: PageConfig,
  leaves: Leaf[],
): { root: Ref; nodes: PageTreeNode[] } => {
  if (leaves.length === 0) throw new Error("page tree cannot be empty");
  if (leaves.length === 1) {
    const leaf = leaves[0]!;
    const bytes = encodeTreeLeaf(config, leaf);
    const node: PageTreeNode = {
      kind: "leaf",
      pageKind: leaf.kind,
      prefixBits: leaf.prefixBits,
      prefixHex: leaf.prefixHex,
      recordCount: leaf.recordCount,
      bytesHex: Buffer.from(bytes).toString("hex"),
      nodeRef: nodeRef(2, "directory", bytes),
    };
    return { root: node.nodeRef, nodes: [node] };
  }
  const prefixBits = commonPrefixBits(leaves);
  const leftLeaves = leaves.filter((leaf) => routeBit(paddedPrefix(leaf), prefixBits) === 0);
  const rightLeaves = leaves.filter((leaf) => routeBit(paddedPrefix(leaf), prefixBits) === 1);
  if (leftLeaves.length === 0 || rightLeaves.length === 0)
    throw new Error("page tree branch is not radix-canonical");
  const left = buildPageTree(config, leftLeaves);
  const right = buildPageTree(config, rightLeaves);
  const recordCount = leaves.reduce((sum, leaf) => sum + leaf.recordCount, 0);
  const prefix = prefixBytes(paddedPrefix(leaves[0]!), prefixBits);
  const bytes = encodeTreeBranch(
    config,
    leaves[0]!.kind,
    prefixBits,
    prefix,
    recordCount,
    left.root,
    right.root,
  );
  const node: PageTreeNode = {
    kind: "branch",
    pageKind: leaves[0]!.kind,
    prefixBits,
    prefixHex: Buffer.from(prefix).toString("hex"),
    recordCount,
    bytesHex: Buffer.from(bytes).toString("hex"),
    nodeRef: nodeRef(2, "directory", bytes),
  };
  return { root: node.nodeRef, nodes: [...left.nodes, ...right.nodes, node] };
};
const stateBytes = (config: PageConfig, historyTreeRoot: Ref): Uint8Array =>
  concat(
    utf8("convex-crdt/state-root/v1\0"),
    stateScope(config.lineage),
    vu32(1),
    u8(7),
    encodeRef(historyTreeRoot),
  );
const directoryBytes = (
  config: PageConfig,
  state: Ref,
  historyTreeRoot: Ref,
  projectionTreeRoot: Ref,
): Uint8Array =>
  concat(
    utf8("convex-crdt/page-directory/v1\0"),
    stateScope(config.lineage),
    encodeRef(state),
    vu32(2),
    u8(7),
    u8(0),
    encodeRef(historyTreeRoot),
    u8(7),
    u8(1),
    encodeRef(projectionTreeRoot),
  );

class Reader {
  offset = 0;
  constructor(readonly input: Uint8Array) {}
  fixed(length: number): Uint8Array {
    if (length < 0 || this.offset + length > this.input.length) throw new Error("truncated page");
    const result = this.input.slice(this.offset, this.offset + length);
    this.offset += length;
    return result;
  }
  advance(length: number): void {
    if (length < 0 || this.offset + length > this.input.length) throw new Error("truncated page");
    this.offset += length;
  }
  byte(): number {
    return this.fixed(1)[0]!;
  }
  uint16(): number {
    const bytes = this.fixed(2);
    return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint16(0);
  }
  uint32(): number {
    const bytes = this.fixed(4);
    return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(0);
  }
  varint(): number {
    let result = 0;
    for (let index = 0; index < 5; index += 1) {
      const octet = this.byte();
      result += (octet & 0x7f) * 2 ** (7 * index);
      if ((octet & 0x80) === 0) {
        if (index > 0 && octet === 0) throw new Error("noncanonical page varint");
        return result;
      }
    }
    throw new Error("page varint overflow");
  }
  end(): void {
    if (this.offset !== this.input.length) throw new Error("page trailing bytes");
  }
}

const equalRef = (left: Ref, right: Ref): boolean =>
  left.family === right.family &&
  left.codec === right.codec &&
  left.canonicalLength === right.canonicalLength &&
  left.rootHash === right.rootHash;

const decodeRef = (reader: Reader): Ref => {
  const family = ({ 1: "state", 2: "directory", 7: "register" } as Record<number, string>)[
    reader.byte()
  ];
  if (!family) throw new Error("unregistered page reference family");
  const codec = reader.uint16();
  const canonicalLength = reader.uint32();
  const rootHash = Buffer.from(reader.fixed(32)).toString("hex");
  return { family, codec, canonicalLength, rootHash };
};

const decodeStateRoot = (config: PageConfig, input: Uint8Array, treeRoot: Ref): void => {
  const reader = new Reader(input);
  const domain = utf8("convex-crdt/state-root/v1\0");
  if (!Buffer.from(reader.fixed(domain.length)).equals(Buffer.from(domain)))
    throw new Error("wrong state-root domain");
  const expectedScope = stateScope(config.lineage);
  if (!Buffer.from(reader.fixed(expectedScope.length)).equals(Buffer.from(expectedScope)))
    throw new Error("wrong state-root scope");
  if (reader.varint() !== 1 || reader.byte() !== 7)
    throw new Error("state-root family directory mismatch");
  if (!equalRef(decodeRef(reader), treeRoot))
    throw new Error("state-root history tree reference mismatch");
  reader.end();
};

const decodeDirectory = (
  config: PageConfig,
  input: Uint8Array,
  state: Ref,
  historyTreeRoot: Ref,
  projectionTreeRoot: Ref,
): void => {
  if (input.length > 8_192) throw new Error("directory root exceeds codec-one maximum");
  const reader = new Reader(input);
  const domain = utf8("convex-crdt/page-directory/v1\0");
  if (!Buffer.from(reader.fixed(domain.length)).equals(Buffer.from(domain)))
    throw new Error("wrong directory domain");
  const expectedScope = stateScope(config.lineage);
  if (!Buffer.from(reader.fixed(expectedScope.length)).equals(Buffer.from(expectedScope)))
    throw new Error("wrong directory scope");
  if (!equalRef(decodeRef(reader), state)) throw new Error("stale state/directory pair");
  if (
    reader.varint() !== 2 ||
    reader.byte() !== 7 ||
    reader.byte() !== 0 ||
    !equalRef(decodeRef(reader), historyTreeRoot) ||
    reader.byte() !== 7 ||
    reader.byte() !== 1 ||
    !equalRef(decodeRef(reader), projectionTreeRoot)
  )
    throw new Error("directory tree-root catalog mismatch");
  reader.end();
};

const decodeTreeNodes = (config: PageConfig, nodes: PageTreeNode[]): void => {
  const known = new Set(nodes.map(({ nodeRef: ref }) => ref.rootHash));
  for (const node of nodes) {
    const input = raw(node.bytesHex);
    if (input.length > 8_192) throw new Error("directory node exceeds codec-one maximum");
    const reader = new Reader(input);
    const domain = utf8("convex-crdt/page-tree-node/v1\0");
    if (!Buffer.from(reader.fixed(domain.length)).equals(Buffer.from(domain)))
      throw new Error("wrong page-tree domain");
    const expectedScope = stateScope(config.lineage);
    if (!Buffer.from(reader.fixed(expectedScope.length)).equals(Buffer.from(expectedScope)))
      throw new Error("wrong page-tree scope");
    if (
      reader.byte() !== 7 ||
      reader.byte() !== (node.pageKind === "history" ? 0 : 1) ||
      reader.byte() !== (node.kind === "leaf" ? 0 : 1)
    )
      throw new Error("page-tree header mismatch");
    const bits = reader.uint16();
    const prefix = reader.fixed(Math.ceil(bits / 8));
    if (
      bits !== node.prefixBits ||
      Buffer.from(prefix).toString("hex") !== node.prefixHex ||
      reader.varint() !== node.recordCount
    )
      throw new Error("page-tree route commitment mismatch");
    if (node.kind === "leaf") {
      const leaf = decodeRef(reader);
      if (leaf.family !== "register") throw new Error("page-tree leaf has wrong family");
    } else {
      const left = decodeRef(reader);
      const right = decodeRef(reader);
      if (
        left.family !== "directory" ||
        right.family !== "directory" ||
        !known.has(left.rootHash) ||
        !known.has(right.rootHash)
      )
        throw new Error("page-tree branch child is unavailable");
    }
    reader.end();
    if (!equalRef(nodeRef(2, "directory", input), node.nodeRef))
      throw new Error("page-tree NodeRef mismatch");
  }
};

const selectFromTree = (
  config: PageConfig,
  root: Ref,
  nodes: PageTreeNode[],
  leaves: Leaf[],
  semanticKeyHex: string,
): { fact: RegisterFact; pathNodesRead: number; recordsDecoded: number } => {
  const byNode = new Map(nodes.map((node) => [node.nodeRef.rootHash, node]));
  const routed = route(semanticKeyHex);
  let current = root;
  let pathNodesRead = 0;
  while (true) {
    const node = byNode.get(current.rootHash);
    if (!node || !equalRef(node.nodeRef, current)) throw new Error("page-tree node is unavailable");
    pathNodesRead += 1;
    const reader = new Reader(raw(node.bytesHex));
    reader.fixed(utf8("convex-crdt/page-tree-node/v1\0").length);
    reader.fixed(stateScope(config.lineage).length);
    reader.byte();
    reader.byte();
    const nodeKind = reader.byte();
    const bits = reader.uint16();
    reader.fixed(Math.ceil(bits / 8));
    reader.varint();
    if (nodeKind === 0) {
      const leafRef = decodeRef(reader);
      reader.end();
      const leaf = leaves.find(({ nodeRef: candidate }) => equalRef(candidate, leafRef));
      if (!leaf) throw new Error("page-tree leaf page is unavailable");
      const fact = lookupProjectionLeaf(config, leaf, semanticKeyHex);
      return { fact, pathNodesRead, recordsDecoded: 1 };
    }
    const left = decodeRef(reader);
    const right = decodeRef(reader);
    reader.end();
    current = routeBit(routed, bits) === 0 ? left : right;
  }
};

const decodeLeaf = (config: PageConfig, leaf: Leaf): RegisterFact[] => {
  const input = raw(leaf.bytesHex);
  if (input.length > config.maximumBytes) throw new Error("page exceeds maximum before decode");
  const reader = new Reader(input);
  const domain = utf8("convex-crdt/family-page/v1\0");
  if (!Buffer.from(reader.fixed(domain.length)).equals(Buffer.from(domain)))
    throw new Error("wrong page domain");
  const expectedScope = stateScope(config.lineage);
  if (!Buffer.from(reader.fixed(expectedScope.length)).equals(Buffer.from(expectedScope)))
    throw new Error("wrong page scope");
  if (reader.byte() !== 7 || reader.byte() !== (leaf.kind === "history" ? 0 : 1))
    throw new Error("wrong page family or kind");
  const bits = reader.uint16();
  const prefix = reader.fixed(Math.ceil(bits / 8));
  const count = reader.varint();
  if (count > 4_096) throw new Error("record count exceeds decode bound");
  const offsets = Array.from({ length: count }, () => reader.uint32());
  if (
    offsets[0] !== 0 ||
    offsets.some((offset, index) => index > 0 && offset <= offsets[index - 1]!)
  )
    throw new Error("page frame offsets are not canonical");
  const framesStart = reader.offset;
  const records: RegisterFact[] = [];
  let previous: RegisterFact | undefined;
  for (let index = 0; index < count; index += 1) {
    const frameLength = reader.varint();
    if (reader.offset - framesStart - vu32(frameLength).length !== offsets[index])
      throw new Error("page frame offset mismatch");
    if (frameLength === 0 || frameLength > reader.input.length - reader.offset)
      throw new Error("invalid page frame length");
    const frameReader = new Reader(reader.fixed(frameLength));
    const routed = frameReader.fixed(32);
    const semanticKey = frameReader.fixed(frameReader.varint());
    const priority = frameReader.fixed(33);
    const flags = frameReader.byte();
    const payload = frameReader.fixed(frameReader.varint());
    frameReader.end();
    if ((flags & 0xf0) !== 0 || (leaf.kind === "projection" && flags !== 0))
      throw new Error("invalid page eligibility flags");
    if (!Buffer.from(routed).equals(Buffer.from(route(Buffer.from(semanticKey).toString("hex")))))
      throw new Error("page route mismatch");
    for (let bit = 0; bit < bits; bit += 1)
      if (routeBit(routed, bit) !== routeBit(prefix, bit))
        throw new Error("record outside page prefix");
    const record: RegisterFact = {
      semanticKeyHex: Buffer.from(semanticKey).toString("hex"),
      priorityKeyHex: Buffer.from(priority).toString("hex"),
      flags,
      payloadHex: Buffer.from(payload).toString("hex"),
    };
    if (previous && canonicalRecords([previous, record])[0] !== previous)
      throw new Error("page records are not canonical");
    previous = record;
    records.push(record);
  }
  reader.end();
  if (bits !== leaf.prefixBits || Buffer.from(prefix).toString("hex") !== leaf.prefixHex)
    throw new Error("page prefix metadata mismatch");
  return records;
};

const lookupProjectionLeaf = (
  config: PageConfig,
  leaf: Leaf,
  semanticKeyHex: string,
): RegisterFact => {
  const input = raw(leaf.bytesHex);
  if (input.length > config.maximumBytes) throw new Error("page exceeds maximum before lookup");
  if (!equalRef(nodeRef(7, "register", input), leaf.nodeRef))
    throw new Error("projection leaf NodeRef mismatch");
  const reader = new Reader(input);
  const domain = utf8("convex-crdt/family-page/v1\0");
  if (!Buffer.from(reader.fixed(domain.length)).equals(Buffer.from(domain)))
    throw new Error("wrong page domain");
  const expectedScope = stateScope(config.lineage);
  if (!Buffer.from(reader.fixed(expectedScope.length)).equals(Buffer.from(expectedScope)))
    throw new Error("wrong page scope");
  if (reader.byte() !== 7 || reader.byte() !== 1) throw new Error("not a projection page");
  const bits = reader.uint16();
  const prefix = reader.fixed(Math.ceil(bits / 8));
  const count = reader.varint();
  if (count > 4_096) throw new Error("record count exceeds lookup bound");
  const offsets = Array.from({ length: count }, () => reader.uint32());
  if (
    offsets[0] !== 0 ||
    offsets.some((offset, index) => index > 0 && offset <= offsets[index - 1]!)
  )
    throw new Error("page frame offsets are not canonical");
  const framesStart = reader.offset;
  const wantedRoute = route(semanticKeyHex);
  const wantedKey = raw(semanticKeyHex);
  let lower = 0;
  let upper = count;
  while (lower < upper) {
    const middle = lower + Math.floor((upper - lower) / 2);
    const frameReader = new Reader(input.slice(framesStart + offsets[middle]!));
    const frameLength = frameReader.varint();
    const body = new Reader(frameReader.fixed(frameLength));
    const routed = body.fixed(32);
    const key = body.fixed(body.varint());
    const priority = body.fixed(33);
    const flags = body.byte();
    const payloadLength = body.varint();
    const order = compareBytes(routed, wantedRoute) || compareBytes(key, wantedKey);
    if (order < 0) {
      lower = middle + 1;
      continue;
    }
    if (order > 0) {
      upper = middle;
      continue;
    }
    const payload = body.fixed(payloadLength);
    body.end();
    if (flags !== 0) throw new Error("projection fact is not eligible");
    for (let bit = 0; bit < bits; bit += 1)
      if (routeBit(routed, bit) !== routeBit(prefix, bit))
        throw new Error("projection fact is outside leaf prefix");
    return {
      semanticKeyHex,
      priorityKeyHex: Buffer.from(priority).toString("hex"),
      flags,
      payloadHex: Buffer.from(payload).toString("hex"),
    };
  }
  throw new Error("selector key is absent from routed leaf");
};

export const executePageCodec = (config: PageConfig, mutant?: string): PageResult => {
  const records =
    mutant === "arrivalDependentSplit"
      ? config.records.toReversed()
      : canonicalRecords(config.records);
  const history = partition(config, "history", records);
  const projection = partition(config, "projection", canonicalRecords(winners(records, mutant)));
  const decodedHistory = history.flatMap((leaf) => decodeLeaf(config, leaf));
  const historyTree = buildPageTree(config, history);
  const projectionTree = buildPageTree(config, projection);
  const directoryNodes = [...historyTree.nodes, ...projectionTree.nodes];
  decodeTreeNodes(config, directoryNodes);
  const stateEncoded = stateBytes(config, historyTree.root);
  const stateRoot = nodeRef(1, "state", stateEncoded);
  decodeStateRoot(config, stateEncoded, historyTree.root);
  const pairedState =
    mutant === "staleStateDirectory" ? { ...stateRoot, rootHash: "00".repeat(32) } : stateRoot;
  const directoryEncoded = directoryBytes(
    config,
    pairedState,
    historyTree.root,
    projectionTree.root,
  );
  const directoryRoot = nodeRef(2, "directory", directoryEncoded);
  decodeDirectory(config, directoryEncoded, stateRoot, historyTree.root, projectionTree.root);
  const selectorKey = config.records.find(({ flags }) => flags === 0)?.semanticKeyHex;
  if (!selectorKey) throw new Error("fixture has no eligible selector key");
  const selected = selectFromTree(
    config,
    projectionTree.root,
    projectionTree.nodes,
    projection,
    selectorKey,
  );
  return {
    history,
    projection,
    directoryNodes,
    historyTreeRoot: historyTree.root,
    projectionTreeRoot: projectionTree.root,
    stateRoot,
    stateBytesHex: Buffer.from(stateEncoded).toString("hex"),
    directoryRoot,
    directoryBytesHex: Buffer.from(directoryEncoded).toString("hex"),
    selector: {
      semanticKeyHex: selectorKey,
      payloadHex: selected.fact.payloadHex,
      recordsDecoded:
        mutant === "wholeHistoryDecode" ? decodedHistory.length : selected.recordsDecoded,
    },
  };
};

export const deriveRegisterState = (
  lineage: FieldLineage,
  epoch: string,
  records: RegisterFact[],
): PageResult =>
  executePageCodec({
    lineage,
    epoch,
    family: "register",
    targetBytes: 16_384,
    maximumBytes: 32_768,
    boundaryTargets: [16_384, 32_768, 65_536, 131_072],
    records,
    expected: undefined as never,
    mutants: [],
  });

export const parsePageCodec = (value: unknown): PageConfig => {
  if (value === null || typeof value !== "object" || Array.isArray(value))
    throw new TypeError("pageCodec must be an object");
  const config = value as PageConfig;
  const keys = [
    "lineage",
    "epoch",
    "family",
    "targetBytes",
    "maximumBytes",
    "boundaryTargets",
    "records",
    "expected",
    "mutants",
  ];
  if (Object.keys(config).sort().join("\0") !== keys.sort().join("\0"))
    throw new TypeError("pageCodec has unknown or missing fields");
  if (
    config.family !== "register" ||
    config.targetBytes !== 16_384 ||
    config.maximumBytes !== 32_768
  )
    throw new TypeError("pageCodec constants are invalid");
  if (config.boundaryTargets.join(",") !== "16384,32768,65536,131072")
    throw new TypeError("pageCodec boundary targets are not canonical");
  for (const record of config.records) {
    if (raw(record.priorityKeyHex).length !== 33 || record.flags < 0 || record.flags > 15)
      throw new TypeError("pageCodec record is invalid");
  }
  return config;
};

export const executeSelectorProbe = (
  config: PageConfig,
): {
  projectionLeaves: number;
  directoryNodes: number;
  pathNodesRead: number;
  recordsDecoded: number;
} => {
  const records = canonicalRecords(winners(canonicalRecords(config.records)));
  const leaves = partition(config, "projection", records);
  const tree = buildPageTree(config, leaves);
  decodeTreeNodes(config, tree.nodes);
  const key = config.records.find(({ flags }) => flags === 0)?.semanticKeyHex;
  if (!key) throw new Error("fixture has no probe selector key");
  const selected = selectFromTree(config, tree.root, tree.nodes, leaves, key);
  return {
    projectionLeaves: leaves.length,
    directoryNodes: tree.nodes.length,
    pathNodesRead: selected.pathNodesRead,
    recordsDecoded: selected.recordsDecoded,
  };
};

export const executePageBoundaryMatrix = (
  config: PageConfig,
): {
  targetBytes: number;
  exactBytes: number;
  oneOverBytes: number;
  exactAccepted: boolean;
  oneOverAccepted: boolean;
}[] => {
  const makeSized = (target: number): number => {
    for (
      let payloadLength = Math.max(0, target - 256);
      payloadLength <= target;
      payloadLength += 1
    ) {
      const record: RegisterFact = {
        semanticKeyHex: "00",
        priorityKeyHex: "00".repeat(33),
        flags: 0,
        payloadHex: "00".repeat(payloadLength),
      };
      const bytes = leafBytes(config, "history", 0, [record]).length;
      if (bytes === target) return bytes;
    }
    throw new Error(`cannot construct exact normalized page of ${target} bytes`);
  };
  return config.boundaryTargets.map((targetBytes) => {
    const exactBytes = makeSized(targetBytes);
    const oneOverBytes = makeSized(targetBytes + 1);
    return {
      targetBytes,
      exactBytes,
      oneOverBytes,
      exactAccepted: exactBytes <= 32_768,
      oneOverAccepted: oneOverBytes <= 32_768,
    };
  });
};

export const samePageResult = (left: PageResult, right: PageResult): boolean =>
  JSON.stringify(left) === JSON.stringify(right);
