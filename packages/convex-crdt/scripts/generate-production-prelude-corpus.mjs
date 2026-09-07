import { writeFileSync } from "node:fs";

const PRELUDE_BYTES = 75;

const prelude = ({
  declaredBytes = PRELUDE_BYTES,
  actor = 1n,
  counter = 0n,
  epoch = 0n,
  authorContextRoot = Buffer.alloc(32),
  operationCount = 1,
} = {}) => {
  const bytes = Buffer.alloc(PRELUDE_BYTES);
  bytes.write("CGRP", 0);
  bytes[4] = 1;
  bytes.writeUInt32BE(declaredBytes, 5);
  bytes.writeBigUInt64BE(actor, 17);
  bytes.writeBigUInt64BE(counter, 25);
  bytes.writeBigUInt64BE(epoch, 33);
  Buffer.from(authorContextRoot).copy(bytes, 41);
  bytes.writeUInt16BE(operationCount, 73);
  return bytes;
};

const expected = (bytes, enclosingFrameBytes) => ({
  status: "valid",
  declaredBytes: enclosingFrameBytes,
  groupIdHex: bytes.subarray(9, 33).toString("hex"),
  epoch: bytes.readBigUInt64BE(33).toString(),
  authorContextRootHex: bytes.subarray(41, 73).toString("hex"),
  operationCount: bytes.readUInt16BE(73),
});

const vector = (name, bytes, enclosingFrameBytes = bytes.length) => ({
  name,
  preludeHex: bytes.toString("hex"),
  enclosingFrameBytes,
  expected: expected(bytes, enclosingFrameBytes),
});

const reject = (name, bytes, enclosingFrameBytes, code) => ({
  name,
  preludeHex: bytes.toString("hex"),
  enclosingFrameBytes,
  expected: { status: "rejected", code },
});

const minimum = prelude();
const maximum = prelude({
  actor: 0xffff_ffff_ffff_ffffn,
  counter: 0xffff_ffff_ffff_ffffn,
  epoch: 0xffff_ffff_ffff_ffffn,
  authorContextRoot: Buffer.alloc(32, 0xff),
  operationCount: 256,
});
maximum.fill(0xff, 9, 25);
const ordered = prelude({
  authorContextRoot: Buffer.from(Array.from({ length: 32 }, (_, index) => 0x20 + index)),
  operationCount: 2,
});
for (let index = 0; index < 24; index += 1) ordered[9 + index] = index;
for (let index = 0; index < 8; index += 1) ordered[33 + index] = 0x18 + index;

const cases = [
  vector("minimum nonzero identity, epoch, and all-zero context digest", minimum),
  vector("maximum identity epoch context digest and operation count", maximum),
  vector("big endian field order and exact raw context digest", ordered),
  vector(
    "262145 declared bytes is structurally valid",
    prelude({ declaredBytes: 262_145 }),
    262_145,
  ),
  reject("empty input", Buffer.alloc(0), 0, "truncated"),
  reject("partial magic", minimum.subarray(0, 3), 3, "truncated"),
  reject("missing version", minimum.subarray(0, 4), 4, "truncated"),
  reject("partial declared byte length", minimum.subarray(0, 8), 8, "truncated"),
  reject("partial group id", minimum.subarray(0, 32), 32, "truncated"),
  reject("partial epoch", minimum.subarray(0, 40), 40, "truncated"),
  reject(
    "zero actor precedes truncated epoch",
    prelude({ actor: 0n }).subarray(0, 40),
    40,
    "zeroActor",
  ),
  reject("partial author context root", minimum.subarray(0, 72), 72, "truncated"),
  reject("partial operation count", minimum.subarray(0, 74), 74, "truncated"),
  reject("wrong magic", Buffer.from(minimum).fill(0x42, 0, 1), 75, "invalidMagic"),
  reject("unsupported version", Buffer.from(minimum).fill(2, 4, 5), 75, "unsupportedVersion"),
  reject(
    "wrong magic precedes unsupported version",
    Buffer.from(minimum).fill(0x42, 0, 1).fill(2, 4, 5),
    75,
    "invalidMagic",
  ),
  reject(
    "unsupported version precedes later truncation",
    Buffer.from("CGRP\x02"),
    5,
    "unsupportedVersion",
  ),
  reject("declared length mismatch", prelude({ declaredBytes: 76 }), 75, "declaredLengthMismatch"),
  reject(
    "complete prelude rejects declared bytes below 75",
    prelude({ declaredBytes: 74 }),
    75,
    "declaredLengthMismatch",
  ),
  reject(
    "complete prelude rejects enclosing bytes below 75",
    minimum,
    74,
    "declaredLengthMismatch",
  ),
  reject("zero actor", prelude({ actor: 0n }), 75, "zeroActor"),
  reject(
    "zero actor precedes declared length mismatch",
    prelude({ actor: 0n, declaredBytes: 76 }),
    75,
    "zeroActor",
  ),
  reject("empty group", prelude({ operationCount: 0 }), 75, "emptyGroup"),
  reject("operation count one over", prelude({ operationCount: 257 }), 75, "limitExceeded"),
  reject(
    "declared length mismatch precedes out of range operation count",
    prelude({ declaredBytes: 76, operationCount: 257 }),
    75,
    "declaredLengthMismatch",
  ),
  reject(
    "declared length mismatch precedes empty group",
    prelude({ declaredBytes: 76, operationCount: 0 }),
    75,
    "declaredLengthMismatch",
  ),
  vector(
    "maximum u32 declared bytes is structurally valid",
    prelude({ declaredBytes: 0xffff_ffff }),
    0xffff_ffff,
  ),
];

const corpus = {
  format: "convex-crdt-production-prelude-vectors/v1",
  preludeBytes: PRELUDE_BYTES,
  cases,
};

const target = new URL("../../../protocol/crdt/v1/production-codec/prelude.json", import.meta.url);
writeFileSync(target, `${JSON.stringify(corpus, null, 2)}\n`);
