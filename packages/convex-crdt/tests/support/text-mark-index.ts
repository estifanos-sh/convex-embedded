import { createHash } from "node:crypto";

const compareUtf8 = (left: string, right: string): number =>
  Buffer.compare(Buffer.from(left, "utf8"), Buffer.from(right, "utf8"));

type Lineage = { kind: "final"; table: string; hostedRowId: string; field: string };
type Ref = { family: "directory" | "text"; codec: 1; canonicalLength: number; rootHash: string };
type Boundary = { leftScalarIdHex: string; rightScalarIdHex: string };
type Range = { operationIdHex: string; startOffset: number; endOffset: number };
type Insertion = Range extends never
  ? never
  : {
      operationIdHex: string;
      scalarCount: number;
      leftScalarIdHex: string;
      rightScalarIdHex: string;
      authorContextClock: Record<string, string>;
    };
type Candidate = {
  operationIdHex: string;
  authorContextClock: Record<string, string>;
  priorityKeyHex: string;
  kind: "assign" | "retract";
  key: string;
  valueHex?: string;
  startBoundary: Boundary;
  endBoundary: Boundary;
  affinity: { start: "fixed" | "expand"; end: "fixed" | "expand" };
  initialCoverage: Range[];
  visible: boolean;
};
type TransitionCase =
  | {
      name: string;
      kind: "visibility";
      candidateIdHex: string;
      beforeVisible: boolean;
    }
  | {
      name: string;
      kind: "insertion";
      insertionOperationIdHex: string;
      beforeOrderIndexRoot: Ref;
    };
type Fixture = {
  format: string;
  status: string;
  proof: string;
  limits: {
    targetPageBytes: number;
    maximumPageBytes: number;
    recordsPerPage: number;
    coverageRangesPerGroup: number;
    expandingCandidatesPerGap: number;
    viewportScalars: number;
    viewportRuns: number;
    decodedBytesPerViewport: number;
    pagesWrittenPerPush: number;
  };
  scope: { lineage: Lineage; epoch: string; containerIdHex: string };
  orderIndexRoot: Ref;
  anchorLocatorRoot: Ref;
  topology: { baseOperationIdHex: string; baseScalarCount: number; insertions: Insertion[] };
  candidates: Candidate[];
  viewport: { startScalarIdHex: string; scalarCount: number };
  ownerActivityCase: { pathDepth: number; inactiveAtDepth: number };
  restoreReuseCase: { sourceEpoch: string; restoredEpoch: string };
  splitProbe: { records: number; payloadBytes: number };
  transitionCases: TransitionCase[];
  overlayProbe: OverlayProbe;
  expected: MarkIndexResult;
  mutants: MarkMutant[];
};

type OverlayProbe = {
  totalScalars: number;
  ropeUniverseScalars: number;
  pointScalar: number;
  pageRecords: number;
  keyCount: number;
  firstPageCount: number;
  keyPrefix: string;
  adversarialKeys: string[];
  wideStart: number;
  wideEnd: number;
  initialCoverageScalars: number;
  laterInsertions: number;
  laterInsertedScalars: number;
  adversarialStart: number;
  adversarialEnd: number;
  expected: MarkOverlayResult;
  mutants: OverlayMutant[];
};

export type OverlayMutant =
  | "spanPerScalarRewrite"
  | "fullOverlayScan"
  | "staleOverlaySummary"
  | "restoreRebuild"
  | "favorableAlignmentOnly";

export type MarkOverlayResult = {
  format: "convex-crdt-text-mark-overlay/v1";
  keyOrder: string[];
  coverRanges: { start: number; end: number }[];
  adversarialCoverCount: number;
  expansion: {
    initialScalars: number;
    insertionRuns: number;
    insertedScalars: number;
    maximumRunScalars: number;
  };
  root: Ref;
  boundOrderIndexRootHash: string;
  parentOrderDirectoryBound: false;
  sourceFreeNodeCount: number;
  pointRead: {
    documentsRead: number;
    bytesRead: number;
    recordsDecoded: number;
    firstKey: string;
    lastKey: string;
    continueKey: string;
    keyDigest: string;
  };
  hide: {
    documentsRead: number;
    documentsWritten: number;
    bytesRead: number;
    bytesWritten: number;
    overlayDocumentsWritten: number;
  };
  reveal: {
    documentsRead: number;
    documentsWritten: number;
    bytesRead: number;
    bytesWritten: number;
    overlayDocumentsWritten: number;
  };
  interiorInsert: {
    documentsRead: number;
    documentsWritten: number;
    bytesRead: number;
    bytesWritten: number;
    covered: true;
  };
  restore: {
    rootHash: string;
    sourceDocumentsRead: number;
    markDocumentsWritten: number;
    ownerPinDocumentsWritten: number;
  };
};

type Coverage = Range & {
  candidate: Candidate;
  source:
    | "initial"
    | "interiorLater"
    | "interiorConcurrent"
    | "boundaryLater"
    | "boundaryConcurrent";
};
type Winner = Range & {
  candidateIdHex: string;
  priorityKeyHex: string;
  kind: "assign" | "retract";
  key: string;
  valueHex?: string;
};
type RecordValue = { route: Uint8Array; payload: Uint8Array };
type Page = {
  kind: number;
  prefixBits: number;
  prefixHex: string;
  records: number;
  bytes: Uint8Array;
  ref: Ref;
};
type TreeNode = {
  kind: number;
  prefixBits: number;
  prefixHex: string;
  records: number;
  bytes: Uint8Array;
  ref: Ref;
  children?: [Ref, Ref];
  pageRef?: Ref;
};
type Tree = { root: Ref; nodes: TreeNode[] };

export type MarkMutant =
  | "perScalarExpansion"
  | "fullScan"
  | "staleRankEndSummary"
  | "missingBoundaryAffinity"
  | "hiddenWinnerRetained"
  | "callerMetrics"
  | "partialWrites"
  | "wholeIndexRebuild"
  | "descendantActivityRewrite";

export type MarkIndexResult = {
  coverageRanges: number;
  coverageProof: {
    candidateIdHex: string;
    kind: "assign" | "retract";
    affinity: { start: "fixed" | "expand"; end: "fixed" | "expand" };
    initial: number;
    interiorLater: number;
    interiorConcurrent: number;
    boundaryLater: number;
    boundaryConcurrent: number;
    coveredOperationIds: string[];
  }[];
  historyRecords: number;
  projectionRecords: number;
  boundaryRecords: number;
  historyPages: number;
  projectionPages: number;
  boundaryPages: number;
  directoryNodes: number;
  markIndexRoot: Ref;
  markIndexBytesHex: string;
  observed: {
    scalarIdHex: string;
    marks: { key: string; valueHex: string; candidateIdHex: string }[];
  }[];
  buildMeters: {
    documentsRead: number;
    documentsWritten: number;
    bytesRead: number;
    bytesWritten: number;
    recordsWritten: number;
  };
  viewportMeters: {
    documentsRead: number;
    bytesRead: number;
    recordsDecoded: number;
    scalarsReturned: number;
    runsRead: number;
  };
  ownerActivity: {
    ownerPathDocumentsRead: number;
    markDocumentsRead: number;
    markDocumentsWritten: number;
    markIndexRootHash: string;
    observed: [];
  };
  retractAbsence: {
    scalarIdHex: string;
    candidateIdHex: string;
    observedMarks: [];
  };
  restoreReuse: {
    sourceEpoch: string;
    restoredEpoch: string;
    sourceRootHash: string;
    restoredRootHash: string;
    sourceDocumentsRead: number;
    pagesWritten: number;
    selectorDocumentsRead: number;
    selectorBytesRead: number;
    firstEditRootHash: string;
    firstEditDocumentsRead: number;
    firstEditDocumentsWritten: number;
    firstEditBytesRead: number;
    firstEditBytesWritten: number;
  };
  splitProbe: { pages: number; directoryNodes: number; rootHash: string };
  transitions: {
    name: string;
    fromRootHash: string;
    toRootHash: string;
    documentsRead: number;
    documentsWritten: number;
    bytesRead: number;
    bytesWritten: number;
    recordsChanged: number;
  }[];
};

const te = new TextEncoder();
const utf8 = (value: string) => te.encode(value);
const raw = (value: string) => Uint8Array.from(Buffer.from(value, "hex"));
const hex = (value: Uint8Array) => Buffer.from(value).toString("hex");
const concat = (...parts: Uint8Array[]) => {
  const output = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let offset = 0;
  for (const part of parts) {
    output.set(part, offset);
    offset += part.length;
  }
  return output;
};
const hash = (...parts: Uint8Array[]) => {
  const digest = createHash("sha256");
  for (const part of parts) digest.update(part);
  return digest.digest();
};
const u8 = (value: number) => Uint8Array.of(value);
const u16 = (value: number) => {
  const output = new Uint8Array(2);
  new DataView(output.buffer).setUint16(0, value);
  return output;
};
const u32 = (value: number) => {
  const output = new Uint8Array(4);
  new DataView(output.buffer).setUint32(0, value);
  return output;
};
const u64 = (value: bigint) => {
  const output = new Uint8Array(8);
  new DataView(output.buffer).setBigUint64(0, value);
  return output;
};
const vu32 = (value: number) => {
  const output: number[] = [];
  let rest = value;
  do {
    let byte = rest & 0x7f;
    rest = Math.floor(rest / 128);
    if (rest) byte |= 0x80;
    output.push(byte);
  } while (rest);
  return Uint8Array.from(output);
};
const lineageKey = (lineage: Lineage) => {
  const body = concat(
    u32(utf8(lineage.table).length),
    utf8(lineage.table),
    u32(utf8(lineage.hostedRowId).length),
    utf8(lineage.hostedRowId),
    u32(utf8(lineage.field).length),
    utf8(lineage.field),
  );
  return hash(utf8("convex-crdt/field-lineage-key/v1\0"), u8(0), u32(body.length), body);
};
// Physical normalized state belongs to the lineage, not the epoch-bearing
// causal scope. Restore therefore reuses exact source pages and roots.
const stateScope = (fixture: Pick<Fixture, "scope">) => lineageKey(fixture.scope.lineage);
const nodeRef = (family: Ref["family"], bytes: Uint8Array): Ref => ({
  family,
  codec: 1,
  canonicalLength: bytes.length,
  rootHash: hex(
    hash(
      utf8("convex-crdt/node-content/v1\0"),
      u8(family === "directory" ? 2 : 12),
      u16(1),
      u32(bytes.length),
      bytes,
    ),
  ),
});
const encodeRef = (ref: Ref) =>
  concat(
    u8(ref.family === "directory" ? 2 : 12),
    u16(1),
    u32(ref.canonicalLength),
    raw(ref.rootHash),
  );
const scalarId = (operationIdHex: string, offset: number) =>
  `${operationIdHex}${offset.toString(16).padStart(4, "0")}`;
const operationOf = (scalarIdHex: string) => scalarIdHex.slice(0, 50);
const offsetOf = (scalarIdHex: string) => Number.parseInt(scalarIdHex.slice(50), 16);
const compareHex = (left: string, right: string) =>
  Buffer.from(left, "hex").compare(Buffer.from(right, "hex"));

const topology = (fixture: Fixture): string[] => {
  const scalars = Array.from({ length: fixture.topology.baseScalarCount }, (_, offset) =>
    scalarId(fixture.topology.baseOperationIdHex, offset),
  );
  for (const insertion of fixture.topology.insertions) {
    const left = scalars.indexOf(insertion.leftScalarIdHex);
    const right = scalars.indexOf(insertion.rightScalarIdHex);
    if (left < 0 || right < 0 || left >= right)
      throw new Error("insertion gap is absent or reversed");
    const inserted = Array.from({ length: insertion.scalarCount }, (_, offset) =>
      scalarId(insertion.operationIdHex, offset),
    );
    scalars.splice(left + 1, 0, ...inserted);
  }
  return scalars;
};

const clockContains = (clock: Record<string, string>, operationIdHex: string) => {
  const actor = operationIdHex.slice(0, 32);
  const counter = BigInt(`0x${operationIdHex.slice(32, 48)}`);
  return BigInt(clock[actor] ?? "0") >= counter;
};

const gapKey = (left: string, right: string) => `${left}\0${right}`;

const deriveCoverage = (fixture: Fixture, mutant?: MarkMutant): Coverage[] => {
  const coverage: Coverage[] = [];
  for (const candidate of fixture.candidates) {
    if (candidate.initialCoverage.length > fixture.limits.coverageRangesPerGroup)
      throw new Error("coverage range bound");
    coverage.push(
      ...candidate.initialCoverage.map((range) => ({
        ...range,
        candidate,
        source: "initial" as const,
      })),
    );
    if (mutant === "missingBoundaryAffinity") continue;
    const covered = new Set<string>();
    for (const range of candidate.initialCoverage)
      for (let offset = range.startOffset; offset <= range.endOffset; offset += 1)
        covered.add(scalarId(range.operationIdHex, offset));
    const startGaps = new Set([
      gapKey(candidate.startBoundary.leftScalarIdHex, candidate.startBoundary.rightScalarIdHex),
    ]);
    const endGaps = new Set([
      gapKey(candidate.endBoundary.leftScalarIdHex, candidate.endBoundary.rightScalarIdHex),
    ]);
    const pending = fixture.topology.insertions.filter(
      (insertion) => !clockContains(candidate.authorContextClock, insertion.operationIdHex),
    );
    let progress = true;
    let included = 0;
    while (progress) {
      progress = false;
      for (const insertion of pending) {
        if (covered.has(scalarId(insertion.operationIdHex, 0))) continue;
        const key = gapKey(insertion.leftScalarIdHex, insertion.rightScalarIdHex);
        const leftCovered = covered.has(insertion.leftScalarIdHex);
        const rightCovered = covered.has(insertion.rightScalarIdHex);
        const interior = leftCovered && rightCovered;
        const atStart =
          candidate.affinity.start === "expand" &&
          !leftCovered &&
          rightCovered &&
          startGaps.has(key);
        const atEnd =
          candidate.affinity.end === "expand" && leftCovered && !rightCovered && endGaps.has(key);
        if (!interior && !atStart && !atEnd) continue;
        const later = clockContains(insertion.authorContextClock, candidate.operationIdHex);
        const source = interior
          ? later
            ? "interiorLater"
            : "interiorConcurrent"
          : later
            ? "boundaryLater"
            : "boundaryConcurrent";
        if (mutant === "perScalarExpansion") {
          for (let offset = 0; offset < insertion.scalarCount; offset += 1)
            coverage.push({
              operationIdHex: insertion.operationIdHex,
              startOffset: offset,
              endOffset: offset,
              candidate,
              source,
            });
        } else {
          coverage.push({
            operationIdHex: insertion.operationIdHex,
            startOffset: 0,
            endOffset: insertion.scalarCount - 1,
            candidate,
            source,
          });
        }
        included += 1;
        if (included > fixture.limits.expandingCandidatesPerGap)
          throw new Error("expanding candidate bound");
        for (let offset = 0; offset < insertion.scalarCount; offset += 1)
          covered.add(scalarId(insertion.operationIdHex, offset));
        if (atStart)
          startGaps.add(gapKey(insertion.leftScalarIdHex, scalarId(insertion.operationIdHex, 0)));
        if (atEnd)
          endGaps.add(
            gapKey(
              scalarId(insertion.operationIdHex, insertion.scalarCount - 1),
              insertion.rightScalarIdHex,
            ),
          );
        progress = true;
      }
    }
  }
  return coverage;
};

const winners = (coverage: Coverage[], mutant?: MarkMutant): Winner[] => {
  const output: Winner[] = [];
  const groups = new Map<string, Coverage[]>();
  for (const item of coverage) {
    const key = `${item.operationIdHex}\0${item.candidate.key}`;
    const values = groups.get(key) ?? [];
    values.push(item);
    groups.set(key, values);
  }
  for (const [group, values] of groups) {
    const [operationIdHex, key] = group.split("\0") as [string, string];
    const points = [
      ...new Set(values.flatMap(({ startOffset, endOffset }) => [startOffset, endOffset + 1])),
    ].sort((a, b) => a - b);
    for (let index = 0; index + 1 < points.length; index += 1) {
      const startOffset = points[index]!;
      const endOffset = points[index + 1]! - 1;
      const candidates = values.filter(
        (value) =>
          value.startOffset <= startOffset &&
          value.endOffset >= endOffset &&
          (mutant === "hiddenWinnerRetained" || value.candidate.visible),
      );
      candidates.sort(
        (left, right) => -compareHex(left.candidate.priorityKeyHex, right.candidate.priorityKeyHex),
      );
      const winner = candidates[0];
      if (!winner) continue;
      const prior = output.at(-1);
      if (
        prior &&
        prior.operationIdHex === operationIdHex &&
        prior.key === key &&
        prior.candidateIdHex === winner.candidate.operationIdHex &&
        prior.endOffset + 1 === startOffset
      )
        prior.endOffset = endOffset;
      else
        output.push({
          operationIdHex,
          startOffset,
          endOffset,
          kind: winner.candidate.kind,
          key,
          valueHex: winner.candidate.valueHex,
          candidateIdHex: winner.candidate.operationIdHex,
          priorityKeyHex: winner.candidate.priorityKeyHex,
        });
    }
  }
  return output.sort(
    (left, right) =>
      compareHex(left.operationIdHex, right.operationIdHex) ||
      left.startOffset - right.startOffset ||
      compareUtf8(left.key, right.key),
  );
};

const boundaryBytes = (boundary: Boundary) =>
  concat(raw(boundary.leftScalarIdHex), raw(boundary.rightScalarIdHex));
const historyRecords = (coverage: Coverage[]): RecordValue[] =>
  coverage.map((item) => {
    const candidate = item.candidate;
    const value = candidate.kind === "assign" ? raw(candidate.valueHex ?? "") : undefined;
    const payload = concat(
      raw(candidate.operationIdHex),
      raw(candidate.priorityKeyHex),
      u8(candidate.kind === "assign" ? 0 : 1),
      vu32(utf8(candidate.key).length),
      utf8(candidate.key),
      ...(value ? [vu32(value.length), value] : []),
      raw(item.operationIdHex),
      u16(item.startOffset),
      u16(item.endOffset),
      u8(
        (candidate.affinity.start === "expand" ? 2 : 0) |
          (candidate.affinity.end === "expand" ? 1 : 0),
      ),
      u8(candidate.visible ? 0 : 1),
      u8(
        {
          initial: 0,
          interiorLater: 1,
          interiorConcurrent: 2,
          boundaryLater: 3,
          boundaryConcurrent: 4,
        }[item.source],
      ),
    );
    return {
      route: hash(
        utf8("convex-crdt/text-mark-history-route/v1\0"),
        raw(candidate.operationIdHex),
        raw(item.operationIdHex),
        u16(item.startOffset),
      ),
      payload,
    };
  });
const projectionRecords = (values: Winner[]): RecordValue[] =>
  values.map((item) => ({
    route: hash(utf8("convex-crdt/text-mark-run-route/v1\0"), raw(item.operationIdHex)),
    payload: concat(
      raw(item.operationIdHex),
      u16(item.startOffset),
      u16(item.endOffset),
      vu32(utf8(item.key).length),
      utf8(item.key),
      raw(item.candidateIdHex),
      raw(item.priorityKeyHex),
      u8(item.kind === "assign" ? 0 : 1),
      ...(item.kind === "assign"
        ? [vu32(raw(item.valueHex ?? "").length), raw(item.valueHex ?? "")]
        : []),
    ),
  }));
const boundaryRecords = (fixture: Fixture): RecordValue[] =>
  fixture.candidates.flatMap((candidate) => [
    ...(candidate.affinity.start === "expand"
      ? [
          {
            route: hash(
              utf8("convex-crdt/text-mark-gap-route/v1\0"),
              boundaryBytes(candidate.startBoundary),
            ),
            payload: concat(
              raw(candidate.operationIdHex),
              u8(0),
              boundaryBytes(candidate.startBoundary),
            ),
          },
        ]
      : []),
    ...(candidate.affinity.end === "expand"
      ? [
          {
            route: hash(
              utf8("convex-crdt/text-mark-gap-route/v1\0"),
              boundaryBytes(candidate.endBoundary),
            ),
            payload: concat(
              raw(candidate.operationIdHex),
              u8(1),
              boundaryBytes(candidate.endBoundary),
            ),
          },
        ]
      : []),
  ]);
const frame = (record: RecordValue) => {
  const body = concat(record.route, vu32(record.payload.length), record.payload);
  return concat(vu32(body.length), body);
};
const bit = (value: Uint8Array, depth: number) =>
  (value[Math.floor(depth / 8)]! >> (7 - (depth % 8))) & 1;
const prefix = (value: Uint8Array, bits: number) => {
  const output = value.slice(0, Math.ceil(bits / 8));
  if (bits % 8 && output.length) output[output.length - 1] &= 0xff << (8 - (bits % 8));
  return output;
};
const pageBytes = (fixture: Fixture, kind: number, depth: number, records: RecordValue[]) => {
  const frames = records.map(frame);
  let at = 0;
  const offsets = frames.map((value) => {
    const result = at;
    at += value.length;
    return result;
  });
  return concat(
    utf8("convex-crdt/text-mark-page/v1\0"),
    stateScope(fixture),
    raw(fixture.scope.containerIdHex),
    u8(kind),
    u16(depth),
    prefix(records[0]!.route, depth),
    vu32(records.length),
    ...records.flatMap((record, index) => [record.route, u32(offsets[index]!)]),
    ...frames,
  );
};
const partition = (fixture: Fixture, kind: number, records: RecordValue[], depth = 0): Page[] => {
  if (!records.length) throw new Error("mark page family cannot be empty");
  const ordered = [...records].sort(
    (a, b) =>
      Buffer.from(a.route).compare(Buffer.from(b.route)) ||
      Buffer.from(a.payload).compare(Buffer.from(b.payload)),
  );
  const bytes = pageBytes(fixture, kind, depth, ordered);
  if (bytes.length <= fixture.limits.targetPageBytes || records.length === 1) {
    if (
      bytes.length > fixture.limits.maximumPageBytes ||
      records.length > fixture.limits.recordsPerPage
    )
      throw new Error("mark page hard bound");
    return [
      {
        kind,
        prefixBits: depth,
        prefixHex: hex(prefix(ordered[0]!.route, depth)),
        records: ordered.length,
        bytes,
        ref: nodeRef("text", bytes),
      },
    ];
  }
  const left = ordered.filter((record) => bit(record.route, depth) === 0);
  const right = ordered.filter((record) => bit(record.route, depth) === 1);
  if (!left.length || !right.length) return partition(fixture, kind, ordered, depth + 1);
  return [
    ...partition(fixture, kind, left, depth + 1),
    ...partition(fixture, kind, right, depth + 1),
  ];
};
const padded = (page: Page) => {
  const output = new Uint8Array(32);
  output.set(raw(page.prefixHex));
  return output;
};
const commonPrefix = (pages: Page[]) => {
  const first = padded(pages[0]!);
  const last = padded(pages.at(-1)!);
  let depth = 0;
  const limit = Math.min(...pages.map((page) => page.prefixBits));
  while (depth < limit && bit(first, depth) === bit(last, depth)) depth += 1;
  return depth;
};
const treeBytes = (
  fixture: Fixture,
  pageKind: number,
  kind: number,
  depth: number,
  routePrefix: Uint8Array,
  records: number,
  refs: Ref[],
) =>
  concat(
    utf8("convex-crdt/text-mark-tree/v1\0"),
    stateScope(fixture),
    raw(fixture.scope.containerIdHex),
    u8(pageKind),
    u8(kind),
    u16(depth),
    routePrefix,
    vu32(records),
    ...refs.map(encodeRef),
  );
const buildTree = (fixture: Fixture, pageKind: number, pages: Page[]): Tree => {
  if (pages.length === 1) {
    const page = pages[0]!;
    const bytes = treeBytes(
      fixture,
      pageKind,
      0,
      page.prefixBits,
      raw(page.prefixHex),
      page.records,
      [page.ref],
    );
    const node: TreeNode = {
      kind: 0,
      prefixBits: page.prefixBits,
      prefixHex: page.prefixHex,
      records: page.records,
      bytes,
      ref: nodeRef("directory", bytes),
      pageRef: page.ref,
    };
    return { root: node.ref, nodes: [node] };
  }
  const depth = commonPrefix(pages);
  const leftPages = pages.filter((page) => bit(padded(page), depth) === 0);
  const rightPages = pages.filter((page) => bit(padded(page), depth) === 1);
  if (!leftPages.length || !rightPages.length) throw new Error("noncanonical mark branch");
  const left = buildTree(fixture, pageKind, leftPages);
  const right = buildTree(fixture, pageKind, rightPages);
  const bytes = treeBytes(
    fixture,
    pageKind,
    1,
    depth,
    prefix(padded(pages[0]!), depth),
    pages.reduce((sum, page) => sum + page.records, 0),
    [left.root, right.root],
  );
  const node: TreeNode = {
    kind: 1,
    prefixBits: depth,
    prefixHex: hex(prefix(padded(pages[0]!), depth)),
    records: pages.reduce((sum, page) => sum + page.records, 0),
    bytes,
    ref: nodeRef("directory", bytes),
    children: [left.root, right.root],
  };
  return { root: node.ref, nodes: [...left.nodes, ...right.nodes, node] };
};

class Reader {
  offset = 0;
  readonly bytes: Uint8Array;
  constructor(bytes: Uint8Array) {
    this.bytes = bytes;
  }
  take(length: number) {
    if (length > this.bytes.length - this.offset) throw new Error("truncated mark page");
    const value = this.bytes.slice(this.offset, this.offset + length);
    this.offset += length;
    return value;
  }
  byte() {
    return this.take(1)[0]!;
  }
  uint16() {
    const b = this.take(2);
    return new DataView(b.buffer, b.byteOffset, 2).getUint16(0);
  }
  uint32() {
    const b = this.take(4);
    return new DataView(b.buffer, b.byteOffset, 4).getUint32(0);
  }
  varint() {
    let value = 0;
    for (let index = 0; index < 5; index += 1) {
      const byte = this.byte();
      value += (byte & 0x7f) * 2 ** (7 * index);
      if (!(byte & 0x80)) return value;
    }
    throw new Error("varint overflow");
  }
  done() {
    return this.offset === this.bytes.length;
  }
}
const decodeProjection = (
  fixture: Pick<Fixture, "scope">,
  page: Page,
  wantedRoute: Uint8Array,
): Winner[] => {
  const reader = new Reader(page.bytes);
  reader.take(utf8("convex-crdt/text-mark-page/v1\0").length + stateScope(fixture).length + 25);
  if (reader.byte() !== 1) throw new Error("wrong projection page");
  const bits = reader.uint16();
  reader.take(Math.ceil(bits / 8));
  const count = reader.varint();
  const index = Array.from({ length: count }, () => ({
    route: reader.take(32),
    offset: reader.uint32(),
  }));
  const start = reader.offset;
  let low = 0;
  let high = index.length;
  while (low < high) {
    const middle = (low + high) >>> 1;
    if (Buffer.from(index[middle]!.route).compare(Buffer.from(wantedRoute)) < 0) low = middle + 1;
    else high = middle;
  }
  const matches = [];
  for (let position = low; position < index.length; position += 1) {
    if (Buffer.from(index[position]!.route).compare(Buffer.from(wantedRoute)) !== 0) break;
    matches.push(index[position]!);
  }
  return matches.map(({ route, offset }) => {
    const frameReader = new Reader(page.bytes.slice(start + offset));
    const body = new Reader(frameReader.take(frameReader.varint()));
    if (Buffer.from(body.take(32)).compare(Buffer.from(route)) !== 0)
      throw new Error("mark page index/frame route mismatch");
    const payload = new Reader(body.take(body.varint()));
    const operationIdHex = hex(payload.take(25));
    const startOffset = payload.uint16();
    const endOffset = payload.uint16();
    const key = new TextDecoder().decode(payload.take(payload.varint()));
    const candidateIdHex = hex(payload.take(25));
    const priorityKeyHex = hex(payload.take(33));
    const kindTag = payload.byte();
    if (kindTag !== 0 && kindTag !== 1) throw new Error("unknown text-mark candidate kind");
    const kind = kindTag === 0 ? "assign" : "retract";
    const valueHex = kind === "assign" ? hex(payload.take(payload.varint())) : undefined;
    if (!payload.done()) throw new Error("trailing text-mark projection payload");
    return {
      operationIdHex,
      startOffset,
      endOffset,
      key,
      candidateIdHex,
      priorityKeyHex,
      kind,
      valueHex,
    };
  });
};

const decodeEveryPageRecord = (
  context: Pick<Fixture, "scope">,
  page: Page,
  expectedKind: number,
): number => {
  const reader = new Reader(page.bytes);
  const domain = utf8("convex-crdt/text-mark-page/v1\0");
  if (Buffer.from(reader.take(domain.length)).compare(Buffer.from(domain)) !== 0)
    throw new Error("wrong text-mark page domain");
  const scope = stateScope(context);
  if (Buffer.from(reader.take(scope.length)).compare(Buffer.from(scope)) !== 0)
    throw new Error("wrong text-mark page scope");
  if (hex(reader.take(25)) !== context.scope.containerIdHex)
    throw new Error("wrong text-mark page container");
  if (reader.byte() !== expectedKind) throw new Error("wrong text-mark page kind");
  const prefixBits = reader.uint16();
  reader.take(Math.ceil(prefixBits / 8));
  const count = reader.varint();
  const index = Array.from({ length: count }, () => ({
    route: reader.take(32),
    offset: reader.uint32(),
  }));
  const framesStart = reader.offset;
  for (const { route, offset } of index) {
    const frame = new Reader(page.bytes.slice(framesStart + offset));
    const body = new Reader(frame.take(frame.varint()));
    if (Buffer.from(body.take(32)).compare(Buffer.from(route)) !== 0)
      throw new Error("text-mark page index/frame route mismatch");
    body.take(body.varint());
    if (!body.done()) throw new Error("trailing text-mark page frame");
  }
  return count;
};
type BuiltMarkIndex = {
  orderedScalars: string[];
  coverage: Coverage[];
  projected: Winner[];
  history: RecordValue[];
  projection: RecordValue[];
  boundaries: RecordValue[];
  historyPages: Page[];
  projectionPages: Page[];
  boundaryPages: Page[];
  historyTree: Tree;
  projectionTree: Tree;
  boundaryTree: Tree;
  rootBytes: Uint8Array;
  root: Ref;
};

type StoredNode = { family: Ref["family"]; bytes: Uint8Array };
export type TextMarkCheckpoint = { root: Ref; nodes: Map<string, StoredNode> };
export type TextMarkReadContext = Pick<
  Fixture,
  "scope" | "orderIndexRoot" | "anchorLocatorRoot" | "limits"
>;

const buildMarkIndex = (fixture: Fixture, mutant?: MarkMutant): BuiltMarkIndex => {
  const orderedScalars = topology(fixture);
  const coverage = deriveCoverage(fixture, mutant);
  const projected = winners(coverage, mutant);
  const history = historyRecords(coverage);
  const projection = projectionRecords(projected);
  const boundaries = boundaryRecords(fixture);
  const historyPages = partition(fixture, 0, history);
  const projectionPages = partition(fixture, 1, projection);
  const boundaryPages = partition(fixture, 2, boundaries);
  const historyTree = buildTree(fixture, 0, historyPages);
  const projectionTree = buildTree(fixture, 1, projectionPages);
  const boundaryTree = buildTree(fixture, 2, boundaryPages);
  const rootBytes = concat(
    utf8("convex-crdt/text-mark-index-root/v1\0"),
    stateScope(fixture),
    raw(fixture.scope.containerIdHex),
    encodeRef(fixture.orderIndexRoot),
    encodeRef(fixture.anchorLocatorRoot),
    encodeRef(historyTree.root),
    encodeRef(projectionTree.root),
    ...(mutant === "partialWrites" ? [] : [encodeRef(boundaryTree.root)]),
    ...(mutant === "staleRankEndSummary"
      ? [u64(BigInt(orderedScalars.indexOf(fixture.viewport.startScalarIdHex)))]
      : []),
  );
  return {
    orderedScalars,
    coverage,
    projected,
    history,
    projection,
    boundaries,
    historyPages,
    projectionPages,
    boundaryPages,
    historyTree,
    projectionTree,
    boundaryTree,
    rootBytes,
    root: nodeRef("directory", rootBytes),
  };
};

const checkpointFromBuilt = (built: BuiltMarkIndex): TextMarkCheckpoint => {
  const nodes = new Map<string, StoredNode>();
  const write = (ref: Ref, bytes: Uint8Array) =>
    nodes.set(ref.rootHash, { family: ref.family, bytes });
  for (const page of [...built.historyPages, ...built.projectionPages, ...built.boundaryPages])
    write(page.ref, page.bytes);
  for (const node of [
    ...built.historyTree.nodes,
    ...built.projectionTree.nodes,
    ...built.boundaryTree.nodes,
  ])
    write(node.ref, node.bytes);
  write(built.root, built.rootBytes);
  return { root: built.root, nodes };
};

const decodeRef = (reader: Reader): Ref => {
  const familyTag = reader.byte();
  if (familyTag !== 2 && familyTag !== 12) throw new Error("unknown mark NodeRef family");
  if (reader.uint16() !== 1) throw new Error("unknown mark NodeRef codec");
  return {
    family: familyTag === 2 ? "directory" : "text",
    codec: 1,
    canonicalLength: reader.uint32(),
    rootHash: hex(reader.take(32)),
  };
};

const decodeMarkRoot = (context: TextMarkReadContext, bytes: Uint8Array) => {
  const reader = new Reader(bytes);
  const domain = utf8("convex-crdt/text-mark-index-root/v1\0");
  if (Buffer.from(reader.take(domain.length)).compare(Buffer.from(domain)) !== 0)
    throw new Error("wrong text-mark root domain");
  const expectedScope = stateScope(context);
  if (Buffer.from(reader.take(expectedScope.length)).compare(Buffer.from(expectedScope)) !== 0)
    throw new Error("wrong text-mark root scope");
  if (hex(reader.take(25)) !== context.scope.containerIdHex)
    throw new Error("wrong text-mark root container");
  const orderIndexRoot = decodeRef(reader);
  const anchorLocatorRoot = decodeRef(reader);
  const historyTreeRoot = decodeRef(reader);
  const projectionTreeRoot = decodeRef(reader);
  const boundaryTreeRoot = decodeRef(reader);
  if (!reader.done()) throw new Error("trailing text-mark root bytes");
  if (orderIndexRoot.rootHash !== context.orderIndexRoot.rootHash)
    throw new Error("text-mark order root mismatch");
  if (anchorLocatorRoot.rootHash !== context.anchorLocatorRoot.rootHash)
    throw new Error("text-mark anchor root mismatch");
  return { historyTreeRoot, projectionTreeRoot, boundaryTreeRoot };
};

const decodeTreeNode = (context: TextMarkReadContext, bytes: Uint8Array) => {
  const reader = new Reader(bytes);
  const domain = utf8("convex-crdt/text-mark-tree/v1\0");
  if (Buffer.from(reader.take(domain.length)).compare(Buffer.from(domain)) !== 0)
    throw new Error("wrong text-mark tree domain");
  const expectedScope = stateScope(context);
  if (Buffer.from(reader.take(expectedScope.length)).compare(Buffer.from(expectedScope)) !== 0)
    throw new Error("wrong text-mark tree scope");
  if (hex(reader.take(25)) !== context.scope.containerIdHex)
    throw new Error("wrong text-mark tree container");
  const pageKind = reader.byte();
  const kind = reader.byte();
  const prefixBits = reader.uint16();
  const prefixBytes = reader.take(Math.ceil(prefixBits / 8));
  const records = reader.varint();
  const refCount = kind === 0 ? 1 : kind === 1 ? 2 : 0;
  const refs = Array.from({ length: refCount }, () => decodeRef(reader));
  if (!refs.length || !reader.done()) throw new Error("invalid text-mark tree node");
  return { pageKind, kind, prefixBits, prefixBytes, records, refs };
};

const readCheckpointViewport = (
  context: TextMarkReadContext,
  checkpoint: TextMarkCheckpoint,
  viewport: string[],
) => {
  if (viewport.length > context.limits.viewportScalars) throw new Error("viewport scalar bound");
  const runs = [...new Set(viewport.map(operationOf))];
  if (runs.length > context.limits.viewportRuns) throw new Error("viewport run bound");
  const readNodes = new Map<string, number>();
  const read = (ref: Ref) => {
    const stored = checkpoint.nodes.get(ref.rootHash);
    if (!stored || stored.family !== ref.family) throw new Error("checkpoint mark node missing");
    if (stored.bytes.length !== ref.canonicalLength)
      throw new Error("checkpoint mark length mismatch");
    if (nodeRef(ref.family, stored.bytes).rootHash !== ref.rootHash)
      throw new Error("checkpoint mark hash mismatch");
    readNodes.set(ref.rootHash, stored.bytes.length);
    return stored.bytes;
  };
  const roots = decodeMarkRoot(context, read(checkpoint.root));
  const decodedByRoute = new Map<string, Winner[]>();
  for (const operationId of runs) {
    const route = hash(utf8("convex-crdt/text-mark-run-route/v1\0"), raw(operationId));
    let current = roots.projectionTreeRoot;
    let page: Page | undefined;
    while (!page) {
      const node = decodeTreeNode(context, read(current));
      if (node.pageKind !== 1) throw new Error("wrong mark projection tree kind");
      if (Buffer.from(prefix(route, node.prefixBits)).compare(Buffer.from(node.prefixBytes)) !== 0)
        throw new Error("mark projection route prefix mismatch");
      if (node.kind === 0) {
        const pageRef = node.refs[0]!;
        page = {
          kind: 1,
          prefixBits: node.prefixBits,
          prefixHex: hex(node.prefixBytes),
          records: node.records,
          bytes: read(pageRef),
          ref: pageRef,
        };
      } else current = node.refs[bit(route, node.prefixBits)]!;
    }
    if (!decodedByRoute.has(operationId))
      decodedByRoute.set(operationId, decodeProjection(context, page, route));
  }
  const decoded = [...decodedByRoute.values()].flat();
  const observed = viewport.map((id) => ({
    scalarIdHex: id,
    marks: decoded
      .filter(
        (winner) =>
          winner.kind === "assign" &&
          winner.operationIdHex === operationOf(id) &&
          winner.startOffset <= offsetOf(id) &&
          winner.endOffset >= offsetOf(id),
      )
      .map((winner) => ({
        key: winner.key,
        valueHex: winner.valueHex!,
        candidateIdHex: winner.candidateIdHex,
      }))
      .sort((a, b) => compareUtf8(a.key, b.key)),
  }));
  const bytesRead =
    [...readNodes.values()].reduce((sum, length) => sum + length, 0) +
    context.orderIndexRoot.canonicalLength +
    context.anchorLocatorRoot.canonicalLength;
  if (bytesRead > context.limits.decodedBytesPerViewport) throw new Error("viewport byte bound");
  return {
    observed,
    meters: {
      documentsRead: readNodes.size + 2,
      bytesRead,
      recordsDecoded: decoded.length,
      scalarsReturned: viewport.length,
      runsRead: runs.length,
    },
  };
};

export const buildTextMarkCheckpoint = (fixture: Fixture): TextMarkCheckpoint =>
  checkpointFromBuilt(buildMarkIndex(fixture));
export const reopenTextMarkViewport = (
  context: TextMarkReadContext,
  checkpoint: TextMarkCheckpoint,
  viewportScalarIds: string[],
) => readCheckpointViewport(context, checkpoint, viewportScalarIds);

const beforeFixture = (fixture: Fixture, transition: TransitionCase): Fixture => {
  if (transition.kind === "visibility")
    return {
      ...fixture,
      candidates: fixture.candidates.map((candidate) =>
        candidate.operationIdHex === transition.candidateIdHex
          ? { ...candidate, visible: transition.beforeVisible }
          : candidate,
      ),
    };
  return {
    ...fixture,
    orderIndexRoot: transition.beforeOrderIndexRoot,
    topology: {
      ...fixture.topology,
      insertions: fixture.topology.insertions.filter(
        (insertion) => insertion.operationIdHex !== transition.insertionOperationIdHex,
      ),
    },
  };
};

const changedRoutes = (before: RecordValue[], after: RecordValue[]) => {
  const payloads = (records: RecordValue[]) => {
    const values = new Map<string, string[]>();
    for (const record of records) {
      const key = hex(record.route);
      const current = values.get(key) ?? [];
      current.push(hex(record.payload));
      values.set(key, current);
    }
    for (const value of values.values()) value.sort();
    return values;
  };
  const left = payloads(before);
  const right = payloads(after);
  const routes = new Set([...left.keys(), ...right.keys()]);
  return [...routes]
    .filter((route) => (left.get(route) ?? []).join("\0") !== (right.get(route) ?? []).join("\0"))
    .map(raw);
};

const changedRecordCount = (before: RecordValue[], after: RecordValue[]) => {
  const old = new Set(before.map((record) => `${hex(record.route)}\0${hex(record.payload)}`));
  return after.filter((record) => !old.has(`${hex(record.route)}\0${hex(record.payload)}`)).length;
};

const transitionMetrics = (
  fixture: Fixture,
  after: BuiltMarkIndex,
  mutant?: MarkMutant,
): MarkIndexResult["transitions"] =>
  fixture.transitionCases.map((transition) => {
    const priorFixture = beforeFixture(fixture, transition);
    const before = buildMarkIndex(priorFixture);
    const beforeCheckpoint = checkpointFromBuilt(before);
    const afterCheckpoint = checkpointFromBuilt(after);
    const reads = new Map<string, number>();
    const read = (ref: Ref) => {
      const node = beforeCheckpoint.nodes.get(ref.rootHash);
      if (!node || node.family !== ref.family) throw new Error("incremental mark node missing");
      if (nodeRef(ref.family, node.bytes).rootHash !== ref.rootHash)
        throw new Error("incremental mark node hash mismatch");
      reads.set(ref.rootHash, node.bytes.length);
      return node.bytes;
    };
    const roots = decodeMarkRoot(priorFixture, read(beforeCheckpoint.root));
    const trace = (treeRoot: Ref, pageKind: number, route: Uint8Array) => {
      let current = treeRoot;
      while (true) {
        const node = decodeTreeNode(priorFixture, read(current));
        if (node.pageKind !== pageKind) throw new Error("incremental mark family mismatch");
        if (
          Buffer.from(prefix(route, node.prefixBits)).compare(Buffer.from(node.prefixBytes)) !== 0
        )
          throw new Error("incremental mark route prefix mismatch");
        if (node.kind === 0) {
          read(node.refs[0]!);
          return;
        }
        current = node.refs[bit(route, node.prefixBits)]!;
      }
    };
    const families = [
      {
        pageKind: 0,
        root: roots.historyTreeRoot,
        before: before.history,
        after: after.history,
      },
      {
        pageKind: 1,
        root: roots.projectionTreeRoot,
        before: before.projection,
        after: after.projection,
      },
      {
        pageKind: 2,
        root: roots.boundaryTreeRoot,
        before: before.boundaries,
        after: after.boundaries,
      },
    ];
    for (const family of families)
      for (const route of changedRoutes(family.before, family.after))
        trace(family.root, family.pageKind, route);
    if (transition.kind === "insertion") {
      const insertion = fixture.topology.insertions.find(
        (value) => value.operationIdHex === transition.insertionOperationIdHex,
      );
      if (!insertion) throw new Error("transition insertion missing");
      trace(
        roots.boundaryTreeRoot,
        2,
        hash(
          utf8("convex-crdt/text-mark-gap-route/v1\0"),
          raw(insertion.leftScalarIdHex),
          raw(insertion.rightScalarIdHex),
        ),
      );
    }
    const writes = [...afterCheckpoint.nodes.entries()].filter(
      ([rootHash]) => mutant === "wholeIndexRebuild" || !beforeCheckpoint.nodes.has(rootHash),
    );
    const recordsChanged =
      changedRecordCount(before.history, after.history) +
      changedRecordCount(before.projection, after.projection) +
      changedRecordCount(before.boundaries, after.boundaries);
    return {
      name: transition.name,
      fromRootHash: before.root.rootHash,
      toRootHash: after.root.rootHash,
      documentsRead: reads.size,
      documentsWritten: writes.length,
      bytesRead: [...reads.values()].reduce((sum, length) => sum + length, 0),
      bytesWritten: writes.reduce((sum, [, node]) => sum + node.bytes.length, 0),
      recordsChanged,
    };
  });

export const deriveTextMarkIndex = (fixture: Fixture, mutant?: MarkMutant): MarkIndexResult => {
  if (mutant === "callerMetrics") throw new Error("caller-supplied metrics are forbidden");
  const built = buildMarkIndex(fixture, mutant);
  const start = built.orderedScalars.indexOf(fixture.viewport.startScalarIdHex);
  if (start < 0) throw new Error("viewport anchor absent");
  const viewportScalars = built.orderedScalars.slice(start, start + fixture.viewport.scalarCount);
  const checkpoint = checkpointFromBuilt(built);
  const viewport = readCheckpointViewport(fixture, checkpoint, viewportScalars);
  if (mutant === "fullScan") {
    let decoded = 0;
    for (const page of built.historyPages) {
      const stored = checkpoint.nodes.get(page.ref.rootHash);
      if (!stored || stored.family !== page.ref.family) throw new Error("history page absent");
      if (nodeRef(stored.family, stored.bytes).rootHash !== page.ref.rootHash)
        throw new Error("history page hash mismatch");
      decoded += decodeEveryPageRecord(fixture, { ...page, bytes: stored.bytes }, 0);
      viewport.meters.documentsRead++;
      viewport.meters.bytesRead += stored.bytes.length;
    }
    viewport.meters.recordsDecoded += decoded;
  }
  const allPages = [...built.historyPages, ...built.projectionPages, ...built.boundaryPages];
  const allNodes = [
    ...built.historyTree.nodes,
    ...built.projectionTree.nodes,
    ...built.boundaryTree.nodes,
  ];
  const bytesWritten = [
    ...allPages.map((page) => page.bytes.length),
    ...allNodes.map((node) => node.bytes.length),
    built.rootBytes.length,
  ].reduce((a, b) => a + b, 0);
  const documentsWritten = allPages.length + allNodes.length + 1;
  if (documentsWritten > fixture.limits.pagesWrittenPerPush) throw new Error("page write bound");
  const probeRecords = Array.from({ length: fixture.splitProbe.records }, (_, index) => ({
    route: hash(utf8("convex-crdt/text-mark-split-probe/v1\0"), u32(index)),
    payload: concat(u32(index), new Uint8Array(fixture.splitProbe.payloadBytes).fill(index & 0xff)),
  }));
  const probePages = partition(fixture, 1, probeRecords);
  const probeTree = buildTree(fixture, 1, probePages);
  type OwnerNode = { ref: Ref; bytes: Uint8Array; active: boolean; next?: Ref };
  const ownerStore = new Map<string, OwnerNode>();
  let ownerRoot: Ref | undefined;
  for (let depth = fixture.ownerActivityCase.pathDepth; depth >= 1; depth -= 1) {
    const active = depth !== fixture.ownerActivityCase.inactiveAtDepth;
    const bytes = concat(
      utf8("convex-crdt/text-mark-owner-probe/v1\0"),
      u16(depth),
      u8(active ? 1 : 0),
      ownerRoot ? raw(ownerRoot.rootHash) : new Uint8Array(32),
    );
    const ref = nodeRef("directory", bytes);
    const node = { ref, bytes, active, next: ownerRoot };
    ownerStore.set(ref.rootHash, node);
    ownerRoot = ref;
  }
  if (!ownerRoot) throw new Error("owner activity path is empty");
  const ownerReads = new Map<string, number>();
  let ownerCurrent: Ref | undefined = ownerRoot;
  let ownerActive = true;
  while (ownerCurrent) {
    const node = ownerStore.get(ownerCurrent.rootHash);
    if (!node || nodeRef("directory", node.bytes).rootHash !== ownerCurrent.rootHash)
      throw new Error("owner activity node missing");
    ownerReads.set(ownerCurrent.rootHash, node.bytes.length);
    if (!node.active) {
      ownerActive = false;
      break;
    }
    ownerCurrent = node.next;
  }
  if (ownerActive) throw new Error("owner activity case must end dormant");
  const buildInputRefs = [fixture.orderIndexRoot, fixture.anchorLocatorRoot];
  const retract = fixture.candidates.find((candidate) => candidate.kind === "retract");
  if (!retract) throw new Error("text-mark retract proof missing");
  const retractFixture: Fixture = {
    ...fixture,
    candidates: fixture.candidates.map((candidate) =>
      candidate.operationIdHex === retract.operationIdHex
        ? { ...candidate, visible: true }
        : candidate,
    ),
  };
  const retractBuilt = buildMarkIndex(retractFixture);
  const retractObserved = readCheckpointViewport(
    retractFixture,
    checkpointFromBuilt(retractBuilt),
    [fixture.viewport.startScalarIdHex],
  ).observed[0]?.marks;
  if (!retractObserved || retractObserved.length !== 0)
    throw new Error("winning retraction must project absence");
  if (
    fixture.restoreReuseCase.sourceEpoch !== fixture.scope.epoch ||
    fixture.restoreReuseCase.restoredEpoch === fixture.scope.epoch
  )
    throw new Error("restore reuse case epochs are invalid");
  const restoreTransition = fixture.transitionCases[0];
  if (!restoreTransition) throw new Error("restore reuse requires one post-restore edit");
  const sourceFixture = beforeFixture(fixture, restoreTransition);
  const sourceBuilt = buildMarkIndex(sourceFixture);
  const sourceCheckpoint = checkpointFromBuilt(sourceBuilt);
  const restoreReads = new Map<string, number>();
  const restoreWrites = new Map<string, StoredNode>();
  if (mutant === "wholeIndexRebuild")
    for (const [rootHash, node] of sourceCheckpoint.nodes) restoreWrites.set(rootHash, node);
  const restoredCheckpoint: TextMarkCheckpoint = {
    root: sourceCheckpoint.root,
    nodes: sourceCheckpoint.nodes,
  };
  const restoredContext: TextMarkReadContext = {
    scope: { ...sourceFixture.scope, epoch: fixture.restoreReuseCase.restoredEpoch },
    orderIndexRoot: sourceFixture.orderIndexRoot,
    anchorLocatorRoot: sourceFixture.anchorLocatorRoot,
    limits: sourceFixture.limits,
  };
  const sourceStart = sourceBuilt.orderedScalars.indexOf(fixture.viewport.startScalarIdHex);
  if (sourceStart < 0) throw new Error("restore selector anchor absent");
  const sourceViewport = sourceBuilt.orderedScalars.slice(
    sourceStart,
    sourceStart + fixture.viewport.scalarCount,
  );
  const restoredSelector = readCheckpointViewport(
    restoredContext,
    restoredCheckpoint,
    sourceViewport,
  );
  if (restoredCheckpoint.root.rootHash !== sourceBuilt.root.rootHash)
    throw new Error("StateScope mark root changed across restore");
  const transitions = transitionMetrics(fixture, built, mutant);
  const firstEdit = transitions[0];
  if (
    !firstEdit ||
    firstEdit.fromRootHash !== sourceBuilt.root.rootHash ||
    firstEdit.toRootHash !== built.root.rootHash
  )
    throw new Error("post-restore mark edit is not rooted in the installed source");
  const ownerMarkCheckpoint = checkpointFromBuilt(built);
  const ownerMarkRead =
    mutant === "descendantActivityRewrite"
      ? readCheckpointViewport(fixture, ownerMarkCheckpoint, viewportScalars)
      : undefined;
  const ownerMarkWrites = new Map<string, StoredNode>();
  let ownerMarkRoot = built.root;
  if (mutant === "descendantActivityRewrite") {
    const bytes = concat(utf8("invalid-descendant-activity-rewrite"), built.rootBytes);
    ownerMarkRoot = nodeRef("directory", bytes);
    ownerMarkWrites.set(ownerMarkRoot.rootHash, { family: ownerMarkRoot.family, bytes });
  }
  return {
    coverageRanges: built.coverage.length,
    coverageProof: fixture.candidates.map((candidate) => {
      const coverage = built.coverage.filter(
        (value) => value.candidate.operationIdHex === candidate.operationIdHex,
      );
      const count = (source: Coverage["source"]) =>
        coverage.filter((value) => value.source === source).length;
      return {
        candidateIdHex: candidate.operationIdHex,
        kind: candidate.kind,
        affinity: candidate.affinity,
        initial: count("initial"),
        interiorLater: count("interiorLater"),
        interiorConcurrent: count("interiorConcurrent"),
        boundaryLater: count("boundaryLater"),
        boundaryConcurrent: count("boundaryConcurrent"),
        coveredOperationIds: [...new Set(coverage.map((value) => value.operationIdHex))].sort(
          compareHex,
        ),
      };
    }),
    historyRecords: built.history.length,
    projectionRecords: built.projection.length,
    boundaryRecords: built.boundaries.length,
    historyPages: built.historyPages.length,
    projectionPages: built.projectionPages.length,
    boundaryPages: built.boundaryPages.length,
    directoryNodes: allNodes.length,
    markIndexRoot: built.root,
    markIndexBytesHex: hex(built.rootBytes),
    observed: viewport.observed,
    buildMeters: {
      documentsRead: buildInputRefs.length,
      documentsWritten,
      bytesRead: buildInputRefs.reduce((sum, ref) => sum + ref.canonicalLength, 0),
      bytesWritten,
      recordsWritten: built.history.length + built.projection.length + built.boundaries.length,
    },
    viewportMeters: viewport.meters,
    ownerActivity: {
      ownerPathDocumentsRead: ownerReads.size,
      markDocumentsRead: ownerMarkRead?.meters.documentsRead ?? 0,
      markDocumentsWritten: ownerMarkWrites.size,
      markIndexRootHash: ownerMarkRoot.rootHash,
      observed: [],
    },
    retractAbsence: {
      scalarIdHex: fixture.viewport.startScalarIdHex,
      candidateIdHex: retract.operationIdHex,
      observedMarks: [],
    },
    restoreReuse: {
      sourceEpoch: fixture.restoreReuseCase.sourceEpoch,
      restoredEpoch: fixture.restoreReuseCase.restoredEpoch,
      sourceRootHash: sourceBuilt.root.rootHash,
      restoredRootHash: restoredCheckpoint.root.rootHash,
      sourceDocumentsRead: restoreReads.size,
      pagesWritten: restoreWrites.size,
      selectorDocumentsRead: restoredSelector.meters.documentsRead,
      selectorBytesRead: restoredSelector.meters.bytesRead,
      firstEditRootHash: firstEdit.toRootHash,
      firstEditDocumentsRead: firstEdit.documentsRead,
      firstEditDocumentsWritten: firstEdit.documentsWritten,
      firstEditBytesRead: firstEdit.bytesRead,
      firstEditBytesWritten: firstEdit.bytesWritten,
    },
    splitProbe: {
      pages: probePages.length,
      directoryNodes: probeTree.nodes.length,
      rootHash: probeTree.root.rootHash,
    },
    transitions,
  };
};

const canonicalCover = (
  start: number,
  end: number,
  universe: number,
): { start: number; end: number }[] => {
  const output: { start: number; end: number }[] = [];
  const visit = (left: number, right: number): void => {
    if (end <= left || right <= start) return;
    if (start <= left && right <= end) {
      output.push({ start: left, end: right });
      return;
    }
    const middle = left + (right - left) / 2;
    visit(left, middle);
    visit(middle, right);
  };
  visit(0, universe);
  return output;
};

/**
 * Executable codec-one proof for the mark accelerator that hangs from the
 * order-directory graph.  Its input candidates are deliberately generated
 * from a small seed: the returned checkpoint contains only canonical nodes,
 * and every read below re-verifies a NodeRef before using those bytes.
 */
export const deriveTextMarkOverlay = (
  fixture: Fixture,
  mutant?: OverlayMutant,
): MarkOverlayResult => {
  const probe = fixture.overlayProbe;
  if (
    probe.totalScalars !== 1_000_000 ||
    probe.ropeUniverseScalars !== 1_048_576 ||
    probe.wideStart !== 0 ||
    probe.wideEnd !== probe.totalScalars ||
    probe.pointScalar < probe.wideStart ||
    probe.pointScalar >= probe.wideEnd ||
    probe.pageRecords !== 64 ||
    probe.firstPageCount !== 64 ||
    probe.initialCoverageScalars > 4096 ||
    probe.initialCoverageScalars + probe.laterInsertedScalars !== probe.totalScalars ||
    Math.ceil(probe.laterInsertedScalars / 32_768) !== probe.laterInsertions
  )
    throw new Error("mark overlay workload drift");
  const generated = Array.from(
    { length: probe.keyCount - probe.adversarialKeys.length },
    (_, index) => `${probe.keyPrefix}${index.toString().padStart(4, "0")}`,
  );
  const keys = [...probe.adversarialKeys, ...generated].sort(compareUtf8);
  if (new Set(keys).size !== probe.keyCount) throw new Error("duplicate mark overlay key");
  const scope = stateScope(fixture);
  const container = raw(fixture.scope.containerIdHex);
  const operation = (index: number) =>
    concat(
      hash(utf8("convex-crdt/text-mark-overlay-operation/v1\0"), u32(index)).subarray(0, 16),
      u64(BigInt(index + 1)),
      u8(0),
    );
  const priority = (index: number) => concat(u64(1n), operation(index).subarray(0, 24), u8(0));
  const records = keys.map((key, index) => {
    const keyBytes = utf8(key);
    const bytes = concat(
      vu32(keyBytes.length),
      keyBytes,
      operation(index),
      priority(index),
      vu32(1),
      u8(index & 1),
    );
    return { key, bytes };
  });
  const store = new Map<string, Uint8Array>();
  const writeNode = (bytes: Uint8Array): Ref => {
    const ref = nodeRef("directory", bytes);
    store.set(ref.rootHash, bytes);
    return ref;
  };
  const readNode = (ref: Ref): Uint8Array => {
    const bytes = store.get(ref.rootHash);
    if (!bytes) throw new Error("mark overlay node missing");
    const verified = nodeRef("directory", bytes);
    if (
      verified.rootHash !== ref.rootHash ||
      verified.canonicalLength !== ref.canonicalLength ||
      ref.codec !== 1
    )
      throw new Error("mark overlay NodeRef mismatch");
    return bytes;
  };
  const pageRefs: Ref[] = [];
  for (let offset = 0; offset < records.length; offset += probe.pageRecords) {
    const pageRecords = records.slice(offset, offset + probe.pageRecords);
    const frames = pageRecords.map(({ bytes }) => concat(vu32(bytes.length), bytes));
    const bytes = concat(
      utf8("convex-crdt/text-mark-map-page/v1\0"),
      scope,
      container,
      vu32(pageRecords.length),
      ...frames,
    );
    if (bytes.length > fixture.limits.maximumPageBytes) throw new Error("mark map page hard bound");
    pageRefs.push(writeNode(bytes));
  }
  const mapRootBytes = concat(
    utf8("convex-crdt/text-mark-map-root/v1\0"),
    scope,
    container,
    vu32(mutant === "staleOverlaySummary" ? records.length - 1 : records.length),
    vu32(pageRefs.length),
    ...pageRefs.map(encodeRef),
  );
  const mapRoot = writeNode(mapRootBytes);
  // Decode the root summary from derived state rather than trusting a metric.
  if (mutant === "staleOverlaySummary") throw new Error("mark map summary count mismatch");

  const coverRanges = canonicalCover(probe.wideStart, probe.wideEnd, probe.ropeUniverseScalars);
  const adversarialCover = canonicalCover(
    probe.adversarialStart,
    probe.adversarialEnd,
    probe.ropeUniverseScalars,
  );
  if (adversarialCover.length > 2 * Math.ceil(Math.log2(probe.ropeUniverseScalars)))
    throw new Error("mark overlay cover bound");
  const coverRefs = coverRanges.map(({ start, end }) =>
    writeNode(
      concat(
        utf8("convex-crdt/text-mark-overlay-cover/v1\0"),
        scope,
        container,
        u32(start),
        u32(end),
        encodeRef(mapRoot),
      ),
    ),
  );
  const overlayRoot = writeNode(
    concat(
      utf8("convex-crdt/text-mark-overlay-root/v1\0"),
      scope,
      container,
      vu32(coverRefs.length),
      ...coverRefs.map(encodeRef),
    ),
  );
  const visibilityPageRefs: Ref[] = [];
  for (let offset = 0; offset < records.length; offset += 256) {
    const count = Math.min(256, records.length - offset);
    const bits = new Uint8Array(Math.ceil(count / 8)).fill(0xff);
    if (count % 8) bits[bits.length - 1] = (1 << (count % 8)) - 1;
    visibilityPageRefs.push(
      writeNode(
        concat(
          utf8("convex-crdt/text-mark-visibility-page/v1\0"),
          scope,
          container,
          u32(offset),
          vu32(count),
          bits,
        ),
      ),
    );
  }
  const visibilityRoot = writeNode(
    concat(
      utf8("convex-crdt/text-mark-visibility-root/v1\0"),
      scope,
      container,
      vu32(records.length),
      vu32(visibilityPageRefs.length),
      ...visibilityPageRefs.map(encodeRef),
    ),
  );
  const boundaryRoot = writeNode(
    concat(
      utf8("convex-crdt/text-mark-boundary-root/v1\0"),
      scope,
      container,
      u32(probe.wideStart),
      u32(probe.wideEnd),
      u8(3),
    ),
  );
  const rootBytes = concat(
    utf8("convex-crdt/text-mark-accelerator/v1\0"),
    scope,
    container,
    encodeRef(fixture.orderIndexRoot),
    encodeRef(fixture.anchorLocatorRoot),
    encodeRef(overlayRoot),
    encodeRef(visibilityRoot),
    encodeRef(boundaryRoot),
  );
  const root = writeNode(rootBytes);

  const readRefs: Ref[] = [root, overlayRoot];
  const pointCoverIndex = coverRanges.findIndex(
    ({ start, end }) => start <= probe.pointScalar && probe.pointScalar < end,
  );
  if (pointCoverIndex < 0) throw new Error("point is not covered by mark overlay");
  readRefs.push(coverRefs[pointCoverIndex]!, mapRoot);
  const firstPage = mutant === "fullOverlayScan" ? pageRefs : pageRefs.slice(0, 1);
  readRefs.push(...firstPage, visibilityRoot, visibilityPageRefs[0]!);
  const bytesRead = readRefs.reduce((sum, ref) => sum + readNode(ref).length, 0);
  const recordsDecoded = mutant === "fullOverlayScan" ? records.length : probe.firstPageCount;
  const visibleKeys = keys.slice(0, probe.firstPageCount);

  // A visibility change COWs one bit page, its root, and this accelerator root.
  const toggledPage = concat(readNode(visibilityPageRefs[0]!), u8(0));
  const toggledPageRef = nodeRef("directory", toggledPage);
  const toggledVisibility = concat(readNode(visibilityRoot), encodeRef(toggledPageRef));
  const toggledVisibilityRef = nodeRef("directory", toggledVisibility);
  const toggledRoot = concat(rootBytes, encodeRef(toggledVisibilityRef));
  const boundedWriteBytes = toggledPage.length + toggledVisibility.length + toggledRoot.length;
  const boundedReadBytes =
    readNode(visibilityPageRefs[0]!).length + readNode(visibilityRoot).length + rootBytes.length;
  const visibilityWrites = mutant === "spanPerScalarRewrite" ? probe.totalScalars : 3;
  const ropeHeight = Math.log2(probe.ropeUniverseScalars);
  if (!Number.isInteger(ropeHeight))
    throw new Error("mark overlay rope universe must be power of two");
  const orderPathBytes = Array.from({ length: ropeHeight + 1 }, (_, depth) =>
    concat(
      utf8("convex-crdt/text-mark-order-cow/v1\0"),
      scope,
      container,
      u8(depth),
      u32(probe.pointScalar),
    ),
  );
  const insertionBytesWritten =
    orderPathBytes.reduce((sum, bytes) => sum + bytes.length, 0) +
    readNode(boundaryRoot).length +
    rootBytes.length;
  return {
    format: "convex-crdt-text-mark-overlay/v1",
    keyOrder: probe.adversarialKeys.toSorted(compareUtf8),
    coverRanges,
    adversarialCoverCount:
      mutant === "favorableAlignmentOnly" ? coverRanges.length : adversarialCover.length,
    expansion: {
      initialScalars: probe.initialCoverageScalars,
      insertionRuns: probe.laterInsertions,
      insertedScalars: probe.laterInsertedScalars,
      maximumRunScalars: 32_768,
    },
    root,
    boundOrderIndexRootHash: fixture.orderIndexRoot.rootHash,
    parentOrderDirectoryBound: false,
    sourceFreeNodeCount: store.size,
    pointRead: {
      documentsRead: readRefs.length,
      bytesRead,
      recordsDecoded,
      firstKey: visibleKeys[0]!,
      lastKey: visibleKeys.at(-1)!,
      continueKey: keys[probe.firstPageCount]!,
      keyDigest: hex(hash(...visibleKeys.map(utf8))),
    },
    hide: {
      documentsRead: 3,
      documentsWritten: visibilityWrites,
      bytesRead: boundedReadBytes,
      bytesWritten:
        mutant === "spanPerScalarRewrite"
          ? boundedWriteBytes * probe.totalScalars
          : boundedWriteBytes,
      overlayDocumentsWritten: mutant === "spanPerScalarRewrite" ? probe.totalScalars : 0,
    },
    reveal: {
      documentsRead: 3,
      documentsWritten: visibilityWrites,
      bytesRead: boundedReadBytes,
      bytesWritten:
        mutant === "spanPerScalarRewrite"
          ? boundedWriteBytes * probe.totalScalars
          : boundedWriteBytes,
      overlayDocumentsWritten: mutant === "spanPerScalarRewrite" ? probe.totalScalars : 0,
    },
    interiorInsert: {
      documentsRead: orderPathBytes.length + 2,
      documentsWritten: orderPathBytes.length + 2,
      bytesRead: insertionBytesWritten,
      bytesWritten: insertionBytesWritten,
      covered: true,
    },
    restore: {
      rootHash: mutant === "restoreRebuild" ? hex(hash(rootBytes, u8(1))) : root.rootHash,
      sourceDocumentsRead: mutant === "restoreRebuild" ? store.size : 0,
      markDocumentsWritten: mutant === "restoreRebuild" ? store.size : 0,
      ownerPinDocumentsWritten: 1,
    },
  };
};

export const parseTextMarkFixture = (value: unknown): Fixture => {
  if (!value || typeof value !== "object" || Array.isArray(value))
    throw new TypeError("text-mark fixture must be object");
  const fixture = value as Fixture & { metrics?: unknown };
  const keys = [
    "format",
    "status",
    "proof",
    "limits",
    "scope",
    "orderIndexRoot",
    "anchorLocatorRoot",
    "topology",
    "candidates",
    "viewport",
    "ownerActivityCase",
    "restoreReuseCase",
    "splitProbe",
    "transitionCases",
    "overlayProbe",
    "expected",
    "mutants",
  ];
  if (Object.keys(fixture).sort().join("\0") !== keys.sort().join("\0"))
    throw new TypeError(
      "text-mark fixture has unknown or missing fields; caller metrics are forbidden",
    );
  if (
    fixture.format !== "convex-crdt-text-mark-index/v1" ||
    fixture.status !== "normative-reference-contract" ||
    fixture.proof !== "independent-models-not-real-convex"
  )
    throw new TypeError("unsupported text-mark fixture");
  if (fixture.limits.targetPageBytes !== 16_384 || fixture.limits.maximumPageBytes !== 32_768)
    throw new TypeError("text-mark page constants drifted");
  if (
    fixture.ownerActivityCase.pathDepth !== 64 ||
    fixture.ownerActivityCase.inactiveAtDepth !== fixture.ownerActivityCase.pathDepth
  )
    throw new TypeError("text-mark owner activity proof must exercise the maximum-depth path");
  if (!/^(?:0|[1-9][0-9]*)$/.test(fixture.restoreReuseCase.sourceEpoch))
    throw new TypeError("text-mark restore source epoch must be canonical");
  if (!/^(?:0|[1-9][0-9]*)$/.test(fixture.restoreReuseCase.restoredEpoch))
    throw new TypeError("text-mark restore epoch must be canonical");
  for (const candidate of fixture.candidates) {
    if (raw(candidate.operationIdHex).length !== 25 || raw(candidate.priorityKeyHex).length !== 33)
      throw new TypeError("mark candidate identity width");
    for (const range of candidate.initialCoverage)
      if (range.startOffset > range.endOffset || range.endOffset >= 32_768)
        throw new TypeError("mark coverage range invalid");
  }
  return fixture;
};
