import { describe, expect, test, vi } from "vitest";

import { decodeRequest } from "../testkit/mobile";
import { ExpoCrypto } from "../../src/expo/crypto";
import { ExpoRuntime, type NativeModule, type NativeStoreObject } from "../../src/expo/runtime";
import { ExpoBinding } from "../../src/expo/store";
import { Store } from "../../src/storage/store";
import { at, forged } from "../testkit/value";
import {
  CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
  CURRENT_WIRE_CONTRACT_ID,
} from "../../src/expo/contract";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";

describe("Expo native bridge", () => {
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

function response(json: string, buffers: Uint8Array[]): Uint8Array {
  return new TextEncoder().encode(
    JSON.stringify({
      ok: true,
      json,
      buffers: buffers.map((buffer) => Buffer.from(buffer).toString("base64")),
      error: null,
      bridgeContractId: CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
    }),
  );
}
