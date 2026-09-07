import { writeFileSync } from "node:fs";

const vu32 = (value) => {
  const bytes = [];
  do {
    const payload = value & 0x7f;
    value = Math.floor(value / 128);
    bytes.push(payload | (value === 0 ? 0 : 0x80));
  } while (value !== 0);
  return bytes;
};

const fixed = (width, counter, actor = 1) => {
  const bytes = Buffer.alloc(width);
  bytes.writeUInt32BE(actor, 12);
  bytes.writeBigUInt64BE(BigInt(counter), 16);
  return [...bytes];
};

const group = (body, operationCount, index) => {
  const bytes = Buffer.alloc(75 + body.length);
  bytes.write("CGRP", 0);
  bytes[4] = 1;
  bytes.writeUInt32BE(bytes.length, 5);
  bytes.writeUInt32BE(index + 1, 21);
  bytes.fill(0x42, 41, 73);
  bytes.writeUInt16BE(operationCount, 73);
  Buffer.from(body).copy(bytes, 75);
  return bytes.toString("hex");
};

const finalLineage = (hostedRowId = "row-1") => ({
  kind: "final",
  table: "notes",
  hostedRowId,
  field: "body",
});
const provisionalLineage = (index) => ({
  kind: "provisional",
  digestHex: index.toString(16).padStart(64, "0"),
});
const member = (fullHex, fieldLineage = finalLineage()) => ({ fieldLineage, fullHex });
const create = (index) => group([0, 0], 1, index);
const nullOperations = (count, index) =>
  group(Array.from({ length: count }, () => [1, 0, 0]).flat(), count, index);
const nodeGroup = (nodes, index) =>
  group([1, 0, 8, ...vu32(nodes - 1), ...Array(nodes - 1).fill(0)], 1, index);
const referenceGroup = (count, index) => {
  const body = [];
  let remaining = count;
  let counter = 1;
  let operations = 0;
  while (remaining !== 0) {
    const inOperation = Math.min(remaining, 4096);
    body.push(11, 0, ...vu32(inOperation));
    for (let offset = 0; offset < inOperation; offset += 1) {
      body.push(...fixed(27, counter, 7));
      counter += 1;
    }
    remaining -= inOperation;
    operations += 1;
  }
  return group(body, operations, index);
};
const textGroup = (scalars, index) =>
  group([10, 0, 0, ...vu32(scalars), ...Array(scalars).fill(0x61)], 1, index);
const containerGroup = (references, index, actor = 11) => {
  const body = [1, 0, 8, ...vu32(references)];
  for (let counter = 1; counter <= references; counter += 1) {
    body.push(7, ...fixed(25, counter, actor));
  }
  return group(body, 1, index);
};
const bytesOperation = (length) => [1, 0, 6, ...vu32(length), ...Array(length).fill(0)];
const rawSizedGroup = (totalBytes, index) => {
  const first = 196_604;
  for (let second = 0; second <= 65_484; second += 1) {
    const bodyLength = 3 + vu32(first).length + first + 3 + vu32(second).length + second;
    if (75 + bodyLength === totalBytes) {
      return group([...bytesOperation(first), ...bytesOperation(second)], 2, index);
    }
  }
  throw new Error(`cannot construct ${totalBytes}-byte group`);
};

const exactRaw = [262_144, 262_144, 262_144, 262_067].map((size, index) =>
  member(rawSizedGroup(size, index)),
);
exactRaw.push(member(create(4)));
const rawOneOver = exactRaw.map((item) => ({ ...item }));
rawOneOver[3] = member(rawSizedGroup(262_068, 3));

const deepBody = [1, 0];
for (let depth = 0; depth < 16; depth += 1) deepBody.push(8, 1);
deepBody.push(7, ...fixed(25, 0, 2));
const deep = member(group(deepBody, 1, 700));

const cases = [
  {
    name: "raw push bytes at boundary from complete groups",
    members: exactRaw,
    expected: { status: "valid" },
  },
  {
    name: "raw push bytes one over wins from complete groups",
    members: rawOneOver,
    expected: { status: "rejected", code: "limitExceeded", meter: "rawPushCrdtBytes" },
  },
  {
    name: "groups at boundary from complete groups",
    members: Array.from({ length: 256 }, (_, index) => member(nullOperations(1, 20 + index))),
    expected: { status: "valid" },
  },
  {
    name: "groups one over from complete groups",
    members: Array.from({ length: 257 }, (_, index) => member(nullOperations(1, 300 + index))),
    expected: { status: "rejected", code: "limitExceeded", meter: "groupsPerPush" },
  },
  {
    name: "operations at boundary from decoded bodies",
    members: Array.from({ length: 4 }, (_, index) => member(nullOperations(256, 600 + index))),
    expected: { status: "valid" },
  },
  {
    name: "operations one over from decoded bodies",
    members: [
      ...Array.from({ length: 4 }, (_, index) => member(nullOperations(256, 610 + index))),
      member(nullOperations(1, 614)),
    ],
    expected: { status: "rejected", code: "limitExceeded", meter: "operationsPerPush" },
  },
  {
    name: "distinct fields at boundary from member lineages",
    members: Array.from({ length: 64 }, (_, index) =>
      member(nullOperations(1, 800 + index), finalLineage(`row-${index}`)),
    ),
    expected: { status: "valid" },
  },
  {
    name: "distinct fields one over from member lineages",
    members: Array.from({ length: 65 }, (_, index) =>
      member(
        nullOperations(1, 870 + index),
        index === 64 ? provisionalLineage(index) : finalLineage(`row-${index}`),
      ),
    ),
    expected: { status: "rejected", code: "limitExceeded", meter: "distinctFieldsPerPush" },
  },
  {
    name: "nested refs count as distinct containers at boundary",
    members: [member(containerGroup(63, 950))],
    expected: { status: "valid" },
  },
  {
    name: "nested refs count as distinct containers one over",
    members: [member(containerGroup(63, 951)), member(containerGroup(1, 952, 12))],
    expected: { status: "rejected", code: "limitExceeded", meter: "distinctContainersPerPush" },
  },
  {
    name: "same dynamic id bytes in distinct field scopes reach the container boundary",
    members: [
      member(containerGroup(31, 953), finalLineage("row-0")),
      member(containerGroup(31, 954), provisionalLineage(1)),
    ],
    expected: {
      status: "valid",
      metrics: {
        rawPushCrdtBytes: 1770,
        groupsPerPush: 2,
        operationsPerPush: 2,
        distinctFieldsPerPush: 2,
        distinctContainersPerPush: 64,
        canonicalValueNodesPerPush: 64,
        referencedIdsPerPush: 0,
        textScalarsPerPush: 0,
        mergeWorkUnitsPerPush: 130,
      },
    },
  },
  {
    name: "same dynamic id bytes in distinct field scopes are one container over",
    members: [
      member(containerGroup(31, 955), finalLineage("row-0")),
      member(containerGroup(32, 956), provisionalLineage(1)),
    ],
    expected: { status: "rejected", code: "limitExceeded", meter: "distinctContainersPerPush" },
  },
  {
    name: "canonical value nodes at boundary from decoded values",
    members: [8193, 8193, 8193, 8189].map((nodes, index) => member(nodeGroup(nodes, 960 + index))),
    expected: { status: "valid" },
  },
  {
    name: "canonical value nodes one over from decoded values",
    members: [8193, 8193, 8193, 8190].map((nodes, index) => member(nodeGroup(nodes, 970 + index))),
    expected: { status: "rejected", code: "limitExceeded", meter: "canonicalValueNodesPerPush" },
  },
  {
    name: "referenced ids at boundary from decoded scalar lists",
    members: [member(referenceGroup(8192, 980)), member(referenceGroup(8192, 981))],
    expected: { status: "valid" },
  },
  {
    name: "referenced ids one over from decoded scalar lists",
    members: [
      member(referenceGroup(8192, 982)),
      member(referenceGroup(8192, 983)),
      member(referenceGroup(1, 984)),
    ],
    expected: { status: "rejected", code: "limitExceeded", meter: "referencedIdsPerPush" },
  },
  {
    name: "text scalars at boundary reaches the earlier merge-work meter",
    members: Array.from({ length: 4 }, (_, index) => member(textGroup(32_768, 990 + index))),
    expected: { status: "rejected", code: "limitExceeded", meter: "mergeWorkUnitsPerPush" },
  },
  {
    name: "text scalars one over from decoded UTF-8",
    members: [
      ...Array.from({ length: 4 }, (_, index) => member(textGroup(32_768, 1000 + index))),
      member(textGroup(1, 1004)),
    ],
    expected: { status: "rejected", code: "limitExceeded", meter: "textScalarsPerPush" },
  },
  {
    name: "merge work at boundary from decoded text creation",
    members: [member(textGroup(32_768, 1010)), member(textGroup(32_764, 1011))],
    expected: { status: "valid" },
  },
  {
    name: "merge work one over from decoded text creation",
    members: [member(textGroup(32_768, 1012)), member(textGroup(32_765, 1013))],
    expected: { status: "rejected", code: "limitExceeded", meter: "mergeWorkUnitsPerPush" },
  },
  {
    name: "deep nested ref is decoded into push work and the distinct-container set",
    members: [deep],
    expected: {
      status: "valid",
      metrics: {
        rawPushCrdtBytes: 135,
        groupsPerPush: 1,
        operationsPerPush: 1,
        distinctFieldsPerPush: 1,
        distinctContainersPerPush: 2,
        canonicalValueNodesPerPush: 17,
        referencedIdsPerPush: 0,
        textScalarsPerPush: 0,
        mergeWorkUnitsPerPush: 20,
      },
    },
  },
];

const corpus = {
  format: "convex-crdt-production-workload-vectors/v1",
  lineageKeyCases: [
    {
      name: "final lineage component lengths are UTF-8 bytes including astral scalars",
      fieldLineage: {
        kind: "final",
        table: "nötes🚀",
        hostedRowId: "row-🧪",
        field: "bödÿ📝",
      },
      expectedKeyHex: "0350c2e6e129c0b772ba4f9b1874e888106cd0d1322963354e8b98b6c0073297",
    },
    {
      name: "provisional lineage hashes the raw pf1 digest under kind one",
      fieldLineage: {
        kind: "provisional",
        digestHex: "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
      },
      expectedKeyHex: "2a01ab888161637317668507752b55ee017cab89c366fb5f54629f8db4e7433a",
    },
  ],
  precedence: [
    "rawPushCrdtBytes",
    "groupsPerPush",
    "operationsPerPush",
    "distinctFieldsPerPush",
    "distinctContainersPerPush",
    "canonicalValueNodesPerPush",
    "referencedIdsPerPush",
    "textScalarsPerPush",
    "mergeWorkUnitsPerPush",
  ],
  pushCases: cases,
  allocationCases: [
    {
      name: "array count one over allocates nothing",
      kind: "value",
      inputHex: "088140",
      expected: { status: "rejected", code: "limitExceeded", meter: "arrayItems", allocations: 0 },
    },
    {
      name: "object count one over allocates nothing",
      kind: "value",
      inputHex: "098108",
      expected: {
        status: "rejected",
        code: "limitExceeded",
        meter: "objectEntries",
        allocations: 0,
      },
    },
    {
      name: "referenced id count one over allocates nothing",
      kind: "operation",
      inputHex: "0b008120",
      expected: {
        status: "rejected",
        code: "limitExceeded",
        meter: "referencedIdsPerOperation",
        allocations: 0,
      },
    },
    {
      name: "encoded value bytes are distinct from decoded leaf bytes",
      kind: "value",
      inputHex: "088040",
      expected: { status: "rejected", code: "truncated", allocations: 0 },
    },
  ],
};

const target = new URL("../../../protocol/crdt/v1/production-codec/workload.json", import.meta.url);
writeFileSync(target, `${JSON.stringify(corpus, null, 2)}\n`);
