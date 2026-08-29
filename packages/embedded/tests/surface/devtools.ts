import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";

import { describe, expect, test } from "vitest";

import { EMBEDDED_DEVTOOLS_SINK_PATH } from "../../src/devtools/sink";
import { embeddedDevtools } from "../../src/devtools/vite";

type Handler = (
  req: { method?: string; on: (event: string, listener: (chunk: unknown) => void) => void },
  res: { end: (body?: string) => void; statusCode: number },
) => void;

function mountSink(root: string, file?: string): (method: string, body?: string) => number {
  const plugins = embeddedDevtools({ file });
  const sink = (Array.isArray(plugins) ? plugins : [plugins]).find(
    (plugin) => plugin.name === "convex-embedded:devtools-sink",
  );
  if (!sink) throw new Error("Expected the devtools sink plugin.");

  let mounted = "";
  let handler: Handler | undefined;
  const configureServer = sink.configureServer as (server: {
    config: { root: string };
    middlewares: { use: (at: string, fn: Handler) => void };
  }) => void;
  configureServer({
    config: { root },
    middlewares: {
      use(at, fn) {
        mounted = at;
        handler = fn;
      },
    },
  });
  expect(mounted).toBe(EMBEDDED_DEVTOOLS_SINK_PATH);
  if (!handler) throw new Error("Expected the sink to register a handler.");
  const registered = handler;

  return (method, body) => {
    const listeners = new Map<string, (chunk: unknown) => void>();
    let statusCode = 0;
    registered(
      {
        method,
        on(event, listener) {
          listeners.set(event, listener);
        },
      },
      {
        end: () => undefined,
        get statusCode() {
          return statusCode;
        },
        set statusCode(value: number) {
          statusCode = value;
        },
      },
    );
    if (body !== undefined) listeners.get("data")?.(body);
    listeners.get("end")?.(undefined);
    return statusCode;
  };
}

async function withRoot(run: (root: string) => Promise<void>): Promise<void> {
  const root = await mkdtemp(path.join(tmpdir(), "embedded-devtools-"));
  try {
    await run(root);
  } finally {
    await rm(root, { force: true, recursive: true });
  }
}

describe("embedded devtools sink", () => {
  test("appends forwarded events to the log as one JSON object per line", async () => {
    await withRoot(async (root) => {
      const file = "logs/devtools.jsonl";
      const request = mountSink(root, file);

      const batch = JSON.stringify({
        events: [{ type: "remote" }, { type: "storage" }],
        session: "aa",
      });
      expect(request("POST", batch)).toBe(204);
      expect(
        request("POST", JSON.stringify({ events: [{ type: "scheduler" }], session: "bb" })),
      ).toBe(204);

      const written = await readFile(path.join(root, file), "utf8");
      expect(
        written
          .trimEnd()
          .split("\n")
          .map((line) => JSON.parse(line)),
      ).toEqual([
        { event: { type: "remote" }, seq: 1, session: "aa" },
        { event: { type: "storage" }, seq: 2, session: "aa" },
        { event: { type: "scheduler" }, seq: 3, session: "bb" },
      ]);
    });
  });

  test("rotates the previous run aside so one file is never two servers", async () => {
    await withRoot(async (root) => {
      const file = "devtools.jsonl";
      await writeFile(path.join(root, file), '{"event":{"type":"data"},"seq":1,"session":"old"}\n');

      const request = mountSink(root, file);
      expect(
        request("POST", JSON.stringify({ events: [{ type: "remote" }], session: "new" })),
      ).toBe(204);

      const current = await readFile(path.join(root, file), "utf8");
      expect(
        current
          .trimEnd()
          .split("\n")
          .map((line) => JSON.parse(line)),
      ).toEqual([{ event: { type: "remote" }, seq: 1, session: "new" }]);
      // The prior run stays readable exactly once, so a restart can still be compared against.
      const kept = await readFile(path.join(root, "devtools.prev.jsonl"), "utf8");
      expect(kept).toContain('"session":"old"');
    });
  });

  test("writes to a default path outside node_modules when none is given", async () => {
    await withRoot(async (root) => {
      const request = mountSink(root, undefined);
      expect(
        request("POST", JSON.stringify({ events: [{ type: "remote" }], session: "aa" })),
      ).toBe(204);

      // A dependency reinstall deletes node_modules without asking, and this log is evidence of a
      // session that cannot be re-run.
      const written = await readFile(path.join(root, ".convex-embedded/devtools.jsonl"), "utf8");
      expect(JSON.parse(written.trimEnd())).toEqual({
        event: { type: "remote" },
        seq: 1,
        session: "aa",
      });
    });
  });

  test("rejects a malformed batch without writing it", async () => {
    await withRoot(async (root) => {
      const file = "devtools.jsonl";
      const request = mountSink(root, file);

      expect(request("POST", "{{{")).toBe(400);
      expect(request("GET")).toBe(405);

      await expect(readFile(path.join(root, file), "utf8")).rejects.toThrow();
    });
  });
});
