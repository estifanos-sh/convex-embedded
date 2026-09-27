import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";
import { expect, test } from "vitest";

import type { DocFieldCapability } from "@estifanos-sh/convex-embedded/server";
import type { DocHandle } from "@estifanos-sh/convex-embedded/browser";
import { PagedWorkers } from "./harness/paged-workers";

const create = makeFunctionReference<"mutation", { title: string }, string>("documents:create");
const get = makeFunctionReference<
  "query",
  { id: string },
  {
    body: DocFieldCapability<{ body?: Value }>;
    title: string;
  }
>("documents:get");
const body = makeFunctionReference<"query", { id: string }, DocFieldCapability<{ body?: Value }>>(
  "documents:body",
);
const apply = makeFunctionReference<"mutation", { id: string; update: ArrayBuffer }, null>(
  "documents:updateBody",
);
const refuse = makeFunctionReference<"mutation", { id: string; update: ArrayBuffer }, null>(
  "documents:bodyRefuse",
);
const GROUP_BYTES = 32 * 1024;

for (const bytes of [32 * 1024, 1024 * 1024, 4 * 1024 * 1024]) {
  test(`certifies exact ${bytes} byte paged author, follower, rollback, retry, and reopen`, async () => {
    localStorage.setItem("convex-embedded.storageId", `paged-${bytes}-${crypto.randomUUID()}`);
    const NativeWorker = Worker;
    const nativePostMessage = Object.getOwnPropertyDescriptor(
      Worker.prototype,
      "postMessage",
    )?.value;
    const telemetry = new PagedWorkers();
    const resources: { close(): Promise<void> }[] = [];
    const stops: (() => void)[] = [];
    try {
      const { embeddedSchema } = await import("virtual:convex-embedded");
      expect(
        embeddedSchema.runtimeStoreSchema.tables.find((table) => table.name === "documents")
          ?.mergeFields,
      ).toMatchObject([{ field: "body", paged: true }]);
      const { ConvexEmbeddedClient } = await import("@estifanos-sh/convex-embedded/browser");
      let client = new ConvexEmbeddedClient();
      resources.push(client);
      await step("writer open", client.open());
      expect(client.connection.get().local).toMatchObject({
        status: "ready",
        persistence: "durable",
      });
      console.info("paged stage", bytes, "open");
      const initial = await telemetry.read();
      expect(initial.some((sample) => sample.committedKiB > 0)).toBe(true);
      const id = await step("create", client.mutation(create, { title: "paged" }));
      expect(await step("initial row", client.query(get, { id }))).toMatchObject({
        body: { kind: "docField" },
      });
      const row = client.watch(get, { id });
      let rowUpdates = 0;
      stops.push(
        row.onUpdate(() => {
          rowUpdates += 1;
        }),
      );
      await until(() => row.localQueryResult() !== undefined);
      const before = rowUpdates;

      const field = await step(
        "field open",
        client.doc({ mutation: apply, args: { id }, query: body }),
      );
      resources.push(field);
      const follower = new ConvexEmbeddedClient();
      resources.push(follower);
      await step("follower open", follower.open());
      const reading = await step(
        "follower field",
        follower.doc({ mutation: apply, args: { id }, query: body }),
      );
      resources.push(reading);
      let changes = 0;
      stops.push(
        reading.change.subscribe({
          listener: () => {
            changes += 1;
          },
        }),
      );
      const receipt = await field.author((group) => {
        const text = group.text();
        group.map.assign({ target: group.root, key: "body", value: text });
        return { text };
      });
      const authorMs: number[] = [];
      const chunks: string[] = [];
      for (let index = 0; index < bytes / GROUP_BYTES; index += 1) {
        const chunk = String.fromCharCode(65 + (index % 26)).repeat(GROUP_BYTES);
        chunks.push(chunk);
        const started = performance.now();
        await field.author((group) => {
          group.text.insert({ target: receipt.result.text, at: { type: "end" }, text: chunk });
          return null;
        });
        authorMs.push(performance.now() - started);
        await telemetry.read();
        if ((index + 1) % 8 === 0) console.info("paged stage", bytes, index + 1, telemetry.peakKiB);
      }
      await field.flush();
      const expected = chunks.join("");
      expect(new TextEncoder().encode(expected).byteLength).toBe(bytes);
      const authored = await read(field, expected);
      console.info("paged stage", bytes, "read", authored);
      const followed = await read(reading, expected);
      await until(() => changes > 0);
      expect(rowUpdates).toBe(before);
      const ordinary = await client.query(get, { id });
      expect(ordinary.body).toEqual({
        kind: "docField",
        table: "documents",
        rowId: id,
        field: "body",
      });
      expect(JSON.stringify(ordinary).length).toBeLessThan(1024);

      const refusing = await client.doc({ mutation: refuse, args: { id }, query: body });
      resources.push(refusing);
      await expect(
        refusing.author((group) => {
          group.text.insert({ target: receipt.result.text, at: { type: "end" }, text: "REFUSED" });
          return null;
        }),
      ).rejects.toThrow("paged rollback probe");
      const afterRefusal = await telemetry.read();
      await read(field, expected);
      await read(reading, expected);
      const retryStarted = performance.now();
      await field.author((group) => {
        group.text.insert({ target: receipt.result.text, at: { type: "end" }, text: "!" });
        return null;
      });
      const retryMs = performance.now() - retryStarted;
      await read(reading, `${expected}!`);
      expect(rowUpdates).toBe(before);
      const beforeClose = await telemetry.read();

      for (const stop of stops.splice(0)) stop();
      await refusing.close();
      await reading.close();
      await follower.close();
      await field.close();
      await client.close();
      client = new ConvexEmbeddedClient();
      resources.push(client);
      const reopenedAt = performance.now();
      await client.open();
      expect(client.connection.get().local).toMatchObject({
        status: "ready",
        persistence: "durable",
      });
      const reopened = await client.doc({ mutation: apply, args: { id }, query: body });
      resources.push(reopened);
      const reopenedRead = await read(reopened, `${expected}!`);
      const reopenMs = performance.now() - reopenedAt;
      const afterReopen = await telemetry.read();
      const memory = [...initial, ...beforeClose, ...afterReopen].filter(
        (sample) => sample.committedKiB > 0,
      );
      expect(memory.every((sample) => sample.maximumKiB >= sample.committedKiB)).toBe(true);
      expect(memory.every((sample) => sample.largestString <= 256 * 1024)).toBe(true);
      expect(telemetry.peakKiB).toBeLessThanOrEqual(512 * 1024);
      console.info(
        "paged field certification",
        JSON.stringify({
          bytes,
          groupBytes: GROUP_BYTES,
          groups: chunks.length,
          authorMs,
          authored,
          followed,
          reopenedRead,
          changes,
          rowUpdates,
          retryMs,
          reopenMs,
          afterRefusal,
          memory,
          peakCommittedKiB: telemetry.peakKiB,
          evidence: "local packaged WASM; follower shares durable storage; no hosted replication",
        }),
      );
    } finally {
      for (const stop of stops) stop();
      for (const resource of resources.reverse())
        await step("cleanup", resource.close()).catch(() => undefined);
      telemetry.close();
      expect(Worker).toBe(NativeWorker);
      expect(Object.getOwnPropertyDescriptor(Worker.prototype, "postMessage")?.value).toBe(
        nativePostMessage,
      );
    }
  });
}

async function read(
  field: DocHandle<Value>,
  expected: string,
): Promise<{ pages: number; ms: number }> {
  const started = performance.now();
  const entry = await field.root.get({ key: "body" });
  if (!entry?.value || typeof entry.value !== "object") throw new Error("paged body missing");
  const ref = entry.value as Parameters<typeof field.container.get<"text">>[0]["ref"];
  const opened = await field.container.get({ ref });
  if (opened?.state !== "active") throw new Error("paged body inactive");
  let cursor: string | null = null;
  let offset = 0;
  let pages = 0;
  for (;;) {
    const page = await opened.handle.list({ paginationOpts: { numItems: 64, cursor } });
    expect(page.page.length).toBeLessThanOrEqual(64);
    const text = page.page.map((item) => item.text).join("");
    expect(new TextEncoder().encode(text).byteLength).toBeLessThanOrEqual(256 * 1024);
    expect(text).toBe(expected.slice(offset, offset + text.length));
    offset += text.length;
    pages += 1;
    if (page.isDone) break;
    if (page.continueCursor === cursor) throw new Error("paged cursor did not advance");
    cursor = page.continueCursor;
  }
  expect(offset).toBe(expected.length);
  return { pages, ms: performance.now() - started };
}

async function until(ready: () => boolean): Promise<void> {
  const deadline = performance.now() + 5_000;
  while (!ready()) {
    if (performance.now() > deadline) throw new Error("paged observation timed out");
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
}

function step<T>(label: string, promise: Promise<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`paged ${label} timed out`)), 8_000);
    void promise.then(resolve, reject).finally(() => clearTimeout(timer));
  });
}
