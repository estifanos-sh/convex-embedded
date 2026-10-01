import { describe, expect, test, vi } from "vitest";

import { ExpoCrypto } from "../../src/expo/crypto";
import { ExpoRuntime, type NativeModule, type NativeStoreObject } from "../../src/expo/runtime";
import { ExpoBinding } from "../../src/expo/store";
import { Codec, type Operations } from "../../src/storage/call";
import { Host } from "../../src/storage/host";
import { NativeStore } from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import { Writer } from "../../src/storage/writer";
import { at, forged } from "../testkit/value";
import {
  CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
  CURRENT_WIRE_CONTRACT_ID,
} from "../../src/expo/contract";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";

const address = { table: "notes", rowId: "note-1", field: "body" };

/** A reply answering `value` as the declared type `name`. */
function reply<K extends Parameters<typeof Codec.encode>[0]>(
  name: K,
  value: Parameters<typeof Codec.encode<K>>[1],
): Uint8Array {
  return Uint8Array.of(0, ...Codec.encode(name, value));
}

const DONE = Uint8Array.of(0);
const TRUE = Uint8Array.of(0, 1);
const FALSE = Uint8Array.of(0, 0);

/** A bridge answering each call by its path, recording every call it carried. */
function bridge(
  answers: Partial<
    Record<keyof Operations, (request: Uint8Array) => Promise<Uint8Array> | Uint8Array>
  >,
): {
  native: NativeStoreObject;
  calls: Uint8Array[];
} {
  const calls: Uint8Array[] = [];
  return {
    native: {
      call: async (request) => {
        calls.push(request);
        const path = Codec.path(request);
        const answer = path === undefined ? undefined : answers[path];
        return answer === undefined ? DONE : await answer(request);
      },
      clockRead: () => 0,
      close: async () => undefined,
      release: () => undefined,
    },
    calls,
  };
}

const store = (native: NativeStoreObject) => {
  const host = new Host();
  return new NativeStore(new ExpoBinding(native, host), host);
};

describe("Expo native bridge", () => {
  test("carries each read as the encoded call of its receiver path", async () => {
    const { native, calls } = bridge({
      "merge.manifestRead": () =>
        Uint8Array.of(
          0,
          1,
          ...Codec.encode("Manifest", {
            ...address,
            kind: "text",
            epoch: 7,
            version: 9,
            frontier: new Uint8Array([1]),
            acceptedFrontier: new Uint8Array([2]),
            held: true,
          }),
        ),
      "merge.fieldReadBatch": () =>
        Uint8Array.of(0, 1, ...Codec.encode("ReadAnswer", { kind: "value", value: "0" }).slice()),
    });
    const opened = store(native);
    const requestJson = '{"address":{"kind":"text","ref":null},"method":"get","args":{}}';

    await expect(opened.merge.manifest.read(address)).resolves.toMatchObject({
      epoch: 7,
      version: 9,
      held: true,
      frontier: new Uint8Array([1]),
    });
    await expect(opened.merge.field(address).read([requestJson])).resolves.toEqual([
      { value: "0" },
    ]);
    expect(calls).toEqual([
      Codec.call("merge.manifestRead", [address]),
      Codec.call("merge.fieldReadBatch", [address, [requestJson]]),
    ]);
  });

  test("the field writer answers the group it authors next and the scope it names", async () => {
    const group = new Uint8Array(24).fill(3);
    const lineage = new Uint8Array(32).fill(7);
    const { native, calls } = bridge({
      "merge.fieldWriter": () => reply("FieldWriter", { group, lineage, epoch: 2 }),
    });
    await expect(store(native).merge.writer.read(address, "doc")).resolves.toEqual({
      group,
      lineage,
      epoch: 2,
    });
    expect(calls).toEqual([Codec.call("merge.fieldWriter", [{ ...address, kind: "doc" }])]);
  });

  test("sends the durability fence over the WAL receiver and propagates a sync error", async () => {
    const { native, calls } = bridge({});
    await store(native).wal.fence.write();
    expect(calls).toEqual([Codec.call("wal.fenceWrite", [])]);

    const failed = bridge({
      "wal.fenceWrite": () => Writer.failure(new Error("native WAL sync failed")),
    });
    await expect(store(failed.native).wal.fence.write()).rejects.toThrow("native WAL sync failed");
  });

  test("preserves bounded queue-policy completion booleans", async () => {
    const { native } = bridge({
      "migration.policyWrite": (request) =>
        new TextDecoder().decode(request).includes("false") ? FALSE : TRUE,
    });
    const migration = new ExpoBinding(native, new Host()).migration();
    await expect(
      migration.policyWrite(7, JSON.stringify({ collectComplete: false, thresholds: [] })),
    ).resolves.toBe(false);
    await expect(
      migration.policyWrite(7, JSON.stringify({ collectComplete: true, thresholds: [] })),
    ).resolves.toBe(true);
  });

  test("commits a one-document write through the one-document call", async () => {
    const { native, calls } = bridge({ "doc.commit": () => Uint8Array.of(0, 2) });
    await expect(
      store(native).doc.commit(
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
    expect(calls.map((call) => Codec.path(call))).toEqual(["doc.commit"]);
  });

  test("admits the linked module and rejects a missing or stale one", async () => {
    const opened: string[] = [];
    const native = module();
    native.open = async (path, selectorKey, defaultIdentityKey) => {
      opened.push(path, selectorKey, defaultIdentityKey);
      return {
        call: async () => Uint8Array.of(0),
        clockRead: () => 0,
        close: async () => undefined,
        release: () => undefined,
      };
    };
    const runtime = ExpoRuntime.open(native);

    await expect(runtime.store("app.sqlite3")).resolves.toBeInstanceOf(Store);
    expect(opened).toEqual(["app.sqlite3", "app.sqlite3", "unauthenticated"]);
    expect(() => ExpoRuntime.open(null)).toThrow(
      expect.objectContaining({ code: "EMBEDDED_RUNTIME" }),
    );
    expect(() => ExpoRuntime.open(module(`sha256:${"0".repeat(64)}`))).toThrow(
      expect.objectContaining({ code: "EMBEDDED_RUNTIME" }),
    );
    expect(() => ExpoRuntime.open(forged<NativeModule>({ apiVersion: () => 10 }))).toThrow(
      expect.objectContaining({ code: "EMBEDDED_RUNTIME" }),
    );
    expect(() =>
      ExpoRuntime.open({ ...module(), bridgeContractId: () => "not-a-contract" }),
    ).toThrow(expect.objectContaining({ code: "EMBEDDED_RUNTIME" }));
    expect(() =>
      ExpoRuntime.open(forged<NativeModule>({ ...module(), wireContractId: undefined })),
    ).toThrow(expect.objectContaining({ code: "EMBEDDED_RUNTIME" }));
    expect(() =>
      ExpoRuntime.open({ ...module(), wireContractId: () => `sha256:${"1".repeat(64)}` }),
    ).toThrow(expect.objectContaining({ code: "EMBEDDED_RUNTIME" }));
    expect(() =>
      ExpoRuntime.open(forged<NativeModule>({ ...module(), storageBindingContractId: undefined })),
    ).toThrow(expect.objectContaining({ code: "EMBEDDED_RUNTIME" }));
    expect(() =>
      ExpoRuntime.open({
        ...module(),
        storageBindingContractId: () => `sha256:${"2".repeat(64)}`,
      }),
    ).toThrow(expect.objectContaining({ code: "EMBEDDED_RUNTIME" }));
    expect(() => ExpoRuntime.open(forged<NativeModule>({ ...module(), open: undefined }))).toThrow(
      expect.objectContaining({ code: "EMBEDDED_RUNTIME" }),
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

  test("the Expo bridge answers misuse with typed codes", async () => {
    const target: { crypto?: Crypto } = {};
    ExpoCrypto.open(target, {
      digest: async () => new ArrayBuffer(32),
      getRandomValues: <T extends Uint8Array>(value: T): T => value,
      randomUUID: () => "00000000-0000-4000-8000-000000000000",
    });
    await expect(target.crypto?.subtle.digest("SHA-1", new Uint8Array())).rejects.toThrow(
      expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
    );

    const { native } = bridge({});
    const binding = new ExpoBinding(native, new Host());
    const options = {
      moduleGraphHash: "module",
      contractId: "sha256:test-contract",
      schemaHash: "schema",
      url: "https://example.convex.cloud",
    };
    await binding.remote().start(options);
    await expect(binding.remote().start(options)).rejects.toThrow(
      expect.objectContaining({ code: "EMBEDDED_INVARIANT" }),
    );
    await binding.close();
    expect(() => binding.clock().read()).toThrow(
      expect.objectContaining({ code: "EMBEDDED_CLOSED" }),
    );
  });

  test("remote close unblocks an outstanding call wait", async () => {
    let finishNext: ((value: Uint8Array) => void) | undefined;
    let nextStarted: (() => void) | undefined;
    const waiting = new Promise<void>((resolve) => {
      nextStarted = resolve;
    });
    const { native, calls } = bridge({
      "remote.next": () => {
        nextStarted?.();
        return new Promise<Uint8Array>((resolve) => {
          finishNext = resolve;
        });
      },
      "remote.close": () => {
        finishNext?.(Uint8Array.of(0, 0));
        return DONE;
      },
    });
    const remote = new ExpoBinding(native, new Host()).remote();

    await remote.start({
      moduleGraphHash: "module",
      contractId: "sha256:test-contract",
      schemaHash: "schema",
      url: "https://example.convex.cloud",
    });
    await waiting;
    await remote.close();

    expect(calls.map((call) => Codec.path(call))).toEqual([
      "remote.start",
      "remote.next",
      "remote.close",
    ]);
  });

  test("a posted host call is dispatched and never answered", async () => {
    let next = 0;
    let finishNext: ((value: Uint8Array) => void) | undefined;
    let secondNext: (() => void) | undefined;
    const polled = new Promise<void>((resolve) => {
      secondNext = resolve;
    });
    const wake = Codec.host("armWake", [5]);
    const { native, calls } = bridge({
      "remote.next": () => {
        if (next++ === 0)
          return Uint8Array.of(0, 1, ...Codec.encode("HostRequest", { call: wake }));
        secondNext?.();
        return new Promise<Uint8Array>((resolve) => {
          finishNext = resolve;
        });
      },
      "remote.close": () => {
        finishNext?.(Uint8Array.of(0, 0));
        return DONE;
      },
    });
    const host = new Host();
    const armed: number[] = [];
    host.armWake = (delayMs: number) => {
      armed.push(delayMs);
    };
    const remote = new ExpoBinding(native, host).remote();

    await remote.start({
      moduleGraphHash: "module",
      contractId: "sha256:test-contract",
      schemaHash: "schema",
      url: "https://example.convex.cloud",
    });
    await polled;
    await remote.close();

    expect(armed).toEqual([5]);
    expect(calls.map((call) => Codec.path(call))).toEqual([
      "remote.start",
      "remote.next",
      "remote.next",
      "remote.close",
    ]);
  });

  test("remote close does not wait for an unresolved auth call", async () => {
    let next = 0;
    let finishNext: ((value: Uint8Array) => void) | undefined;
    const auth = Codec.host("auth", [false]);
    const { native, calls } = bridge({
      "remote.next": () =>
        next++ === 0
          ? Uint8Array.of(0, 1, ...Codec.encode("HostRequest", { id: 7, call: auth }))
          : new Promise<Uint8Array>((resolve) => {
              finishNext = resolve;
            }),
      "remote.close": () => {
        finishNext?.(Uint8Array.of(0, 0));
        return DONE;
      },
    });
    const host = new Host();
    const remote = new ExpoBinding(native, host).remote();
    let authStarted: (() => void) | undefined;
    const waiting = new Promise<void>((resolve) => {
      authStarted = resolve;
    });
    host.start({
      auth: async () => {
        authStarted?.();
        return await new Promise<string>(() => undefined);
      },
      moduleGraphHash: "module",
      contractId: "sha256:test-contract",
      schemaHash: "schema",
      url: "https://example.convex.cloud",
    });

    await remote.start({
      moduleGraphHash: "module",
      contractId: "sha256:test-contract",
      schemaHash: "schema",
      url: "https://example.convex.cloud",
      auth: true,
    });
    await waiting;
    await remote.close();

    expect(calls.map((call) => Codec.path(call))).toEqual([
      "remote.start",
      "remote.next",
      "remote.next",
      "remote.close",
    ]);
  });
});

function module(bridgeContractId: string = CURRENT_MOBILE_BRIDGE_CONTRACT_ID): NativeModule {
  return {
    bridgeContractId: () => bridgeContractId,
    storageBindingContractId: () => CURRENT_STORAGE_BINDING_CONTRACT_ID,
    wireContractId: () => CURRENT_WIRE_CONTRACT_ID,
    open: vi.fn(),
    delete: vi.fn(),
  };
}
