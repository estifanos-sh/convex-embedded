// The gate's third half (`scripts/compat/gate.ts`): each row's function runs in the product's core
// through the Node host, the packaged addon over the device pack and the installed ICU data, as an
// application's call does. The core delivers no logged lines to a host, so the rows compare their
// values and failures only.
import { mkdtempSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

import { convexToJson } from "convex/values";
import { makeFunctionReference } from "convex/server";
import { runnerImport } from "vite-plus";

import type { Answer, Paths, Row } from "./gate.ts";

const load = async <T>(file: string, root: string): Promise<T> =>
  (
    await runnerImport<T>(join(root, "packages/embedded/src", file), {
      configFile: false,
      logLevel: "silent",
    })
  ).module;

export const core = async (
  paths: Paths,
  packed: Uint8Array,
  rows: Row[],
  canonical: (value: unknown) => string,
): Promise<Map<string, Answer>> => {
  const { root } = paths;
  const { NativeHost } = await load<typeof import("../../packages/embedded/src/node/host.ts")>(
    "node/host.ts",
    root,
  );
  const { CoreRunner } = await load<
    typeof import("../../packages/embedded/src/runtime/core-runner.ts")
  >("runtime/core-runner.ts", root);
  const { Setup } = await load<typeof import("../../packages/embedded/src/storage/setup.ts")>(
    "storage/setup.ts",
    root,
  );
  const { packaged } = await load<typeof import("../../packages/embedded/src/lib/packaged.ts")>(
    "lib/packaged.ts",
    root,
  );
  const data = packaged("icu", "icu.dat");
  if (data === undefined) throw new Error("run `node scripts/build.ts icu` first");
  const directory = mkdtempSync(join(tmpdir(), "convex-embedded-gate-"));
  const path = join(directory, "store");
  const host = new NativeHost(NativeHost.artifact(), { application: "", path });
  const store = await host.open(path);
  try {
    const { EmbeddedSchema } = await load<
      typeof import("../../packages/embedded/src/schema/define.ts")
    >("schema/define.ts", root);
    const application: { default: { tables: Record<string, never> } } = await import(
      pathToFileURL(join(paths.app ?? join(root, "crates/script/gate/convex"), "schema.ts")).href
    );
    const { runtime: schema } = new EmbeddedSchema(
      application.default.tables,
      undefined,
      "replicated",
    );
    const runner = await new Setup(store, {
      remote: false,
      schema,
      runner: async ({ schema: target, remote }) =>
        await CoreRunner.open(store, target, {
          pack: packed,
          data: { file: data, offset: 0, length: statSync(data).size },
          moduleGraphHash: "gate",
          remote,
        }),
    }).open();
    const answers = new Map<string, Answer>();
    for (const row of rows) answers.set(row.name, await answer(runner, row, canonical));
    runner.close?.();
    return answers;
  } finally {
    await store.close();
    rmSync(directory, { recursive: true, force: true });
  }
};

/** The answer the core gives `row`: its value, or the failure it threw. */
const answer = async (
  runner: Awaited<
    ReturnType<typeof import("../../packages/embedded/src/runtime/core-runner.ts").CoreRunner.open>
  >,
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
      fields.data === undefined ? "" : ` ${canonical(convexToJson(fields.data as never))}`;
    return {
      error: `${fields.name === undefined || fields.name === "" || fields.name === "Error" ? "" : `${fields.name}: `}${fields.message ?? String(error)}${data}`,
      logs: [],
    };
  }
};
