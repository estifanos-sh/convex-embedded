import { describe, expect, test, vi } from "vitest";

import { decodeResponse, encodeRequest } from "../../src/expo/codec";
import { decodeRequest } from "../testkit/mobile";
import { ExpoCrypto } from "../../src/expo/crypto";
import { ExpoRuntime, type NativeModule, type NativeStoreObject } from "../../src/expo/runtime";
import { ExpoBinding } from "../../src/expo/store";
import { NativeStore } from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import { at, forged } from "../testkit/value";
import {
  CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
  CURRENT_WIRE_CONTRACT_ID,
} from "../../src/expo/contract";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";

const address = { table: "notes", rowId: "note-1", field: "body" };

describe("Expo native bridge", () => {
  test("carries manifest and materialized reads as their receiver paths", async () => {
    const requests: ReturnType<typeof decodeRequest>[] = [];
    const native: NativeStoreObject = {
      call: async (bytes) => {
        const request = decodeRequest(bytes);
        requests.push(request);
        if (request.operation === "merge.manifestRead")
          return response(
            JSON.stringify({
              ...address,
              kind: "text",
              epoch: 7,
              version: 9,
              frontier: { $buffer: 0 },
              acceptedFrontier: { $buffer: 1 },
              held: true,
            }),
            [new Uint8Array([1]), new Uint8Array([2])],
          );
        if (request.operation === "merge.fieldRead") return response('"0"', []);
        return response("null", []);
      },
      clockRead: () => 0,
      close: async () => undefined,
      release: () => undefined,
    };
    const store = new Store(new NativeStore(new ExpoBinding(native)));
    const requestJson = JSON.stringify({
      address: { kind: "text", ref: null },
      method: "position.capture",
      args: { index: "9007199254740993", affinity: "right" },
    });

    await expect(store.merge.manifest.read(address)).resolves.toMatchObject({
      epoch: 7,
      version: 9,
      held: true,
      frontier: new Uint8Array([1]),
    });
    await expect(store.merge.field(address).read(requestJson)).resolves.toBe("0");
    expect(requests.map(({ operation, json }) => ({ operation, json }))).toEqual([
      { operation: "merge.manifestRead", json: `[${JSON.stringify(address)}]` },
      { operation: "merge.fieldRead", json: JSON.stringify([address, requestJson]) },
    ]);
  });

  test("field author executes one opaque command plan", async () => {
    const operations: string[] = [];
    const native: NativeStoreObject = {
      call: async (bytes) => {
        const request = decodeRequest(bytes);
        operations.push(request.operation);
        if (request.operation === "merge.fieldAuthor")
          return response(
            '{"groupId":{"bytes":{"$buffer":0},"key":"cg_private"},"result":"{\\"id\\":{\\"bytes\\":[9],\\"key\\":\\"ci_write\\"}}","update":{"$buffer":1}}',
            [new Uint8Array([3]), new Uint8Array([4, 5])],
          );
        return response("null", []);
      },
      clockRead: () => 0,
      close: async () => undefined,
      release: () => undefined,
    };
    const executed = await new NativeStore(new ExpoBinding(native)).merge
      .field(address)
      .author("doc", '{"commands":[],"result":{"type":"null"}}');
    expect(executed).toEqual({
      groupId: { bytes: new Uint8Array([3]), key: "cg_private" },
      result: { id: { bytes: [9], key: "ci_write" } },
      update: new Uint8Array([4, 5]),
    });
    expect(operations).toEqual(["merge.fieldAuthor"]);
  });

  test("visibility encoding returns causal tokens and a private frame", async () => {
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
    const target = { bytes: new Uint8Array([9]), key: "cg_target" };

    await expect(
      new NativeStore(new ExpoBinding(native)).merge
        .field(address)
        .visibility("doc", target, false),
    ).resolves.toEqual({
      groupId: { bytes: new Uint8Array([1]), key: "cg_visibility" },
      operationId: { bytes: new Uint8Array([2]), key: "ci_visibility" },
      update: new Uint8Array([3, 4]),
    });
    expect(requests[0]?.operation).toBe("merge.fieldVisibility");
    expect(requests[0]?.json).toBe(
      JSON.stringify([
        { ...address, kind: "doc" },
        { bytes: { $buffer: 0 }, key: "cg_target" },
        false,
      ]),
    );
  });

  test("forwards durable setup completion through the exact-contract native bridge", async () => {
    const { native, requests } = recordingNative();

    await new ExpoBinding(native).migration().complete(7);

    expect(requests).toEqual([
      {
        bridgeContractId: CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
        buffers: [],
        json: "[7]",
        operation: "migration.complete",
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
    const migration = new ExpoBinding(native).migration();

    await expect(
      migration.policyWrite(7, JSON.stringify({ collectComplete: false, thresholds: [] })),
    ).resolves.toBe(false);
    await expect(
      migration.policyWrite(7, JSON.stringify({ collectComplete: true, thresholds: [] })),
    ).resolves.toBe(true);
  });

  test("encodes positional arguments, bytes, and exact integers", () => {
    const request = decodeRequest(
      encodeRequest("blob.write", ["blob", new Uint8Array([1, 2, 3]), 9_007_199_254_740_993n]),
    );

    expect(request).toEqual({
      buffers: [new Uint8Array([1, 2, 3])],
      json: '["blob",{"$buffer":0},{"$integer":"9007199254740993"}]',
      operation: "blob.write",
      bridgeContractId: CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
    });
  });

  test("passes repository reads as typed causal references", async () => {
    const { native, requests } = recordingNative();

    await new NativeStore(new ExpoBinding(native)).merge.effect.page.read({
      ...address,
      epoch: 2,
      cursor: { createdTime: 11, effectId: "effect-1", cursor: "append-1" },
      limit: 32,
    });

    expect(requests).toEqual([
      {
        bridgeContractId: CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
        buffers: [],
        json: '[{"table":"notes","rowId":"note-1","field":"body","epoch":2,"cursor":{"createdTime":11,"effectId":"effect-1","cursor":"append-1"},"limit":32}]',
        operation: "merge.effectPageRead",
      },
    ]);
  });

  test("passes change journal pages as bounded cursor reads", async () => {
    const { native, requests } = recordingNative();

    await new NativeStore(new ExpoBinding(native)).merge.change.list(address, {
      limit: 1,
      cursor: "sealed-change",
    });

    expect(requests.map(({ operation, json }) => ({ operation, json }))).toEqual([
      {
        operation: "merge.changeList",
        json: '[{"table":"notes","rowId":"note-1","field":"body","limit":1,"cursor":"sealed-change"}]',
      },
    ]);
  });

  test("commits a one-document write as a batch: the bridge has no fast path", async () => {
    const { native, requests } = recordingNative();
    const store = new NativeStore(new ExpoBinding(native));

    await expect(
      store.doc.commit(
        {
          fresh: true,
          docWrite: {
            table: "notes",
            id: "note-1",
            data: { title: "t" },
            cols: {},
            creationTime: 1,
          },
        },
        { changes: "omit", mutation: "none", source: "local" },
      ),
    ).resolves.toEqual({ changedTables: ["notes"], changes: [], commitSeq: 1 });
    expect(requests.map(({ operation }) => operation)).toEqual(["commit"]);
    expect(JSON.parse(requests[0]?.json ?? "")).toMatchObject([
      {
        docWrites: [{ table: "notes", id: "note-1", data: '{"title":"t"}' }],
        freshIds: [{ id: "note-1" }],
      },
      { includeChanges: false, source: "local" },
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

  test("admits the linked module and rejects a missing or stale one", async () => {
    const opened: string[] = [];
    const native = module();
    native.open = async (path, selectorKey, defaultIdentityKey) => {
      opened.push(path, selectorKey, defaultIdentityKey);
      return {
        call: async () => response("null", []),
        clockRead: () => 0,
        close: async () => undefined,
        release: () => undefined,
      };
    };
    const runtime = ExpoRuntime.open(native);

    await expect(runtime.store("app.sqlite3")).resolves.toBeInstanceOf(Store);
    expect(opened).toEqual(["app.sqlite3", "app.sqlite3", "unauthenticated"]);
    expect(() => ExpoRuntime.open(null)).toThrow("not linked");
    expect(() => ExpoRuntime.open(module(`sha256:${"0".repeat(64)}`))).toThrow(
      "does not match this JavaScript package",
    );
    expect(() => ExpoRuntime.open(forged<NativeModule>({ apiVersion: () => 10 }))).toThrow(
      "missing bridgeContractId",
    );
    expect(() =>
      ExpoRuntime.open({ ...module(), bridgeContractId: () => "not-a-contract" }),
    ).toThrow("invalid bridgeContractId");
    expect(() =>
      ExpoRuntime.open(forged<NativeModule>({ ...module(), wireContractId: undefined })),
    ).toThrow("missing wireContractId");
    expect(() =>
      ExpoRuntime.open({ ...module(), wireContractId: () => `sha256:${"1".repeat(64)}` }),
    ).toThrow("does not match this JavaScript package");
    expect(() =>
      ExpoRuntime.open(forged<NativeModule>({ ...module(), storageBindingContractId: undefined })),
    ).toThrow("missing storageBindingContractId");
    expect(() =>
      ExpoRuntime.open({
        ...module(),
        storageBindingContractId: () => `sha256:${"2".repeat(64)}`,
      }),
    ).toThrow("native storage does not match this JavaScript package");
    expect(() => ExpoRuntime.open(forged<NativeModule>({ ...module(), open: undefined }))).toThrow(
      "missing open",
    );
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
    ExpoCrypto.open(target, {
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
    ExpoCrypto.open(target, {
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
        if (request.operation === "remote.next") {
          nextStarted?.();
          return await new Promise<Uint8Array>((resolve) => {
            finishNext = resolve;
          });
        }
        if (request.operation === "remote.close") {
          finishNext?.(response("[]", []));
        }
        return response("null", []);
      },
      clockRead: () => 0,
      close: async () => undefined,
      release: () => undefined,
    };
    const remote = new ExpoBinding(native).remote();

    await remote.start({
      moduleGraphHash: "module",
      contractId: "sha256:test-contract",
      schemaHash: "schema",
      url: "https://example.convex.cloud",
    });
    await waiting;
    await remote.close();

    expect(operations).toEqual(["remote.start", "remote.next", "remote.close"]);
  });

  test("remote close does not wait for an unresolved auth callback", async () => {
    let next = 0;
    const operations: string[] = [];
    const native: NativeStoreObject = {
      call: async (bytes) => {
        const request = decodeRequest(bytes);
        operations.push(request.operation);
        if (request.operation === "remote.next" && next++ === 0) {
          return response('[{"kind":"auth","id":7,"forceRefreshToken":false}]', []);
        }
        return response(request.operation === "remote.next" ? "[]" : "null", []);
      },
      clockRead: () => 0,
      close: async () => undefined,
      release: () => undefined,
    };
    const remote = new ExpoBinding(native).remote();
    let authStarted: (() => void) | undefined;
    const waiting = new Promise<void>((resolve) => {
      authStarted = resolve;
    });

    await remote.start({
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
    await remote.close();

    expect(operations).toEqual(["remote.start", "remote.next", "remote.close"]);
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
        if (request.operation === "commit")
          return response('{"changedTables":["notes"],"changes":[],"commitSeq":1}', []);
        if (request.operation === "merge.effectPageRead")
          return response('{"entries":[],"isDone":true}', []);
        if (request.operation === "merge.changeList")
          return response('{"page":[],"isDone":true,"continueCursor":""}', []);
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
