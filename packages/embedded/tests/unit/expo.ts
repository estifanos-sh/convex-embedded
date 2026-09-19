import { describe, expect, test, vi } from "vitest";

import { decodeResponse, encodeRequest } from "../../src/expo/codec";
import { decodeRequest } from "../testkit/mobile";
import { installExpoCrypto } from "../../src/expo/cryptography";
import { createNativeModuleLoader, type NativeModule } from "../../src/expo/module";
import type { NativeStoreObject } from "../../src/expo/module";
import { ExpoStoreBinding } from "../../src/expo/store";
import { StoreAdapter } from "../../src/storage/binding";
import { native as nativeSurface } from "../testkit/native";
import { at, forged } from "../testkit/value";
import {
  CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
  CURRENT_WIRE_CONTRACT_ID,
} from "../../src/expo/contract";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";

vi.mock("../../src/expo/native", () => ({ loadNativeModule: vi.fn() }));

describe("Expo native bridge", () => {
  test("bridges manifest and materialized root reads without changing request JSON", async () => {
    const requests: ReturnType<typeof decodeRequest>[] = [];
    const native: NativeStoreObject = {
      call: async (bytes) => {
        const request = decodeRequest(bytes);
        requests.push(request);
        if (request.operation === "mergeManifestRead")
          return response('{"epoch":{"$integer":"7"},"version":{"$integer":"9"}}', []);
        if (request.operation === "mergeMaterializedRead") return response('"0"', []);
        return response("null", []);
      },
      clockRead: () => 0,
      close: async () => undefined,
      release: () => undefined,
    };
    const binding = new ExpoStoreBinding(native);
    const store = new StoreAdapter(binding);
    expect(store.nativeField).toBeDefined();
    const nativeField = nativeSurface(store);
    const address = { table: "notes", rowId: "note-1", field: "body" };
    const requestJson = JSON.stringify({
      address: { kind: "text", ref: null },
      method: "position.capture",
      args: { index: "9007199254740993", affinity: "right" },
    });
    const visibilityRequestJson = JSON.stringify({
      address: { kind: "map", ref: null },
      method: "visibility.get",
      args: { id: { bytes: [1, 2, 3], key: "cg_group" } },
    });

    await expect(nativeField.mergeManifestRead(address)).resolves.toEqual({
      epoch: 7n,
      version: 9n,
    });
    await expect(
      nativeField.mergeMaterializedRead("notes", "note-1", "body", requestJson),
    ).resolves.toBe("0");
    await expect(
      nativeField.mergeMaterializedRead("notes", "note-1", "body", visibilityRequestJson),
    ).resolves.toBe("0");
    expect(requests.map(({ operation, json }) => ({ operation, json }))).toEqual([
      { operation: "mergeManifestRead", json: `[${JSON.stringify(address)}]` },
      {
        operation: "mergeMaterializedRead",
        json: JSON.stringify(["notes", "note-1", "body", requestJson]),
      },
      {
        operation: "mergeMaterializedRead",
        json: JSON.stringify(["notes", "note-1", "body", visibilityRequestJson]),
      },
    ]);
  });

  test("field author executes one opaque command plan", async () => {
    const operations: string[] = [];
    const native: NativeStoreObject = {
      call: async (bytes) => {
        const request = decodeRequest(bytes);
        operations.push(request.operation);
        if (request.operation === "mergeFieldAuthorExecute")
          return response(
            '{"groupId":{"bytes":{"$buffer":0},"key":"cg_private"},"result":{"id":{"bytes":[9],"key":"ci_write"}},"update":{"$buffer":1}}',
            [new Uint8Array([3]), new Uint8Array([4, 5])],
          );
        return response("null", []);
      },
      clockRead: () => 0,
      close: async () => undefined,
      release: () => undefined,
    };
    const binding = new ExpoStoreBinding(native);
    const executed = await binding.mergeFieldAuthorExecute(
      {
        table: "notes",
        rowId: "note-1",
        field: "body",
        kind: "doc",
      },
      '{"commands":[],"result":{"type":"null"}}',
    );
    expect(executed).toEqual({
      groupId: { bytes: new Uint8Array([3]), key: "cg_private" },
      result: { id: { bytes: [9], key: "ci_write" } },
      update: new Uint8Array([4, 5]),
    });
    expect(operations).toEqual(["mergeFieldAuthorExecute"]);
  });

  test("visibility encoding returns copied causal tokens and a private frame", async () => {
    const requests: ReturnType<typeof decodeRequest>[] = [];
    const native: NativeStoreObject = {
      call: async (bytes) => {
        requests.push(decodeRequest(bytes));
        return response(
          '{"groupId":{"bytes":{"$buffer":0},"key":"cg_visibility"},"operationId":{"bytes":{"$buffer":1},"key":"ci_visibility"},"update":{"$buffer":2}}',
          [new Uint8Array([1]), new Uint8Array([2]), new Uint8Array([3, 4])],
        );
      },
      clockRead: () => 0,
      close: async () => undefined,
      release: () => undefined,
    };
    const binding = new ExpoStoreBinding(native);
    const target = { bytes: new Uint8Array([9]), key: "cg_target" };

    await expect(
      binding.mergeFieldVisibilityEncode(
        { table: "notes", rowId: "note-1", field: "body", kind: "doc" },
        target,
        false,
      ),
    ).resolves.toEqual({
      groupId: { bytes: new Uint8Array([1]), key: "cg_visibility" },
      operationId: { bytes: new Uint8Array([2]), key: "ci_visibility" },
      update: new Uint8Array([3, 4]),
    });
    expect(requests[0]?.operation).toBe("mergeFieldVisibilityEncode");
  });

  test("forwards durable setup completion through the exact-contract native bridge", async () => {
    const { native, requests } = recordingNative();
    const binding = new ExpoStoreBinding(native);

    await binding.migrationSetupComplete?.(7);

    expect(requests).toEqual([
      {
        bridgeContractId: CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
        buffers: [],
        json: "[7]",
        operation: "migrationSetupComplete",
      },
    ]);
  });

  test("preserves bounded queue-policy completion booleans", async () => {
    const native: NativeStoreObject = {
      call: async (bytes) => {
        const request = decodeRequest(bytes);
        return response(request.json.includes("false") ? "false" : "true", []);
      },
      clockRead: () => 0,
      close: async () => undefined,
      release: () => undefined,
    };
    const binding = new ExpoStoreBinding(native);

    await expect(
      binding.migrationQueuePolicyWrite?.(
        7,
        JSON.stringify({ collectComplete: false, thresholds: [] }),
      ),
    ).resolves.toBe(false);
    await expect(
      binding.migrationQueuePolicyWrite?.(
        7,
        JSON.stringify({ collectComplete: true, thresholds: [] }),
      ),
    ).resolves.toBe(true);
  });

  test("encodes positional arguments, bytes, and exact integers", () => {
    const request = decodeRequest(
      encodeRequest("blobWrite", ["blob", new Uint8Array([1, 2, 3]), 9_007_199_254_740_993n]),
    );

    expect(request).toEqual({
      buffers: [new Uint8Array([1, 2, 3])],
      json: '["blob",{"$buffer":0},{"$integer":"9007199254740993"}]',
      operation: "blobWrite",
      bridgeContractId: CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
    });
  });

  test("passes repository reads as typed causal references", async () => {
    const { native, requests } = recordingNative();
    const binding = new ExpoStoreBinding(native);

    await binding.mergeEffectPageRead?.({
      table: "documents",
      rowId: "document-1",
      field: "body",
      epoch: 2,
      cursor: { createdTime: 11, effectId: "effect-1", cursor: "append-1" },
      limit: 32,
    });

    expect(requests).toEqual([
      {
        bridgeContractId: CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
        buffers: [],
        json: '[{"table":"documents","rowId":"document-1","field":"body","epoch":2,"cursor":{"createdTime":11,"effectId":"effect-1","cursor":"append-1"},"limit":32}]',
        operation: "mergeEffectPageRead",
      },
    ]);
  });

  test("passes refusal recovery requests as scoped causal references", async () => {
    const { native, requests } = recordingNative();
    const binding = new ExpoStoreBinding(native);

    await binding.mergeRefusalGet?.({
      table: "documents",
      rowId: "document-1",
      field: "body",
      id: { bytes: Uint8Array.of(4), key: "cg_refused" },
    });
    await binding.mergeRefusalList?.({
      table: "documents",
      rowId: "document-1",
      field: "body",
      limit: 1,
      cursor: "sealed",
    });
    await binding.mergeChangeList?.({
      table: "documents",
      rowId: "document-1",
      field: "body",
      limit: 1,
      cursor: "sealed-change",
    });
    await expect(
      binding.mergeRefusalRemove?.({
        table: "documents",
        rowId: "document-1",
        field: "body",
        id: { bytes: Uint8Array.of(4), key: "cg_refused" },
      }),
    ).resolves.toBe(true);

    expect(requests.map(({ operation, json }) => ({ operation, json }))).toEqual([
      {
        operation: "mergeRefusalGet",
        json: '[{"table":"documents","rowId":"document-1","field":"body","id":{"bytes":{"$buffer":0},"key":"cg_refused"}}]',
      },
      {
        operation: "mergeRefusalList",
        json: '[{"table":"documents","rowId":"document-1","field":"body","limit":1,"cursor":"sealed"}]',
      },
      {
        operation: "mergeChangeList",
        json: '[{"table":"documents","rowId":"document-1","field":"body","limit":1,"cursor":"sealed-change"}]',
      },
      {
        operation: "mergeRefusalRemove",
        json: '[{"table":"documents","rowId":"document-1","field":"body","id":{"bytes":{"$buffer":0},"key":"cg_refused"}}]',
      },
    ]);
  });

  test("preserves every special float bit pattern through JSON", () => {
    const request = decodeRequest(encodeRequest("commit", [Number.NaN, Infinity, -Infinity, -0]));
    expect(JSON.parse(request.json)).toEqual([
      { $float: "7ff8000000000000" },
      { $float: "7ff0000000000000" },
      { $float: "fff0000000000000" },
      { $float: "8000000000000000" },
    ]);
  });

  test("loads once and rejects missing or stale native modules", () => {
    const native = module();
    const resolve = vi.fn(() => native);
    const load = createNativeModuleLoader(resolve);

    expect(load()).toBe(native);
    expect(load()).toBe(native);
    expect(resolve).toHaveBeenCalledOnce();
    expect(() => createNativeModuleLoader(() => null)()).toThrow("not linked");
    expect(() => createNativeModuleLoader(() => module(`sha256:${"0".repeat(64)}`))()).toThrow(
      "does not match this JavaScript package",
    );
    expect(() =>
      createNativeModuleLoader(() => forged<NativeModule>({ apiVersion: () => 10 }))(),
    ).toThrow("missing bridgeContractId");
    expect(() =>
      createNativeModuleLoader(() => ({ ...module(), bridgeContractId: () => "not-a-contract" }))(),
    ).toThrow("invalid bridgeContractId");
    expect(() =>
      createNativeModuleLoader(() =>
        forged<NativeModule>({ ...module(), wireContractId: undefined }),
      )(),
    ).toThrow("missing wireContractId");
    expect(() =>
      createNativeModuleLoader(() => ({
        ...module(),
        wireContractId: () => `sha256:${"1".repeat(64)}`,
      }))(),
    ).toThrow("does not match this JavaScript package");
    expect(() =>
      createNativeModuleLoader(() =>
        forged<NativeModule>({ ...module(), storageBindingContractId: undefined }),
      )(),
    ).toThrow("missing storageBindingContractId");
    expect(() =>
      createNativeModuleLoader(() => ({
        ...module(),
        storageBindingContractId: () => `sha256:${"2".repeat(64)}`,
      }))(),
    ).toThrow("native storage does not match this JavaScript package");
    expect(() =>
      createNativeModuleLoader(() => forged<NativeModule>({ ...module(), open: undefined }))(),
    ).toThrow("missing open");
  });

  test("decodes response buffers and exact integers", () => {
    const bytes = response('{"bytes":{"$buffer":0},"sequence":{"$integer":"9007199254740993"}}', [
      new Uint8Array([4, 5, 6]),
    ]);

    expect(decodeResponse(bytes)).toEqual({
      bytes: new Uint8Array([4, 5, 6]),
      sequence: 9_007_199_254_740_993n,
    });
    expect(() => decodeResponse(Uint8Array.from([...bytes, 0]))).toThrow("trailing bytes");
  });

  test("installs the Hermes Web Crypto subset from Expo Crypto", async () => {
    const target: { crypto?: Crypto } = {};
    installExpoCrypto(target, {
      digest: async (_algorithm, data) => {
        const view =
          data instanceof ArrayBuffer
            ? new Uint8Array(data)
            : new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
        return Uint8Array.from(view, (byte) => byte ^ 0xff).buffer;
      },
      getRandomValues: <T extends ArrayBufferView>(value: T): T => {
        new Uint8Array(value.buffer, value.byteOffset, value.byteLength).fill(7);
        return value;
      },
      randomUUID: () => "00000000-0000-4000-8000-000000000000",
    });

    const random = new Uint8Array(3);
    expect(target.crypto?.getRandomValues(random)).toBe(random);
    expect(random).toEqual(new Uint8Array([7, 7, 7]));
    expect(target.crypto?.randomUUID()).toBe("00000000-0000-4000-8000-000000000000");
    await expect(
      target.crypto?.subtle.digest("SHA-256", new Uint8Array([0, 255])),
    ).resolves.toEqual(new Uint8Array([255, 0]).buffer);
  });

  test("adds missing crypto methods without replacing an existing provider", async () => {
    const encrypt = vi.fn();
    const existing = forged<Crypto>({
      getRandomValues: <T extends ArrayBufferView>(value: T): T => value,
      subtle: { encrypt },
    });
    const target = { crypto: existing };
    installExpoCrypto(target, {
      digest: async () => new ArrayBuffer(32),
      getRandomValues: <T extends Uint8Array>(value: T): T => value,
      randomUUID: () => "00000000-0000-4000-8000-000000000000",
    });

    expect(target.crypto).toBe(existing);
    expect(at(target.crypto.subtle, "encrypt")).toBe(encrypt);
    expect(target.crypto.randomUUID()).toBe("00000000-0000-4000-8000-000000000000");
    await expect(target.crypto.subtle.digest("SHA-256", new Uint8Array())).resolves.toHaveProperty(
      "byteLength",
      32,
    );
  });

  test("remote close unblocks an outstanding event wait", async () => {
    let finishNext: ((value: Uint8Array) => void) | undefined;
    let nextStarted: (() => void) | undefined;
    const waiting = new Promise<void>((resolve) => {
      nextStarted = resolve;
    });
    const operations: string[] = [];
    const native: NativeStoreObject = {
      call: async (bytes) => {
        const request = decodeRequest(bytes);
        operations.push(request.operation);
        if (request.operation === "remoteNext") {
          nextStarted?.();
          return await new Promise<Uint8Array>((resolve) => {
            finishNext = resolve;
          });
        }
        if (request.operation === "remoteClose") {
          finishNext?.(response("[]", []));
        }
        return response("null", []);
      },
      clockRead: () => 0,
      close: async () => undefined,
      release: () => undefined,
    };
    const binding = new ExpoStoreBinding(native);

    await binding.remoteStart({
      moduleGraphHash: "module",
      contractId: "sha256:test-contract",
      schemaHash: "schema",
      url: "https://example.convex.cloud",
    });
    await waiting;
    await binding.remoteClose();

    expect(operations).toEqual(["remoteStart", "remoteNext", "remoteClose"]);
  });

  test("remote close does not wait for an unresolved auth callback", async () => {
    let next = 0;
    const operations: string[] = [];
    const native: NativeStoreObject = {
      call: async (bytes) => {
        const request = decodeRequest(bytes);
        operations.push(request.operation);
        if (request.operation === "remoteNext" && next++ === 0) {
          return response('[{"kind":"auth","id":7,"forceRefreshToken":false}]', []);
        }
        return response(request.operation === "remoteNext" ? "[]" : "null", []);
      },
      clockRead: () => 0,
      close: async () => undefined,
      release: () => undefined,
    };
    const binding = new ExpoStoreBinding(native);
    let authStarted: (() => void) | undefined;
    const waiting = new Promise<void>((resolve) => {
      authStarted = resolve;
    });

    await binding.remoteStart({
      auth: async () => {
        authStarted?.();
        return await new Promise<string>(() => undefined);
      },
      moduleGraphHash: "module",
      contractId: "sha256:test-contract",
      schemaHash: "schema",
      url: "https://example.convex.cloud",
    });
    await waiting;
    await binding.remoteClose();

    expect(operations).toEqual(["remoteStart", "remoteNext", "remoteClose"]);
  });
});

function module(bridgeContractId: string = CURRENT_MOBILE_BRIDGE_CONTRACT_ID): NativeModule {
  return {
    bridgeContractId: () => bridgeContractId,
    storageBindingContractId: () => CURRENT_STORAGE_BINDING_CONTRACT_ID,
    wireContractId: () => CURRENT_WIRE_CONTRACT_ID,
    open: vi.fn(),
  };
}

function recordingNative(): {
  native: NativeStoreObject;
  requests: ReturnType<typeof decodeRequest>[];
} {
  const requests: ReturnType<typeof decodeRequest>[] = [];
  return {
    native: {
      call: async (bytes) => {
        const request = decodeRequest(bytes);
        requests.push(request);
        if (request.operation === "mergeRefusalRemove") return response("true", []);
        return response("null", []);
      },
      clockRead: () => 0,
      close: async () => undefined,
      release: () => undefined,
    },
    requests,
  };
}

function response(json: string, buffers: Uint8Array[]): Uint8Array {
  const bytes: number[] = [0x85];
  string(bytes, "ok");
  bytes.push(0xc3);
  string(bytes, "json");
  string(bytes, json);
  string(bytes, "buffers");
  bytes.push(0x90 | buffers.length);
  for (const buffer of buffers) {
    bytes.push(0xc4, buffer.length, ...buffer);
  }
  string(bytes, "error");
  bytes.push(0xc0);
  string(bytes, "bridgeContractId");
  string(bytes, CURRENT_MOBILE_BRIDGE_CONTRACT_ID);
  return Uint8Array.from(bytes);
}

function string(output: number[], value: string): void {
  const bytes = new TextEncoder().encode(value);
  if (bytes.length < 32) output.push(0xa0 | bytes.length);
  else output.push(0xd9, bytes.length);
  output.push(...bytes);
}
