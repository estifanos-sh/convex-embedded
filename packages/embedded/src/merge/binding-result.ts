import { encodeValue } from "./author";
import type { MergeValue } from "./value";
import { CONTAINER_KINDS, type ContainerKind } from "./operation";
import type { FieldValue, Identity, MaterializedChange, Refusal } from "./binding";

const utf8 = new TextEncoder();
const wellFormed = (value: string) => new TextDecoder().decode(utf8.encode(value)) === value;
const join = (...parts: Uint8Array[]) => {
  const length = parts.reduce((length, part) => length + part.length, 0);
  if (length > 262144) throw new Error("Read exceeds encoded-result limit");
  const result = new Uint8Array(length);
  let offset = 0;
  for (const part of parts) {
    result.set(part, offset);
    offset += part.length;
  }
  return result;
};
const byte = (value: number) => Uint8Array.of(value);
const vu32 = (value: number) => {
  if (!Number.isSafeInteger(value) || value < 0 || value > 0xffffffff)
    throw new Error("Invalid result length");
  const bytes: number[] = [];
  do {
    const next = value & 127;
    value >>>= 7;
    bytes.push(next | (value ? 128 : 0));
  } while (value);
  return Uint8Array.from(bytes);
};
const string = (value: string) => {
  if (typeof value !== "string" || !wellFormed(value)) throw new Error("Invalid result string");
  const bytes = utf8.encode(value);
  return join(vu32(bytes.length), bytes);
};
const integer = (value: bigint) => {
  if (typeof value !== "bigint" || value < 0n || value > 0xffffffffffffffffn)
    throw new Error("Invalid result integer");
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value);
  return bytes;
};
const boolean = (value: boolean) => {
  if (typeof value !== "boolean") throw new Error("Invalid result boolean");
  return byte(Number(value));
};
const identity = (value: Identity<unknown, unknown>, width = 25) => {
  if (
    !value ||
    !(value.bytes instanceof ArrayBuffer) ||
    value.bytes.byteLength < width ||
    typeof value.key !== "string"
  )
    throw new Error("Invalid result identity");
  return new Uint8Array(value.bytes.slice(-width));
};
const nullable = <T>(value: T | null, encode: (value: T) => Uint8Array): Uint8Array =>
  value === null ? byte(0) : join(byte(1), encode(value));
const list = <T>(values: readonly T[], encode: (value: T) => Uint8Array) => {
  const parts: Uint8Array[] = [vu32(values.length)];
  let length = parts[0]!.length;
  for (const item of values) {
    const bytes = encode(item);
    length += bytes.length;
    if (length > 262144) throw new Error("Read exceeds encoded-result limit");
    parts.push(bytes);
  }
  return join(...parts);
};
const kinds: readonly ContainerKind[] = CONTAINER_KINDS;
function applicationValue(
  value: FieldValue<unknown>,
  depth = 0,
  budget = { remaining: 196608 },
): MergeValue {
  const charge = (bytes: number) => {
    budget.remaining -= bytes;
    if (budget.remaining < 0) throw new Error("Value exceeds encoded-result limit");
  };
  charge(1);
  if (depth > 16) throw new Error("Value nesting exceeds limit");
  if (value === null) return { kind: "null" };
  if (typeof value === "boolean" || typeof value === "string" || typeof value === "bigint") {
    if (typeof value === "string") {
      if (value.length > budget.remaining) throw new Error("Value exceeds encoded-result limit");
      if (!wellFormed(value)) throw new Error("Invalid value string");
      const bytes = utf8.encode(value).length;
      charge(vu32(bytes).length + bytes);
    }
    if (typeof value === "bigint" && (value <= -(1n << 256n) || value >= 1n << 256n))
      throw new Error("Value bigint exceeds limit");
    if (typeof value === "bigint")
      charge(
        1 + (value === 0n ? 0 : Math.ceil((value < 0n ? -value : value).toString(16).length / 2)),
      );
    return { kind: typeof value, value } as MergeValue;
  }
  if (typeof value === "number") {
    charge(8);
    const bits = new DataView(new ArrayBuffer(8));
    bits.setFloat64(0, value);
    return {
      kind: "number",
      bits: Number.isNaN(value) ? 0x7ff8000000000000n : bits.getBigUint64(0),
    };
  }
  if (value instanceof ArrayBuffer) {
    charge(vu32(value.byteLength).length + value.byteLength);
    return { kind: "bytes", value: new Uint8Array(value) };
  }
  if (Array.isArray(value)) {
    if (depth >= 16) throw new Error("Value nesting exceeds limit");
    if (value.length > 8192) throw new Error("Value array exceeds limit");
    charge(vu32(value.length).length);
    return { kind: "array", items: value.map((item) => applicationValue(item, depth + 1, budget)) };
  }
  if (typeof value !== "object") throw new Error("Invalid application value");
  const object = value as Record<string, FieldValue<unknown>>;
  if (
    Object.keys(object).length === 2 &&
    "id" in object &&
    "kind" in object &&
    kinds.includes(object.kind as ContainerKind)
  ) {
    charge(25);
    return {
      kind: "container",
      operationId: identity(object.id as unknown as Identity<unknown, unknown>),
    };
  }
  const entries = Object.entries(object);
  if (depth >= 16) throw new Error("Value nesting exceeds limit");
  if (entries.length > 1024) throw new Error("Value object exceeds limit");
  charge(vu32(entries.length).length);
  for (const [key] of entries) {
    if (key.length > budget.remaining) throw new Error("Value exceeds encoded-result limit");
    if (!wellFormed(key)) throw new Error("Invalid value key");
    const bytes = utf8.encode(key).length;
    charge(vu32(bytes).length + bytes);
  }
  entries.sort(([a], [b]) => {
    const left = utf8.encode(a);
    const right = utf8.encode(b);
    for (let i = 0; i < Math.min(left.length, right.length); i++)
      if (left[i] !== right[i]) return left[i]! - right[i]!;
    return left.length - right.length;
  });
  return {
    kind: "object",
    entries: entries.map(([key, item]) => {
      return { key, value: applicationValue(item, depth + 1, budget) };
    }),
  };
}
export const encodeBindingValue = (input: FieldValue<unknown>) => {
  const bytes = encodeValue(applicationValue(input));
  if (bytes.length > 196608) throw new Error("Value exceeds encoded-result limit");
  return bytes;
};
type Entry = {
  id: Identity<unknown, unknown>;
  operationId: Identity<unknown, unknown>;
  positionId: Identity<unknown, unknown>;
  parentNodeId: Identity<unknown, unknown> | null;
  key: string;
  value: FieldValue<unknown>;
  text: string;
  scalarIds: Identity<unknown, unknown>[];
};
const entry = (kind: string, input: unknown): Uint8Array => {
  const item = input as Entry;
  switch (kind) {
    case "register":
      return join(identity(item.operationId), encodeBindingValue(item.value));
    case "set":
      return encodeBindingValue(input as FieldValue<unknown>);
    case "map":
    case "textMark":
      return join(string(item.key), identity(item.operationId), encodeBindingValue(item.value));
    case "sequence":
      return join(identity(item.id), identity(item.positionId), encodeBindingValue(item.value));
    case "tree":
      return join(
        identity(item.id),
        nullable(item.parentNodeId, identity),
        identity(item.positionId),
        encodeBindingValue(item.value),
      );
    case "text":
      return join(
        string(item.text),
        list(item.scalarIds, (id) => identity(id, 27)),
      );
    default:
      throw new Error("Invalid result kind");
  }
};
const count = (input: bigint) => {
  if (typeof input !== "bigint") throw new Error("Invalid count result");
  let magnitude = input < 0n ? -input : input;
  const bytes: number[] = [];
  while (magnitude) {
    bytes.push(Number(magnitude & 255n));
    magnitude >>= 8n;
  }
  return join(
    byte(input === 0n ? 0 : input < 0n ? 2 : 1),
    vu32(bytes.length),
    Uint8Array.from(bytes.reverse()),
  );
};
const address = (input: {
  kind: ContainerKind;
  ref: { id: Identity<unknown, unknown> } | null;
}) => {
  const kind = kinds.indexOf(input.kind);
  if (kind < 0) throw new Error("Invalid result container kind");
  return join(
    nullable(input.ref, (ref) => identity(ref.id)),
    byte(kind),
  );
};
function change(input: MaterializedChange<unknown>): Uint8Array {
  const origin = input.origin;
  let source: Uint8Array;
  switch (origin.type) {
    case "authoring":
    case "import":
      source = join(
        byte((origin.type === "import" ? 2 : 0) + Number(origin.groupKind === "visibility")),
        identity(origin.groupId, 24),
        ...(origin.groupKind === "visibility"
          ? [identity(origin.targetGroupId, 24), boolean(origin.visible)]
          : []),
      );
      break;
    case "recovery":
      source = join(byte(4), identity(origin.groupId, 24));
      break;
    case "restore":
      source = join(byte(5), integer(origin.previousEpoch), integer(origin.epoch));
      break;
    case "baseline":
      source = byte(6);
      break;
  }
  const types = [
    "reset",
    "register",
    "count",
    "set",
    "map",
    "sequence",
    "text",
    "textMark",
    "tree",
    "container",
  ];
  const tag = types.indexOf(input.type);
  if (tag < 0 || input.owners.length > 65) throw new Error("Invalid change result");
  let payload: Uint8Array;
  switch (input.type) {
    case "reset":
      payload = new Uint8Array();
      break;
    case "register":
      payload = nullable(input.value, (item) => entry("register", item));
      break;
    case "count":
      payload = count(input.value);
      break;
    case "set":
      payload = join(encodeBindingValue(input.value), boolean(input.present));
      break;
    case "map":
      payload = join(
        string(input.key),
        nullable(input.value, (item) => entry("map", item)),
      );
      break;
    case "sequence":
    case "text": {
      const id = (item: Identity<unknown, unknown>) =>
        identity(item, input.type === "text" ? 27 : 25);
      payload = join(
        nullable(input.left, id),
        nullable(input.right, id),
        list(input.removed, id),
        list<unknown>(input.values, (item) => entry(input.type, item)),
      );
      break;
    }
    case "textMark":
      payload = join(
        string(input.key),
        list(input.scalarIds, (id) => identity(id, 27)),
        nullable(input.value, (item) => entry("textMark", item)),
      );
      break;
    case "tree":
      payload = join(
        identity(input.nodeId),
        nullable(input.previous, (item) => entry("tree", item)),
        nullable(input.value, (item) => entry("tree", item)),
      );
      break;
    case "container":
      if (input.state !== "active" && input.state !== "dormant")
        throw new Error("Invalid container state");
      payload = byte(Number(input.state === "dormant"));
      break;
  }
  return join(
    byte(tag),
    integer(input.version),
    boolean(input.isLast),
    source,
    address(input.container),
    byte(input.owners.length),
    ...input.owners.map(address),
    payload,
  );
}
export function encodeBindingResult(
  kind: ContainerKind,
  method: string,
  input: unknown,
): Uint8Array {
  if (method === "change.list") return change(input as MaterializedChange<unknown>);
  if (method.startsWith("refusal.")) {
    const item = input as Refusal<unknown>;
    return join(
      identity(item.id, 24),
      string(item.code),
      string(item.cause.code ?? ""),
      string(item.cause.message),
    );
  }
  if (method === "has") return boolean(input as boolean);
  if (kind === "count") return count(input as bigint);
  if (method.startsWith("mark.")) return entry("textMark", input);
  if (kind === "text" && method === "get") {
    const item = input as { id: Identity<unknown, unknown>; value: string };
    return join(identity(item.id, 27), string(item.value));
  }
  return entry(kind, input);
}
