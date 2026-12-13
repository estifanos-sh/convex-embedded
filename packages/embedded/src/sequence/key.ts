/** {@link Diff} */
import { CommitTsPlaceholder, type Value } from "convex/values";

import { put } from "../lib/reader";
import { utf8Bytes, valueEntries } from "./values";
import type { Diff } from "../../../../docs/spec/fields/kinds.yaml";

const NULL = 0x03;
const ZERO = 0x08;
const FLOAT = 0x0d;
const FALSE = 0x0e;
const TRUE = 0x0f;
const STRING = 0x10;
const BYTES = 0x11;
const ARRAY = 0x12;
const OBJECT = 0x15;
const TERMINATOR = 0x00;
const ESCAPE = 0xff;
const DIGITS = new TextEncoder().encode("0123456789abcdef");
const decoder = new TextDecoder();

interface In {
  readonly bytes: Uint8Array;
  at: number;
}

interface Out {
  bytes: Uint8Array;
  view: DataView;
  at: number;
}

export function encodeKey(value: Value): Uint8Array {
  const { bytes, at } = writtenKey(value);
  return bytes.slice(0, at);
}

export function sameKey(left: Value, right: Value): boolean {
  const [a, b] = [encodeKey(left), encodeKey(right)];
  return a.length === b.length && a.every((byte, at) => byte === b[at]);
}

export function decodeKey(key: Uint8Array): Value | undefined {
  const read = { bytes: key, at: 0 };
  const value = readKey(read);
  return value !== undefined && read.at === key.length ? value : undefined;
}

export function keyText(value: Value): string {
  const { bytes, at: end } = writtenKey(value);
  const out = new Uint8Array(2 * end);
  for (let at = 0; at < end; at += 1) {
    const byte = bytes[at] ?? 0;
    out[2 * at] = DIGITS[byte >> 4] ?? 0;
    out[2 * at + 1] = DIGITS[byte & 0x0f] ?? 0;
  }
  return decoder.decode(out);
}

function writtenKey(value: Value): Out {
  const bytes = new Uint8Array(64);
  const out: Out = { bytes, view: new DataView(bytes.buffer), at: 0 };
  writeKey(value, out);
  return out;
}

function writeKey(value: Value, out: Out): void {
  if (value === null || value instanceof CommitTsPlaceholder) {
    pushByte(out, NULL);
    return;
  }
  switch (typeof value) {
    case "boolean":
      pushByte(out, value ? TRUE : FALSE);
      return;
    case "bigint":
      writeInteger(value, out);
      return;
    case "number": {
      makeRoom(out, 9);
      const { bytes, at } = out;
      bytes[at] = FLOAT;
      out.view.setFloat64(at + 1, Number.isNaN(value) ? Number.NaN : value);
      if ((bytes[at + 1] ?? 0) >= 0x80)
        for (let i = at + 1; i < at + 9; i += 1) bytes[i] = ~(bytes[i] ?? 0);
      else bytes[at + 1] = (bytes[at + 1] ?? 0) | 0x80;
      out.at = at + 9;
      return;
    }
    case "string":
      pushByte(out, STRING);
      writeEscaped(utf8Bytes(value), out);
      return;
  }
  if (value instanceof ArrayBuffer) {
    pushByte(out, BYTES);
    writeEscaped(new Uint8Array(value), out);
    return;
  }
  if (Array.isArray(value)) {
    pushByte(out, ARRAY);
    for (const item of value) writeKey(item, out);
    pushByte(out, TERMINATOR);
    return;
  }
  pushByte(out, OBJECT);
  for (const [key, field] of valueEntries(value)) {
    writeEscaped(utf8Bytes(key), out);
    if (key === "") pushByte(out, ESCAPE);
    writeKey(field, out);
  }
  pushByte(out, TERMINATOR);
}

function readKey(from: In): Value | undefined {
  const { bytes } = from;
  const tag = bytes[from.at];
  if (tag === undefined) return undefined;
  from.at += 1;
  switch (tag) {
    case NULL:
      return null;
    case FALSE:
      return false;
    case TRUE:
      return true;
    case ZERO:
      return 0n;
    case FLOAT: {
      const body = bytes.slice(from.at, from.at + 8);
      if (body.length < 8) return undefined;
      from.at += 8;
      if ((body[0] ?? 0) >= 0x80) body[0] = (body[0] ?? 0) & 0x7f;
      else for (let i = 0; i < 8; i += 1) body[i] = ~(body[i] ?? 0);
      return new DataView(body.buffer).getFloat64(0);
    }
    case STRING: {
      const text = readEscaped(from);
      return text === undefined ? undefined : utf8Text(text);
    }
    case BYTES: {
      const raw = readEscaped(from);
      return raw?.buffer;
    }
    case ARRAY: {
      const items: Value[] = [];
      while (bytes[from.at] !== TERMINATOR) {
        const item = readKey(from);
        if (item === undefined) return undefined;
        items.push(item);
      }
      from.at += 1;
      return items;
    }
    case OBJECT: {
      const fields: Record<string, Value> = {};
      for (;;) {
        let name: string | undefined = "";
        if (bytes[from.at] === TERMINATOR) {
          if (bytes[from.at + 1] !== ESCAPE) break;
          from.at += 2;
        } else {
          const raw = readEscaped(from);
          name = raw === undefined || raw.includes(0) ? undefined : utf8Text(raw);
        }
        const field = name === undefined ? undefined : readKey(from);
        if (name === undefined || field === undefined) return undefined;
        put(fields, name, field);
      }
      from.at += 1;
      return fields;
    }
  }
  const steps = tag > ZERO ? tag - ZERO : ZERO - tag;
  if (steps < 1 || steps > 4 || tag < ZERO - 4 || tag > ZERO + 4) return undefined;
  const width = 1 << (steps - 1);
  if (from.at + width > bytes.length) return undefined;
  let bits = 0n;
  for (let at = 0; at < width; at += 1) bits = (bits << 8n) | BigInt(bytes[from.at + at] ?? 0);
  from.at += width;
  const integer = BigInt.asIntN(8 * width, bits);
  return integer !== 0n && integerSteps(integer) === steps && integer < 0n === tag < ZERO
    ? integer
    : undefined;
}

function integerSteps(integer: bigint): number {
  const fits = (bits: bigint): boolean =>
    integer >= -(1n << (bits - 1n)) && integer < 1n << (bits - 1n);
  return fits(8n) ? 1 : fits(16n) ? 2 : fits(32n) ? 3 : 4;
}

function utf8Text(bytes: Uint8Array): string | undefined {
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return undefined;
  }
}

function readEscaped(from: In): Uint8Array<ArrayBuffer> | undefined {
  const out: number[] = [];
  for (;;) {
    const byte = from.bytes[from.at];
    if (byte === undefined) return undefined;
    from.at += 1;
    if (byte !== TERMINATOR) {
      out.push(byte);
      continue;
    }
    if (from.bytes[from.at] !== ESCAPE) return new Uint8Array(out);
    from.at += 1;
    out.push(0);
  }
}

function makeRoom(out: Out, more: number): void {
  if (out.at + more <= out.bytes.length) return;
  const bytes = new Uint8Array(Math.max(2 * out.bytes.length, out.at + more));
  bytes.set(out.bytes.subarray(0, out.at));
  out.bytes = bytes;
  out.view = new DataView(bytes.buffer);
}

function pushByte(out: Out, byte: number): void {
  makeRoom(out, 1);
  out.bytes[out.at] = byte;
  out.at += 1;
}

function writeInteger(integer: bigint, out: Out): void {
  if (integer === 0n) {
    pushByte(out, ZERO);
    return;
  }
  const steps = integerSteps(integer);
  pushByte(out, integer < 0n ? ZERO - steps : ZERO + steps);
  const width = 1 << (steps - 1);
  const bits = BigInt.asUintN(64, integer);
  for (let at = width - 1; at >= 0; at -= 1)
    pushByte(out, Number((bits >> BigInt(8 * at)) & 0xffn));
}

function writeEscaped(bytes: Uint8Array, out: Out): void {
  makeRoom(out, 2 * bytes.length + 1);
  for (const byte of bytes) {
    out.bytes[out.at++] = byte;
    if (byte === TERMINATOR) out.bytes[out.at++] = ESCAPE;
  }
  out.bytes[out.at++] = TERMINATOR;
}
