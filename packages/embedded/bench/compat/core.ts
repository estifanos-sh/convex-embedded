// The gate's third half (`packages/embedded/bench/compat/gate.ts`): each row's function runs in the product's core
// through the Node host, the packaged addon over the installed device pack, as an application's
// call does. The core delivers no logged lines to a host, so the rows compare their
// values and failures only.
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { isDeepStrictEqual } from "node:util";

import { convexToJson } from "convex/values";
import { makeFunctionReference } from "convex/server";
import { runnerImport } from "vite-plus";

import type { StoreSchema } from "../../src/storage/types.ts";
import type { Answer, Paths, Row } from "./gate.ts";

const load = async <T>(file: string, root: string): Promise<T> =>
  (
    await runnerImport<T>(join(root, "packages/embedded/src", file), {
      configFile: false,
      logLevel: "silent",
    })
  ).module;

/** The gate application's store schema, and the bytes a pack carries it as. */
export const storeSchema = async (
  paths: Paths,
): Promise<{ schema: StoreSchema; encoded: Uint8Array }> => {
  const { root } = paths;
  const { EmbeddedSchema } = await load<typeof import("../../src/schema/define.ts")>(
    "schema/define.ts",
    root,
  );
  const { RuntimeSchema } = await load<typeof import("../../src/schema/runtime.ts")>(
    "schema/runtime.ts",
    root,
  );
  const { encodeSchema } = await load<typeof import("../../src/storage/shape.ts")>(
    "storage/shape.ts",
    root,
  );
  const { writeSchema } = await load<typeof import("../../src/storage/call.ts")>(
    "storage/call.ts",
    root,
  );
  const { Writer } = await load<typeof import("../../src/lib/writer.ts")>("lib/writer.ts", root);
  const application: { default: { tables: Record<string, never> } } = await import(
    pathToFileURL(join(paths.app ?? join(root, "crates/runtime/gate/convex"), "schema.ts")).href
  );
  const schema = new RuntimeSchema(
    new EmbeddedSchema(application.default.tables, undefined, "replicated").analysis.storeSchema,
  );
  const out = new Writer();
  writeSchema(out, encodeSchema(schema));
  return { schema, encoded: out.finish() };
};

export const core = async (
  paths: Paths,
  packed: string,
  rows: Row[],
  canonical: (value: unknown) => string,
): Promise<Map<string, Answer>> => {
  const { root } = paths;
  const { NativeHost } = await load<typeof import("../../src/node/host.ts")>("node/host.ts", root);
  const { CoreRunner } = await load<typeof import("../../src/client/core-runner.ts")>(
    "client/core-runner.ts",
    root,
  );
  const directory = mkdtempSync(join(tmpdir(), "convex-embedded-gate-"));
  const path = join(directory, "store");
  const host = new NativeHost(NativeHost.artifact(), {
    application: "",
    path,
    bundle: { root: "", icu: "", moduleGraphHash: "", schemaHash: "" },
  });
  // The store's loop holds only unreferenced handles, so that a dropped store can be finalized;
  // a script that does nothing but await a call would otherwise exit with its await unsettled.
  const hold = new MessageChannel();
  hold.port1.onmessage = () => {};
  const store = await host.open(path);
  try {
    const { schema } = await storeSchema(paths);
    const runner = await CoreRunner.open(store, () => Promise.resolve(schema), {
      pack: { root: packed, files: [], icu: join(paths.target, "runtime/gate/icu.dat") },
      remote: false,
    });
    const answers = new Map<string, Answer>();
    for (const row of rows) answers.set(row.name, await answer(runner, row, canonical));
    runner.close?.();
    return answers;
  } finally {
    await store.close();
    hold.port1.close();
    rmSync(directory, { recursive: true, force: true });
  }
};

/**
 * Whether `error` is a refusal Embedded built (`BUILT`, `src/lib/error.ts`) of the one code and
 * reason a limit of Convex's has on a device (docs/spec/errors/codes.yaml, Inadmissible), where
 * Convex throws a plain error of the same text. Any other data is compared.
 */
const limited = (error: unknown, data: unknown): boolean =>
  Object.getOwnPropertySymbols(error).some((key) => key.description === "ConvexEmbeddedBuilt") &&
  isDeepStrictEqual(
    { ...Object(data) },
    { code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded" },
  );

/** The answer the core gives `row`: its value, or the failure it threw. */
const answer = async (
  runner: Awaited<ReturnType<typeof import("../../src/client/core-runner.ts").CoreRunner.open>>,
  row: Row,
  canonical: (value: unknown) => string,
): Promise<Answer> => {
  const ref = makeFunctionReference<"query">(row.name);
  try {
    const value =
      row.kind === "query"
        ? await runner.query(ref, {})
        : row.kind === "mutation"
          ? await runner.mutation(ref, {})
          : await runner.action(ref, {});
    return { value: JSON.parse(JSON.stringify(convexToJson(value as never) ?? null)), logs: [] };
  } catch (error) {
    const fields = error as { name?: string; message?: string; data?: unknown };
    const data =
      fields.data === undefined || limited(error, fields.data)
        ? ""
        : ` ${canonical(convexToJson(fields.data as never))}`;
    return {
      error: `${fields.name === undefined || fields.name === "" || fields.name === "Error" ? "" : `${fields.name}: `}${fields.message ?? String(error)}${data}`,
      logs: [],
    };
  }
};
