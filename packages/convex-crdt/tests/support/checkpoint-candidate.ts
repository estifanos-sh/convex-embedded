import { createHash } from "node:crypto";

const FIXTURE_FORMAT = "convex-crdt-checkpoint-candidate/v1";
const CONTEXT_ROOT = /^cc1_[0-9a-f]{64}$/u;
const ACTOR_ID = /^[0-9a-f]{32}$/u;
const CANONICAL_U64 = /^(0|[1-9][0-9]*)$/u;
const MAX_U64 = 18_446_744_073_709_551_615n;

export type ContextEntryRun = {
  startActorId: string;
  count: number;
  throughCounter: string;
  terminalHeight: string;
};

export type ContextFixture = {
  name: string;
  lineage: string;
  epoch: string;
  entryRuns: ContextEntryRun[];
  expectedRoot: string;
};

export type SparseScaleFixture = {
  lineage: string;
  epoch: string;
  startActorId: string;
  actorCount: number;
  throughCounter: string;
  terminalHeight: string;
  advanceActorOffset: number;
  advanceThroughCounter: string;
  advanceTerminalHeight: string;
  expectedInitialRoot: string;
  expectedAdvancedRoot: string;
  emptyHashes: string[];
  expectedAdvance: { nodeReads: number; hashes: number; allocations: number };
};

export type HeightDerivationFixture = {
  name: string;
  context: string;
  expected:
    | { status: "derived"; causalHeight: string }
    | { status: "rejected"; code: "limitExceeded"; writes: 0 };
};

export type LineageDefinition = {
  label: string;
  kind: "final";
  table: string;
  hostedRowId: string;
  field: string;
};

export type CheckpointCandidateFixture = {
  format: typeof FIXTURE_FORMAT;
  name: string;
  limits: {
    implicitCoveragePerOperation: number;
    coveragePerGroup: number;
    coveragePerPush: number;
  };
  artifacts: { path: string; sha256: string }[];
  lineages: LineageDefinition[];
  contexts: ContextFixture[];
  sparseScale: SparseScaleFixture;
  heightDerivation: HeightDerivationFixture[];
  normalization: {
    fixture: string;
    sourceSentinel: string;
    coverageDelivery: string[];
    expectedCoverage: { set: string[][]; map: string[][] };
    stableTokens: {
      id: string;
      kind: "sequence" | "text" | "tree";
      token: string;
      expected: Record<string, boolean>;
    }[];
  };
};

type ContextEntry = {
  actor: Uint8Array;
  actorId: string;
  counter: bigint;
  height: bigint;
};

function exactObject(
  value: unknown,
  path: string,
  required: readonly string[],
): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new Error(`${path} must be an object`);
  }
  const record = value as Record<string, unknown>;
  const actual = Object.keys(record).sort();
  const expected = [...required].sort();
  if (actual.length !== expected.length || actual.some((key, index) => key !== expected[index])) {
    throw new Error(`${path} has unknown or missing fields`);
  }
  return record;
}

function array(value: unknown, path: string): unknown[] {
  if (!Array.isArray(value)) throw new Error(`${path} must be an array`);
  return value;
}

function string(value: unknown, path: string): string {
  if (typeof value !== "string" || value.length === 0) throw new Error(`${path} must be a string`);
  return value;
}

function integer(value: unknown, path: string): number {
  if (!Number.isSafeInteger(value) || (value as number) < 0) {
    throw new Error(`${path} must be a nonnegative safe integer`);
  }
  return value as number;
}

function canonicalU64(value: unknown, path: string): string {
  const decoded = string(value, path);
  if (!CANONICAL_U64.test(decoded) || BigInt(decoded) > MAX_U64) {
    throw new Error(`${path} must be a canonical u64`);
  }
  return decoded;
}

function actorId(value: unknown, path: string): string {
  const decoded = string(value, path);
  if (!ACTOR_ID.test(decoded) || /^0{32}$/u.test(decoded)) {
    throw new Error(`${path} must be a nonzero lowercase actor id`);
  }
  return decoded;
}

function contextRoot(value: unknown, path: string): string {
  const decoded = string(value, path);
  if (!CONTEXT_ROOT.test(decoded)) throw new Error(`${path} must be a context root`);
  return decoded;
}

function oneOf<const T extends string>(value: unknown, path: string, choices: readonly T[]): T {
  const decoded = string(value, path);
  if (!(choices as readonly string[]).includes(decoded)) {
    throw new Error(`${path} has an unsupported value`);
  }
  return decoded as T;
}

function compareUtf8(left: string, right: string): number {
  return Buffer.from(left).compare(Buffer.from(right));
}

function assertCanonicalNames(values: readonly string[], path: string): void {
  for (let index = 1; index < values.length; index += 1) {
    if (compareUtf8(values[index - 1]!, values[index]!) >= 0) {
      throw new Error(`${path} must be sorted and unique`);
    }
  }
}

function decodeRun(value: unknown, path: string): ContextEntryRun {
  const record = exactObject(value, path, [
    "startActorId",
    "count",
    "throughCounter",
    "terminalHeight",
  ]);
  const count = integer(record.count, `${path}.count`);
  if (count === 0 || count > 8192) throw new Error(`${path}.count is outside the fixture bound`);
  const start = actorId(record.startActorId, `${path}.startActorId`);
  if (BigInt(`0x${start}`) + BigInt(count - 1) > (1n << 128n) - 1n) {
    throw new Error(`${path} actor range overflows`);
  }
  return {
    startActorId: start,
    count,
    throughCounter: canonicalU64(record.throughCounter, `${path}.throughCounter`),
    terminalHeight: canonicalU64(record.terminalHeight, `${path}.terminalHeight`),
  };
}

function decodeContext(value: unknown, path: string): ContextFixture {
  const record = exactObject(value, path, [
    "name",
    "lineage",
    "epoch",
    "entryRuns",
    "expectedRoot",
  ]);
  return {
    name: string(record.name, `${path}.name`),
    lineage: string(record.lineage, `${path}.lineage`),
    epoch: canonicalU64(record.epoch, `${path}.epoch`),
    entryRuns: array(record.entryRuns, `${path}.entryRuns`).map((run, index) =>
      decodeRun(run, `${path}.entryRuns[${index}]`),
    ),
    expectedRoot: contextRoot(record.expectedRoot, `${path}.expectedRoot`),
  };
}

export function decodeCheckpointCandidateFixture(input: unknown): CheckpointCandidateFixture {
  const root = exactObject(input, "$", [
    "format",
    "name",
    "limits",
    "artifacts",
    "lineages",
    "contexts",
    "sparseScale",
    "heightDerivation",
    "normalization",
  ]);
  if (root.format !== FIXTURE_FORMAT) throw new Error("$.format is unsupported");
  const limits = exactObject(root.limits, "$.limits", [
    "implicitCoveragePerOperation",
    "coveragePerGroup",
    "coveragePerPush",
  ]);
  const artifacts = array(root.artifacts, "$.artifacts").map((value, index) => {
    const path = `$.artifacts[${index}]`;
    const record = exactObject(value, path, ["path", "sha256"]);
    const sha256 = string(record.sha256, `${path}.sha256`);
    if (!/^[0-9a-f]{64}$/u.test(sha256))
      throw new Error(`${path}.sha256 must be lowercase SHA-256`);
    return { path: string(record.path, `${path}.path`), sha256 };
  });
  assertCanonicalNames(
    artifacts.map(({ path }) => path),
    "$.artifacts",
  );
  const lineages = array(root.lineages, "$.lineages").map((value, index) => {
    const path = `$.lineages[${index}]`;
    const record = exactObject(value, path, ["label", "kind", "table", "hostedRowId", "field"]);
    if (record.kind !== "final") throw new Error(`${path}.kind is unsupported`);
    return {
      label: string(record.label, `${path}.label`),
      kind: "final" as const,
      table: string(record.table, `${path}.table`),
      hostedRowId: string(record.hostedRowId, `${path}.hostedRowId`),
      field: string(record.field, `${path}.field`),
    };
  });
  assertCanonicalNames(
    lineages.map(({ label }) => label),
    "$.lineages",
  );
  const contexts = array(root.contexts, "$.contexts").map((value, index) =>
    decodeContext(value, `$.contexts[${index}]`),
  );
  assertCanonicalNames(
    contexts.map(({ name }) => name),
    "$.contexts",
  );
  const scaleRecord = exactObject(root.sparseScale, "$.sparseScale", [
    "lineage",
    "epoch",
    "startActorId",
    "actorCount",
    "throughCounter",
    "terminalHeight",
    "advanceActorOffset",
    "advanceThroughCounter",
    "advanceTerminalHeight",
    "expectedInitialRoot",
    "expectedAdvancedRoot",
    "emptyHashes",
    "expectedAdvance",
  ]);
  const expectedAdvance = exactObject(
    scaleRecord.expectedAdvance,
    "$.sparseScale.expectedAdvance",
    ["nodeReads", "hashes", "allocations"],
  );
  const sparseScale: SparseScaleFixture = {
    lineage: string(scaleRecord.lineage, "$.sparseScale.lineage"),
    epoch: canonicalU64(scaleRecord.epoch, "$.sparseScale.epoch"),
    startActorId: actorId(scaleRecord.startActorId, "$.sparseScale.startActorId"),
    actorCount: integer(scaleRecord.actorCount, "$.sparseScale.actorCount"),
    throughCounter: canonicalU64(scaleRecord.throughCounter, "$.sparseScale.throughCounter"),
    terminalHeight: canonicalU64(scaleRecord.terminalHeight, "$.sparseScale.terminalHeight"),
    advanceActorOffset: integer(scaleRecord.advanceActorOffset, "$.sparseScale.advanceActorOffset"),
    advanceThroughCounter: canonicalU64(
      scaleRecord.advanceThroughCounter,
      "$.sparseScale.advanceThroughCounter",
    ),
    advanceTerminalHeight: canonicalU64(
      scaleRecord.advanceTerminalHeight,
      "$.sparseScale.advanceTerminalHeight",
    ),
    expectedInitialRoot: contextRoot(
      scaleRecord.expectedInitialRoot,
      "$.sparseScale.expectedInitialRoot",
    ),
    expectedAdvancedRoot: contextRoot(
      scaleRecord.expectedAdvancedRoot,
      "$.sparseScale.expectedAdvancedRoot",
    ),
    emptyHashes: array(scaleRecord.emptyHashes, "$.sparseScale.emptyHashes").map((value, depth) => {
      const decoded = string(value, `$.sparseScale.emptyHashes[${depth}]`);
      if (!/^[0-9a-f]{64}$/u.test(decoded)) throw new Error("empty hash must be lowercase SHA-256");
      return decoded;
    }),
    expectedAdvance: {
      nodeReads: integer(expectedAdvance.nodeReads, "$.sparseScale.expectedAdvance.nodeReads"),
      hashes: integer(expectedAdvance.hashes, "$.sparseScale.expectedAdvance.hashes"),
      allocations: integer(
        expectedAdvance.allocations,
        "$.sparseScale.expectedAdvance.allocations",
      ),
    },
  };
  if (
    sparseScale.actorCount < 4096 ||
    sparseScale.actorCount > 8192 ||
    sparseScale.advanceActorOffset >= sparseScale.actorCount ||
    sparseScale.emptyHashes.length !== 129 ||
    BigInt(`0x${sparseScale.startActorId}`) + BigInt(sparseScale.actorCount - 1) > (1n << 128n) - 1n
  ) {
    throw new Error("$.sparseScale does not prove the bounded thousands-of-actors case");
  }
  const heightDerivation = array(root.heightDerivation, "$.heightDerivation").map(
    (value, index): HeightDerivationFixture => {
      const path = `$.heightDerivation[${index}]`;
      const record = exactObject(value, path, ["name", "context", "expected"]);
      if (
        typeof record.expected === "object" &&
        record.expected !== null &&
        !Array.isArray(record.expected) &&
        (record.expected as Record<string, unknown>).status === "derived"
      ) {
        const expected = exactObject(record.expected, `${path}.expected`, [
          "status",
          "causalHeight",
        ]);
        return {
          name: string(record.name, `${path}.name`),
          context: string(record.context, `${path}.context`),
          expected: {
            status: "derived",
            causalHeight: canonicalU64(expected.causalHeight, `${path}.expected.causalHeight`),
          },
        };
      }
      const expected = exactObject(record.expected, `${path}.expected`, [
        "status",
        "code",
        "writes",
      ]);
      if (
        expected.status !== "rejected" ||
        expected.code !== "limitExceeded" ||
        expected.writes !== 0
      )
        throw new Error(`${path}.expected has an unsupported height disposition`);
      return {
        name: string(record.name, `${path}.name`),
        context: string(record.context, `${path}.context`),
        expected: { status: "rejected", code: "limitExceeded", writes: 0 },
      };
    },
  );
  assertCanonicalNames(
    heightDerivation.map(({ name }) => name),
    "$.heightDerivation",
  );
  const normalizationRecord = exactObject(root.normalization, "$.normalization", [
    "fixture",
    "sourceSentinel",
    "coverageDelivery",
    "expectedCoverage",
    "stableTokens",
  ]);
  const expectedCoverageRecord = exactObject(
    normalizationRecord.expectedCoverage,
    "$.normalization.expectedCoverage",
    ["set", "map"],
  );
  const decodeCoverageLists = (value: unknown, path: string): string[][] =>
    array(value, path).map((coverageList, index) =>
      array(coverageList, `${path}[${index}]`).map((id, idIndex) =>
        string(id, `${path}[${index}][${idIndex}]`),
      ),
    );
  const stableTokens = array(normalizationRecord.stableTokens, "$.normalization.stableTokens").map(
    (value, index) => {
      const path = `$.normalization.stableTokens[${index}]`;
      const record = exactObject(value, path, ["id", "kind", "token", "expected"]);
      const kind = oneOf(record.kind, `${path}.kind`, ["sequence", "text", "tree"] as const);
      const expectedRecord = exactObject(
        record.expected,
        `${path}.expected`,
        kind === "text" ? ["available", "retracted"] : ["available", "active"],
      );
      if (Object.values(expectedRecord).some((entry) => typeof entry !== "boolean")) {
        throw new Error(`${path}.expected fields must be boolean`);
      }
      return {
        id: string(record.id, `${path}.id`),
        kind,
        token: string(record.token, `${path}.token`),
        expected: expectedRecord as Record<string, boolean>,
      };
    },
  );

  const fixture: CheckpointCandidateFixture = {
    format: FIXTURE_FORMAT,
    name: string(root.name, "$.name"),
    limits: {
      implicitCoveragePerOperation: integer(
        limits.implicitCoveragePerOperation,
        "$.limits.implicitCoveragePerOperation",
      ),
      coveragePerGroup: integer(limits.coveragePerGroup, "$.limits.coveragePerGroup"),
      coveragePerPush: integer(limits.coveragePerPush, "$.limits.coveragePerPush"),
    },
    contexts,
    sparseScale,
    heightDerivation,
    artifacts,
    lineages,
    normalization: {
      fixture: string(normalizationRecord.fixture, "$.normalization.fixture"),
      sourceSentinel: string(normalizationRecord.sourceSentinel, "$.normalization.sourceSentinel"),
      coverageDelivery: array(
        normalizationRecord.coverageDelivery,
        "$.normalization.coverageDelivery",
      ).map((id, index) => string(id, `$.normalization.coverageDelivery[${index}]`)),
      expectedCoverage: {
        set: decodeCoverageLists(
          expectedCoverageRecord.set,
          "$.normalization.expectedCoverage.set",
        ),
        map: decodeCoverageLists(
          expectedCoverageRecord.map,
          "$.normalization.expectedCoverage.map",
        ),
      },
      stableTokens,
    },
  };
  if (
    fixture.limits.implicitCoveragePerOperation !== 4096 ||
    fixture.limits.coveragePerGroup !== 8192 ||
    fixture.limits.coveragePerPush !== 16384
  ) {
    throw new Error("$.limits does not match the candidate limits");
  }
  if (contexts.some((context) => !lineages.some(({ label }) => label === context.lineage))) {
    throw new Error("$.contexts names an unknown lineage");
  }
  if (!lineages.some(({ label }) => label === sparseScale.lineage)) {
    throw new Error("$.sparseScale names an unknown lineage");
  }
  if (heightDerivation.some((item) => !contexts.some(({ name }) => name === item.context))) {
    throw new Error("$.heightDerivation names an unknown context");
  }
  return fixture;
}

function bytes(hex: string): Uint8Array {
  return Uint8Array.from(Buffer.from(hex, "hex"));
}

function hash(...parts: Uint8Array[]): Uint8Array {
  const digest = createHash("sha256");
  for (const part of parts) digest.update(part);
  return digest.digest();
}

function u64(value: bigint): Uint8Array {
  const output = new Uint8Array(8);
  new DataView(output.buffer).setBigUint64(0, value, false);
  return output;
}

function u32(value: number): Uint8Array {
  const output = new Uint8Array(4);
  new DataView(output.buffer).setUint32(0, value, false);
  return output;
}

function expandEntries(context: ContextFixture): ContextEntry[] {
  const entries: ContextEntry[] = [];
  for (const run of context.entryRuns) {
    const start = BigInt(`0x${run.startActorId}`);
    for (let offset = 0; offset < run.count; offset += 1) {
      const actor = (start + BigInt(offset)).toString(16).padStart(32, "0");
      entries.push({
        actor: bytes(actor),
        actorId: actor,
        counter: BigInt(run.throughCounter),
        height: BigInt(run.terminalHeight),
      });
    }
  }
  entries.sort((left, right) => Buffer.from(left.actor).compare(Buffer.from(right.actor)));
  for (let index = 1; index < entries.length; index += 1) {
    if (entries[index - 1]!.actorId === entries[index]!.actorId) {
      throw new Error(`${context.name} has overlapping actor ranges`);
    }
  }
  return entries;
}

function bit(actor: Uint8Array, depth: number): number {
  return (actor[Math.floor(depth / 8)]! >> (7 - (depth % 8))) & 1;
}

const EMPTY_HASHES = Array.from({ length: 129 }, (_, depth) => hash(Uint8Array.of(2, depth)));

function emptyHash(depth: number): Uint8Array {
  return EMPTY_HASHES[depth]!;
}

type TrieMetrics = { nodeReads: number; hashes: number; allocations: number };

function trieHash(
  entries: readonly ContextEntry[],
  depth: number,
  start = 0,
  end = entries.length,
  metrics?: TrieMetrics,
): { hash: Uint8Array; max: bigint } {
  if (start === end) return { hash: emptyHash(depth), max: 0n };
  if (depth === 128) {
    if (end - start !== 1) throw new Error("duplicate actor leaf");
    const entry = entries[start]!;
    if (metrics) {
      metrics.nodeReads += 1;
      metrics.hashes += 1;
      metrics.allocations += 1;
    }
    return {
      hash: hash(Uint8Array.of(0), entry.actor, u64(entry.counter), u64(entry.height)),
      max: entry.height,
    };
  }
  let split = start;
  while (split < end && bit(entries[split]!.actor, depth) === 0) split += 1;
  const left = trieHash(entries, depth + 1, start, split, metrics);
  const right = trieHash(entries, depth + 1, split, end, metrics);
  const max = left.max > right.max ? left.max : right.max;
  if (metrics) {
    metrics.hashes += 1;
    metrics.allocations += 1;
  }
  return {
    hash: hash(Uint8Array.of(1, depth), left.hash, right.hash, u64(max)),
    max,
  };
}

function contextDigest(
  lineage: LineageDefinition,
  epoch: bigint,
  clock: { hash: Uint8Array; max: bigint },
): string {
  const root = hash(
    Uint8Array.of(3),
    new TextEncoder().encode("convex-crdt-context/v1"),
    fieldLineageKey(lineage),
    u64(epoch),
    clock.hash,
    u64(clock.max),
  );
  return `cc1_${Buffer.from(root).toString("hex")}`;
}

function fieldLineageKey(lineage: LineageDefinition): Uint8Array {
  const parts = [lineage.table, lineage.hostedRowId, lineage.field].map((value) => {
    const encoded = new TextEncoder().encode(value);
    return new Uint8Array([...u32(encoded.length), ...encoded]);
  });
  const body = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let cursor = 0;
  for (const part of parts) {
    body.set(part, cursor);
    cursor += part.length;
  }
  return hash(
    new TextEncoder().encode("convex-crdt/field-lineage-key/v1\0"),
    Uint8Array.of(0),
    u32(body.length),
    body,
  );
}

export function computeContextRoot(
  context: ContextFixture,
  lineages: readonly LineageDefinition[],
): string {
  const clock = trieHash(expandEntries(context), 0);
  const lineage = lineages.find(({ label }) => label === context.lineage);
  if (!lineage) throw new Error("context lineage is not registered");
  return contextDigest(lineage, BigInt(context.epoch), clock);
}

export function canonicalEmptyHashes(): string[] {
  return EMPTY_HASHES.map((value) => Buffer.from(value).toString("hex"));
}

type SparseNode = { hash: Uint8Array; max: bigint };

function actorPath(actor: Uint8Array): string {
  let result = "";
  for (let depth = 0; depth < 128; depth += 1) result += String(bit(actor, depth));
  return result;
}

function materializeTrie(
  entries: readonly ContextEntry[],
  start: number,
  end: number,
  depth: number,
  path: string,
  nodes: Map<string, SparseNode>,
): SparseNode {
  if (start === end) return { hash: emptyHash(depth), max: 0n };
  if (depth === 128) {
    const entry = entries[start]!;
    const node = {
      hash: hash(Uint8Array.of(0), entry.actor, u64(entry.counter), u64(entry.height)),
      max: entry.height,
    };
    nodes.set(path, node);
    return node;
  }
  let split = start;
  while (split < end && bit(entries[split]!.actor, depth) === 0) split += 1;
  const left = materializeTrie(entries, start, split, depth + 1, `${path}0`, nodes);
  const right = materializeTrie(entries, split, end, depth + 1, `${path}1`, nodes);
  const max = left.max > right.max ? left.max : right.max;
  const node = {
    hash: hash(Uint8Array.of(1, depth), left.hash, right.hash, u64(max)),
    max,
  };
  nodes.set(path, node);
  return node;
}

export function measureSparseAdvance(
  scale: SparseScaleFixture,
  lineages: readonly LineageDefinition[],
  mode: "incremental" | "fullRebuild" = "incremental",
): {
  initialRoot: string;
  advancedRoot: string;
  metrics: TrieMetrics;
} {
  const context: ContextFixture = {
    name: "scale",
    lineage: scale.lineage,
    epoch: scale.epoch,
    entryRuns: [
      {
        startActorId: scale.startActorId,
        count: scale.actorCount,
        throughCounter: scale.throughCounter,
        terminalHeight: scale.terminalHeight,
      },
    ],
    expectedRoot: scale.expectedInitialRoot,
  };
  const entries = expandEntries(context);
  const lineage = lineages.find(({ label }) => label === scale.lineage);
  if (!lineage) throw new Error("scale lineage is not registered");
  const nodes = new Map<string, SparseNode>();
  const initialClock = materializeTrie(entries, 0, entries.length, 0, "", nodes);
  const initialRoot = contextDigest(lineage, BigInt(scale.epoch), initialClock);
  const target = entries[scale.advanceActorOffset]!;
  target.counter = BigInt(scale.advanceThroughCounter);
  target.height = BigInt(scale.advanceTerminalHeight);
  const metrics: TrieMetrics = { nodeReads: 0, hashes: 0, allocations: 0 };
  let advancedClock: SparseNode;
  if (mode === "fullRebuild") {
    advancedClock = trieHash(entries, 0, 0, entries.length, metrics);
  } else {
    const path = actorPath(target.actor);
    metrics.nodeReads += 1;
    if (!nodes.has(path)) throw new Error("scale target leaf is missing");
    advancedClock = {
      hash: hash(Uint8Array.of(0), target.actor, u64(target.counter), u64(target.height)),
      max: target.height,
    };
    metrics.hashes += 1;
    metrics.allocations += 1;
    for (let depth = 127; depth >= 0; depth -= 1) {
      const parent = path.slice(0, depth);
      const targetBit = path[depth]!;
      const siblingPath = `${parent}${targetBit === "0" ? "1" : "0"}`;
      metrics.nodeReads += 1;
      const sibling = nodes.get(siblingPath) ?? { hash: emptyHash(depth + 1), max: 0n };
      const left = targetBit === "0" ? advancedClock : sibling;
      const right = targetBit === "0" ? sibling : advancedClock;
      const max = left.max > right.max ? left.max : right.max;
      advancedClock = {
        hash: hash(Uint8Array.of(1, depth), left.hash, right.hash, u64(max)),
        max,
      };
      metrics.hashes += 1;
      metrics.allocations += 1;
    }
  }
  return {
    initialRoot,
    advancedRoot: contextDigest(lineage, BigInt(scale.epoch), advancedClock),
    metrics,
  };
}

export function deriveCausalHeight(
  context: ContextFixture,
):
  | { status: "derived"; causalHeight: string }
  | { status: "rejected"; code: "limitExceeded"; writes: 0 } {
  const maximum = expandEntries(context).reduce(
    (value, entry) => (entry.height > value ? entry.height : value),
    0n,
  );
  if (maximum === MAX_U64) return { status: "rejected", code: "limitExceeded", writes: 0 };
  return { status: "derived", causalHeight: (maximum + 1n).toString() };
}
