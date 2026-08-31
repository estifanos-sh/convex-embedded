export type ProductionCodecErrorCode =
  | "declaredLengthMismatch"
  | "emptyGroup"
  | "invalidMagic"
  | "limitExceeded"
  | "trailingBytes"
  | "truncated"
  | "unknownTag"
  | "unsupportedVersion"
  | "zeroActor";

type Rejected = { status: "rejected"; code: ProductionCodecErrorCode };
export type PreludeExpected =
  | Rejected
  | {
      status: "valid";
      declaredBytes: number;
      groupIdHex: string;
      epoch: string;
      authorContextRootHex: string;
      operationCount: number;
    };
export type AddressExpected =
  | Rejected
  | { status: "valid"; kind: "root" }
  | { status: "valid"; kind: "dynamic"; operationIdHex: string };

export type PreludeCorpus = {
  format: "convex-crdt-production-prelude-vectors/v1";
  preludeBytes: 75;
  cases: Array<{
    name: string;
    preludeHex: string;
    enclosingFrameBytes: number;
    expected: PreludeExpected;
  }>;
};
export type AddressCorpus = {
  format: "convex-crdt-production-container-address-vectors/v1";
  cases: Array<{ name: string; inputHex: string; expected: AddressExpected }>;
};
export type ProductionCodecCorpus = PreludeCorpus | AddressCorpus;

const ERROR_CODES = new Set<ProductionCodecErrorCode>([
  "declaredLengthMismatch",
  "emptyGroup",
  "invalidMagic",
  "limitExceeded",
  "trailingBytes",
  "truncated",
  "unknownTag",
  "unsupportedVersion",
  "zeroActor",
]);
const HEX = /^(?:[0-9a-f]{2})*$/u;
const U64 = /^(0|[1-9][0-9]*)$/u;

function record(value: unknown, path: string): Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new TypeError(`${path} must be an object`);
  }
  return value as Record<string, unknown>;
}

function exact(value: Record<string, unknown>, keys: readonly string[], path: string): void {
  const expected = new Set(keys);
  for (const key of Object.keys(value)) {
    if (!expected.has(key)) throw new TypeError(`${path}.${key} is not allowed`);
  }
  for (const key of keys) {
    if (!(key in value)) throw new TypeError(`${path}.${key} is required but absent`);
  }
}

function string(value: unknown, path: string): string {
  if (typeof value !== "string") throw new TypeError(`${path} must be a string`);
  return value;
}

function unsignedInteger(value: unknown, path: string, maximum: number): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0 || value > maximum) {
    throw new TypeError(`${path} must be an unsigned integer no greater than ${maximum}`);
  }
  return value;
}

function hex(value: unknown, path: string, bytes?: number): string {
  const parsed = string(value, path);
  if (!HEX.test(parsed) || (bytes !== undefined && parsed.length !== bytes * 2)) {
    throw new TypeError(
      `${path} must be canonical lowercase hex${bytes ? ` for ${bytes} bytes` : ""}`,
    );
  }
  return parsed;
}

function parseRejected(value: Record<string, unknown>, path: string): Rejected {
  exact(value, ["status", "code"], path);
  const code = string(value.code, `${path}.code`) as ProductionCodecErrorCode;
  if (!ERROR_CODES.has(code)) throw new TypeError(`${path}.code is unknown`);
  return { status: "rejected", code };
}

function parsePreludeExpected(input: unknown, path: string): PreludeExpected {
  const value = record(input, path);
  if (value.status === "rejected") return parseRejected(value, path);
  exact(
    value,
    ["status", "declaredBytes", "groupIdHex", "epoch", "authorContextRootHex", "operationCount"],
    path,
  );
  if (value.status !== "valid") throw new TypeError(`${path}.status is unknown`);
  const epoch = string(value.epoch, `${path}.epoch`);
  if (!U64.test(epoch) || BigInt(epoch) > 0xffff_ffff_ffff_ffffn) {
    throw new TypeError(`${path}.epoch is not canonical u64`);
  }
  return {
    status: "valid",
    declaredBytes: unsignedInteger(value.declaredBytes, `${path}.declaredBytes`, 0xffff_ffff),
    groupIdHex: hex(value.groupIdHex, `${path}.groupIdHex`, 24),
    epoch,
    authorContextRootHex: hex(value.authorContextRootHex, `${path}.authorContextRootHex`, 32),
    operationCount: unsignedInteger(value.operationCount, `${path}.operationCount`, 0xffff),
  };
}

function parseAddressExpected(input: unknown, path: string): AddressExpected {
  const value = record(input, path);
  if (value.status === "rejected") return parseRejected(value, path);
  if (value.status !== "valid") throw new TypeError(`${path}.status is unknown`);
  if (value.kind === "root") {
    exact(value, ["status", "kind"], path);
    return { status: "valid", kind: "root" };
  }
  exact(value, ["status", "kind", "operationIdHex"], path);
  if (value.kind !== "dynamic") throw new TypeError(`${path}.kind is unknown`);
  return {
    status: "valid",
    kind: "dynamic",
    operationIdHex: hex(value.operationIdHex, `${path}.operationIdHex`, 25),
  };
}

export function parseProductionCodecCorpus(input: unknown): ProductionCodecCorpus {
  const value = record(input, "productionCodec");
  if (value.format === "convex-crdt-production-prelude-vectors/v1") {
    exact(value, ["format", "preludeBytes", "cases"], "productionCodec");
    if (value.preludeBytes !== 75) throw new TypeError("productionCodec.preludeBytes must be 75");
    if (!Array.isArray(value.cases)) throw new TypeError("productionCodec.cases must be an array");
    return {
      format: value.format,
      preludeBytes: 75,
      cases: value.cases.map((inputCase, index) => {
        const path = `productionCodec.cases[${index}]`;
        const item = record(inputCase, path);
        exact(item, ["name", "preludeHex", "enclosingFrameBytes", "expected"], path);
        const preludeHex = hex(item.preludeHex, `${path}.preludeHex`);
        if (preludeHex.length > 75 * 2) {
          throw new TypeError(`${path}.preludeHex must contain at most 75 bytes`);
        }
        return {
          name: string(item.name, `${path}.name`),
          preludeHex,
          enclosingFrameBytes: unsignedInteger(
            item.enclosingFrameBytes,
            `${path}.enclosingFrameBytes`,
            0xffff_ffff,
          ),
          expected: parsePreludeExpected(item.expected, `${path}.expected`),
        };
      }),
    };
  }
  if (value.format !== "convex-crdt-production-container-address-vectors/v1") {
    throw new TypeError("productionCodec.format is unsupported");
  }
  exact(value, ["format", "cases"], "productionCodec");
  if (!Array.isArray(value.cases)) throw new TypeError("productionCodec.cases must be an array");
  return {
    format: value.format,
    cases: value.cases.map((inputCase, index) => {
      const path = `productionCodec.cases[${index}]`;
      const item = record(inputCase, path);
      exact(item, ["name", "inputHex", "expected"], path);
      return {
        name: string(item.name, `${path}.name`),
        inputHex: hex(item.inputHex, `${path}.inputHex`),
        expected: parseAddressExpected(item.expected, `${path}.expected`),
      };
    }),
  };
}

export function bytesFromFixtureHex(value: string): Uint8Array {
  const bytes = new Uint8Array(value.length / 2);
  for (let index = 0; index < bytes.length; index += 1) {
    bytes[index] = Number.parseInt(value.slice(index * 2, index * 2 + 2), 16);
  }
  return bytes;
}

function rejected(code: ProductionCodecErrorCode): Rejected {
  return { status: "rejected", code };
}

/** Test-only independent reader for reviewing the explicit prelude vectors. */
export function readPreludeFixture(
  preludeHex: string,
  enclosingFrameBytes: number,
): PreludeExpected {
  const bytes = bytesFromFixtureHex(preludeHex);
  if (bytes.length < 4) return rejected("truncated");
  if (bytes[0] !== 0x43 || bytes[1] !== 0x47 || bytes[2] !== 0x52 || bytes[3] !== 0x50) {
    return rejected("invalidMagic");
  }
  if (bytes.length < 5) return rejected("truncated");
  if (bytes[4] !== 1) return rejected("unsupportedVersion");
  if (bytes.length < 9) return rejected("truncated");
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const declaredBytes = view.getUint32(5);
  if (bytes.length < 33) return rejected("truncated");
  if (bytes.subarray(9, 25).every((byte) => byte === 0)) return rejected("zeroActor");
  if (bytes.length < 41) return rejected("truncated");
  if (bytes.length < 73) return rejected("truncated");
  if (bytes.length < 75) return rejected("truncated");
  if (bytes.length > 75) return rejected("trailingBytes");
  if (declaredBytes < 75 || enclosingFrameBytes < 75) {
    return rejected("declaredLengthMismatch");
  }
  if (declaredBytes !== enclosingFrameBytes) return rejected("declaredLengthMismatch");
  const operationCount = view.getUint16(73);
  if (operationCount === 0) return rejected("emptyGroup");
  if (operationCount > 256) return rejected("limitExceeded");
  return {
    status: "valid",
    declaredBytes,
    groupIdHex: preludeHex.slice(18, 66),
    epoch: view.getBigUint64(33).toString(),
    authorContextRootHex: preludeHex.slice(82, 146),
    operationCount,
  };
}

/** Test-only independent reader for reviewing the explicit container-address vectors. */
export function readAddressFixture(inputHex: string): AddressExpected {
  const bytes = bytesFromFixtureHex(inputHex);
  if (bytes.length < 1) return rejected("truncated");
  if (bytes[0] === 0) {
    if (bytes.length > 1) return rejected("trailingBytes");
    return { status: "valid", kind: "root" };
  }
  if (bytes[0] === 1) {
    if (bytes.length < 26) return rejected("truncated");
    if (bytes.subarray(1, 17).every((byte) => byte === 0)) return rejected("zeroActor");
    if (bytes.length > 26) return rejected("trailingBytes");
    return { status: "valid", kind: "dynamic", operationIdHex: inputHex.slice(2) };
  }
  return rejected("unknownTag");
}
