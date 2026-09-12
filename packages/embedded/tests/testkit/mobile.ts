import { CURRENT_MOBILE_BRIDGE_CONTRACT_ID } from "../../src/expo/contract";

export interface NativeEnvelope {
  bridgeContractId: string;
  buffers: Uint8Array[];
  json: string;
  operation: string;
}

export function decodeRequest(bytes: Uint8Array): NativeEnvelope {
  const reader = new RequestReader(bytes);
  const request = envelope(reader.read());
  reader.finish();
  if (request === undefined) {
    throw new Error("Convex Embedded native binding received an invalid request envelope.");
  }
  return request;
}

function envelope(value: unknown): NativeEnvelope | undefined {
  if (!isRecord(value) || !hasKeys(value, ["bridgeContractId", "operation", "json", "buffers"]))
    return undefined;
  const { bridgeContractId, buffers, json, operation } = value;
  if (
    bridgeContractId !== CURRENT_MOBILE_BRIDGE_CONTRACT_ID ||
    typeof operation !== "string" ||
    typeof json !== "string" ||
    !isBuffers(buffers)
  )
    return undefined;
  return { bridgeContractId, buffers, json, operation };
}

function hasKeys(value: Record<string, unknown>, expected: string[]): boolean {
  const keys = Object.keys(value);
  return keys.length === expected.length && expected.every((key) => keys.includes(key));
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function isBuffers(value: unknown): value is Uint8Array[] {
  return Array.isArray(value) && value.every((buffer) => buffer instanceof Uint8Array);
}

class RequestReader {
  private offset = 0;

  constructor(private readonly bytes: Uint8Array) {}

  read(): unknown {
    const prefix = this.byte();
    if ((prefix & 0xe0) === 0xa0) return this.string(prefix & 0x1f);
    if ((prefix & 0xf0) === 0x80) return this.map(prefix & 0x0f);
    if ((prefix & 0xf0) === 0x90) return this.array(prefix & 0x0f);
    switch (prefix) {
      case 0xc4:
        return this.binary(this.uint(1));
      case 0xc5:
        return this.binary(this.uint(2));
      case 0xc6:
        return this.binary(this.uint(4));
      case 0xd9:
        return this.string(this.uint(1));
      case 0xda:
        return this.string(this.uint(2));
      case 0xdb:
        return this.string(this.uint(4));
      case 0xdc:
        return this.array(this.uint(2));
      case 0xdd:
        return this.array(this.uint(4));
      case 0xde:
        return this.map(this.uint(2));
      case 0xdf:
        return this.map(this.uint(4));
      default:
        throw new Error(`Unsupported MessagePack request prefix 0x${prefix.toString(16)}.`);
    }
  }

  finish(): void {
    if (this.offset !== this.bytes.length)
      throw new Error("MessagePack request has trailing bytes.");
  }

  private map(length: number): Record<string, unknown> {
    const value: Record<string, unknown> = {};
    for (let index = 0; index < length; index += 1) {
      const key = this.read();
      if (typeof key !== "string") throw new Error("MessagePack request map key is not text.");
      value[key] = this.read();
    }
    return value;
  }

  private array(length: number): unknown[] {
    return Array.from({ length }, () => this.read());
  }

  private string(length: number): string {
    return new TextDecoder().decode(this.binary(length));
  }

  private binary(length: number): Uint8Array {
    const end = this.offset + length;
    if (end > this.bytes.length) throw new Error("Truncated MessagePack request.");
    const value = this.bytes.subarray(this.offset, end);
    this.offset = end;
    return value;
  }

  private uint(width: number): number {
    let value = 0;
    for (let index = 0; index < width; index += 1) value = value * 0x100 + this.byte();
    return value;
  }

  private byte(): number {
    const value = this.bytes[this.offset];
    if (value === undefined) throw new Error("Truncated MessagePack request.");
    this.offset += 1;
    return value;
  }
}
