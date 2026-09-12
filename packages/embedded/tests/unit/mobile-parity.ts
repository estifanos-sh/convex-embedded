import { readFileSync } from "node:fs";

import { describe, expect, test } from "vitest";

import { decodeResponse, encodeRequest } from "../../src/expo/codec";
import { decodeRequest } from "../testkit/mobile";

interface RequestVector {
  buffers: number[][];
  hex: string;
  json: unknown;
  name: string;
  operation: string;
}

interface RejectionVector {
  hex: string;
  name: string;
}

interface ResponseVector extends RequestVector {
  error: { code: string; message: string } | null;
  ok: boolean;
}

const corpus = JSON.parse(
  readFileSync(new URL("../../../../protocol/mobile/envelopes.json", import.meta.url), "utf8"),
) as {
  contractRejections: RejectionVector[];
  malformed: RejectionVector[];
  requests: RequestVector[];
  responseContractRejections: RejectionVector[];
  responseMalformed: RejectionVector[];
  responses: ResponseVector[];
};

describe("mobile request parity corpus", () => {
  test.each(corpus.requests)("encodes $name", (vector) => {
    const bytes = encodeRequest(vector.operation, hydrate(vector.json, vector.buffers));
    expect(Buffer.from(bytes).toString("hex")).toBe(vector.hex);

    const request = decodeRequest(bytes);
    expect(request.operation).toBe(vector.operation);
    expect(JSON.parse(request.json)).toEqual(vector.json);
    expect(request.buffers.map((buffer) => [...buffer])).toEqual(vector.buffers);
  });

  test("rejects a one-byte trailing perturbation", () => {
    const vector = corpus.requests[0]!;
    const bytes = encodeRequest(vector.operation, hydrate(vector.json, vector.buffers));
    const perturbed = bytes.slice();
    perturbed[0] ^= 1;
    expect(() => decodeRequest(perturbed)).toThrow();
  });

  test.each([...corpus.malformed, ...corpus.contractRejections])("rejects $name", (vector) => {
    expect(() => decodeRequest(bytes(vector.hex))).toThrow();
  });
});

describe("mobile response parity corpus", () => {
  test.each(corpus.responses)("decodes $name", (vector) => {
    if (!vector.ok) {
      expect(() => decodeResponse(bytes(vector.hex))).toThrow(
        `[convex-embedded:${vector.error!.code}] ${vector.error!.message}`,
      );
      return;
    }
    expect(decodeResponse(bytes(vector.hex))).toEqual(hydrate(vector.json, vector.buffers));
  });

  test.each([...corpus.responseMalformed, ...corpus.responseContractRejections])(
    "rejects $name",
    (vector) => {
      expect(() => decodeResponse(bytes(vector.hex))).toThrow();
    },
  );
});

function bytes(hex: string): Uint8Array {
  return Uint8Array.from(Buffer.from(hex, "hex"));
}

function hydrate(value: unknown, buffers: number[][]): unknown {
  if (Array.isArray(value)) return value.map((child) => hydrate(child, buffers));
  if (!value || typeof value !== "object") return value;
  const record = value as Record<string, unknown>;
  if (Object.keys(record).length === 1 && typeof record.$buffer === "number") {
    return new Uint8Array(buffers[record.$buffer]);
  }
  if (Object.keys(record).length === 1 && typeof record.$integer === "string") {
    return BigInt(record.$integer);
  }
  if (Object.keys(record).length === 1 && typeof record.$float === "string") {
    const view = new DataView(new ArrayBuffer(8));
    view.setBigUint64(0, BigInt(`0x${record.$float}`), false);
    return view.getFloat64(0, false);
  }
  return Object.fromEntries(
    Object.entries(record).map(([key, child]) => [key, hydrate(child, buffers)]),
  );
}
