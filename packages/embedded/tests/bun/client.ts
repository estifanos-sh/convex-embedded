import {
  messageSchema as schema,
  messages as messageFunctions,
  sendMessage as send,
  listMessages as list,
} from "../testkit/messages";
import { rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, describe, expect, test } from "bun:test";

import { ConvexEmbeddedClient } from "../../src/bun";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Artifact, type ArtifactHost } from "../../src/storage/artifact";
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

const host: ArtifactHost = {
  platform: process.platform,
  arch: process.arch,
  explicit: process.env.CONVEX_EMBEDDED_NATIVE,
  require: createRequire(import.meta.url),
  trace: () => undefined,
};

describe("Bun native artifact", () => {
  test("loads an addon speaking both compiled-in contracts", () => {
    const native = Artifact.open(host).module;
    expect(native.bindingContractId()).toBe(CURRENT_STORAGE_BINDING_CONTRACT_ID);
    expect(native.contractId()).toBe(CURRENT_WIRE_CONTRACT_ID);
    expect(typeof native.Store.open).toBe("function");
  });

  test("accepts only an absolute .node override", () => {
    const named = (explicit: string) => Artifact.open({ ...host, explicit });
    expect(() => named("./convex-embedded.node")).toThrow("absolute path");
    expect(() => named("/opt/convex-embedded.dylib")).toThrow("absolute path");
    expect(() => named("/opt/missing/convex-embedded.node")).toThrow("Cannot find module");
  });

  test("refuses a module that does not speak the storage binding contract", () => {
    expect(() =>
      Artifact.decode(
        { Store: { open: () => undefined }, contractId: () => CURRENT_WIRE_CONTRACT_ID },
        "probe",
      ),
    ).toThrow("did not export bindingContractId");
    expect(() =>
      Artifact.decode(
        {
          Store: { open: () => undefined },
          bindingContractId: () => "sha256:stale",
          contractId: () => CURRENT_WIRE_CONTRACT_ID,
        },
        "probe",
      ),
    ).toThrow("binding contract mismatch");
    expect(() =>
      Artifact.decode(
        {
          Store: { open: () => undefined },
          bindingContractId: () => CURRENT_STORAGE_BINDING_CONTRACT_ID,
          contractId: () => "sha256:stale",
        },
        "probe",
      ),
    ).toThrow("wire contract mismatch");
    expect(() =>
      Artifact.decode(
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
    const native = Artifact.open(host).module;
    const store = (await native.Store.open(
      databasePath("tsfn"),
      "selector",
      "unauthenticated",
    )) as {
      clock(): { read(): number };
      close(): Promise<void>;
      fence(): { write(): Promise<string> };
    };
    // `Store.open` and every method below resolve on the JS thread from napi-rs's tokio runtime,
    // which is the threadsafe-function path the whole engine depends on.
    expect(typeof store.clock().read()).toBe("number");
    await expect(store.fence().write()).rejects.toThrow();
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
      native: Artifact.open(host).module,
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
