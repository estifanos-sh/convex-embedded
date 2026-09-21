import {
  messageSchema as schema,
  messages as messageFunctions,
  sendMessage as send,
  listMessages as list,
} from "../testkit/messages";
import { rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, describe, expect, test } from "bun:test";

import { ConvexEmbeddedClient } from "../../src/bun";
import { BunArtifact } from "../../src/bun/artifact";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { StorageArtifact } from "../../src/storage/artifact";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";

const modules = { messages: messageFunctions };

const paths: string[] = [];

afterAll(() => {
  for (const path of paths) {
    for (const file of [path, `${path}-wal`, `${path}-shm`, `${path}.owner`]) {
      rmSync(file, { force: true });
    }
  }
});

function databasePath(name: string): string {
  const path = join(tmpdir(), `convex-embedded-bun-${name}-${process.pid}.db`);
  for (const file of [path, `${path}-wal`, `${path}-shm`, `${path}.owner`]) {
    rmSync(file, { force: true });
  }
  paths.push(path);
  return path;
}

describe("Bun native artifact", () => {
  test("loads an addon speaking both compiled-in contracts", () => {
    const native = new BunArtifact().open().module;
    expect(native.bindingContractId()).toBe(CURRENT_STORAGE_BINDING_CONTRACT_ID);
    expect(native.contractId()).toBe(CURRENT_WIRE_CONTRACT_ID);
    expect(typeof native.Store.open).toBe("function");
  });

  test("names the published addon package for each target", () => {
    expect(new BunArtifact({ platform: "darwin", arch: "arm64" }).target).toBe("darwin-arm64");
    expect(new BunArtifact({ platform: "linux", arch: "x64" }).target).toBe("linux-x64-gnu");
    expect(new BunArtifact({ platform: "win32", arch: "x64" }).target).toBe("win32-x64");
  });

  test("accepts only an absolute .node override", () => {
    const candidates = (explicit: string) => new BunArtifact({ explicit }).candidates;
    expect(candidates("/opt/convex-embedded.node")).toEqual(["/opt/convex-embedded.node"]);
    expect(candidates("C:\\addons\\convex-embedded.node")).toEqual([
      "C:\\addons\\convex-embedded.node",
    ]);
    expect(() => candidates("./convex-embedded.node")).toThrow("absolute path");
    expect(() => candidates("/opt/convex-embedded.dylib")).toThrow("absolute path");
  });

  test("refuses a module that does not speak the storage binding contract", () => {
    expect(() =>
      StorageArtifact.decode(
        { Store: { open: () => undefined }, contractId: () => CURRENT_WIRE_CONTRACT_ID },
        "probe",
      ),
    ).toThrow("did not export bindingContractId");
    expect(() =>
      StorageArtifact.decode(
        {
          Store: { open: () => undefined },
          bindingContractId: () => "sha256:stale",
          contractId: () => CURRENT_WIRE_CONTRACT_ID,
        },
        "probe",
      ),
    ).toThrow("binding contract mismatch");
    expect(() =>
      StorageArtifact.decode(
        {
          Store: { open: () => undefined },
          bindingContractId: () => CURRENT_STORAGE_BINDING_CONTRACT_ID,
          contractId: () => "sha256:stale",
        },
        "probe",
      ),
    ).toThrow("wire contract mismatch");
    expect(() =>
      StorageArtifact.decode(
        {
          bindingContractId: () => CURRENT_STORAGE_BINDING_CONTRACT_ID,
          contractId: () => CURRENT_WIRE_CONTRACT_ID,
        },
        "probe",
      ),
    ).toThrow("did not export Store.open");
  });
});

describe("Bun threadsafe function crossings", () => {
  test("resolves and rejects promises posted from the storage thread", async () => {
    const native = new BunArtifact().open().module;
    const store = (await native.Store.open(
      databasePath("tsfn"),
      "selector",
      "unauthenticated",
    )) as {
      clockRead(): number;
      close(): Promise<void>;
      docCountRead(spec: { table: string }): Promise<number | null>;
      leaderFenceWrite(): Promise<string>;
    };
    // `Store.open` and every method below resolve on the JS thread from napi-rs's tokio runtime,
    // which is the threadsafe-function path the whole engine depends on.
    expect(typeof store.clockRead()).toBe("number");
    await expect(store.leaderFenceWrite()).rejects.toThrow();
    await store.close();
  });

  test("keeps concurrent crossings in flight without dropping one", async () => {
    const path = databasePath("concurrent");
    const client = new ConvexEmbeddedClient({ modules, path, schema });
    await client.open();
    const ids = await Promise.all(
      Array.from({ length: 64 }, (_unused, index) =>
        client.mutation(send, { body: `row-${index}`, channel: "general" }),
      ),
    );
    expect(new Set(ids).size).toBe(64);
    expect((await client.query(list, { channel: "general" })).length).toBe(64);
    await client.close();
  });
});

describe("ConvexEmbeddedClient", () => {
  test("runs mutations and queries and persists across opens", async () => {
    const path = databasePath("lifecycle");
    const first = new ConvexEmbeddedClient({ modules, path, schema });
    await first.open();
    await first.mutation(send, { body: "hello", channel: "general" });
    expect((await first.query(list, { channel: "general" })).map((row) => row.body)).toEqual([
      "hello",
    ]);
    await first.close();

    const second = new ConvexEmbeddedClient({ modules, path, schema });
    await second.open();
    expect((await second.query(list, { channel: "general" })).map((row) => row.body)).toEqual([
      "hello",
    ]);
    await second.close();
  });

  test("accepts an addon the application required itself", async () => {
    const path = databasePath("native-option");
    const client = new ConvexEmbeddedClient({
      modules,
      native: new BunArtifact().open(),
      path,
      schema,
    });
    await client.open();
    await client.mutation(send, { body: "supplied", channel: "general" });
    expect((await client.query(list, { channel: "general" })).length).toBe(1);
    await client.close();
  });

  test("rejects an addon that does not speak the compiled-in contracts", () => {
    expect(
      () =>
        new ConvexEmbeddedClient({
          modules,
          native: { Store: { open: () => undefined }, contractId: () => CURRENT_WIRE_CONTRACT_ID },
          path: databasePath("native-refused"),
          schema,
        }),
    ).toThrow("did not export bindingContractId");
  });
});
