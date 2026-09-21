import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";

import { describe, expect, test, vi } from "vitest";

import { record } from "../../src/lib/record";
import { Bundle } from "../../src/bundler/bundle";
import { Project } from "../../src/bundler/project";
import { Virtual, VIRTUAL_MODULE_ID } from "../../src/bundler/virtual";
import { withConvexEmbedded } from "../../src/bundler/metro";
import { defineEmbeddedSchema } from "../../src/schema/define";
import { embedded } from "../testkit/schema";
import { writeEmbeddedEntrypoint, writeFixtureFile as file } from "../testkit/files";

const fixtureSchema = defineEmbeddedSchema({});

interface TestMetroConfig {
  projectRoot: string;
  resolver: {
    resolveRequest(
      context: TestResolverContext,
      moduleName: string,
      platform: string | null,
    ): unknown;
  };
}

interface TestResolverContext {
  originModulePath?: string;
  resolveRequest(
    context: TestResolverContext,
    moduleName: string,
    platform: string | null,
  ): unknown;
}

describe("embedded Metro adapter", () => {
  test("materializes deterministic modules and chains the existing resolver", async () => {
    await withFixture(async ({ convexDir, root }) => {
      await writeEmbeddedEntrypoint(convexDir);
      await file(convexDir, "helper.ts", "export const helper = true;\n");
      await file(
        convexDir,
        "messages.ts",
        `import "./helper";\n${canonical("replicated", "query", "list")}`,
      );
      const previous = vi.fn((_context, moduleName: string, _platform: string | null) => ({
        moduleName,
        source: "previous",
      }));
      const config: TestMetroConfig = { projectRoot: root, resolver: { resolveRequest: previous } };

      const first = await withConvexEmbedded(config, { schema: fixtureSchema });
      const cache = path.join(root, "node_modules", ".cache", "convex-embedded");
      const firstRegistry = await readFile(path.join(cache, "registry.js"), "utf8");
      const firstIdentity = await readFile(path.join(cache, "identity.js"), "utf8");
      await withConvexEmbedded(config, { schema: fixtureSchema });

      expect(await readFile(path.join(cache, "registry.js"), "utf8")).toBe(firstRegistry);
      expect(await readFile(path.join(cache, "identity.js"), "utf8")).toBe(firstIdentity);
      expect(firstRegistry).toContain("virtual:convex-embedded/source/");

      const fallback = vi.fn((_context, moduleName: string) => ({ moduleName, source: "default" }));
      const context = { resolveRequest: fallback };
      first.resolver.resolveRequest(context, VIRTUAL_MODULE_ID, "ios");
      expect(previous).toHaveBeenLastCalledWith(context, path.join(cache, "registry.js"), "ios");

      const source = path.join(convexDir, "messages.ts");
      first.resolver.resolveRequest(context, Virtual.source.encode(source), "android");
      expect(previous).toHaveBeenLastCalledWith(context, source, "android");
      const dependency = path.join(convexDir, "helper.ts");
      first.resolver.resolveRequest(context, Virtual.source.encode(dependency), "ios");
      expect(previous).toHaveBeenLastCalledWith(context, dependency, "ios");
      const generated = path.join(convexDir, "embedded.generated.ts");
      first.resolver.resolveRequest(context, Virtual.source.encode(generated), "android");
      expect(previous).toHaveBeenLastCalledWith(context, generated, "android");
      expect(fallback).not.toHaveBeenCalled();

      expect(first.resolver.resolveRequest(context, "react", "ios")).toEqual({
        moduleName: "react",
        source: "previous",
      });
      expect(previous).toHaveBeenCalledWith(context, "react", "ios");

      const sourceContext = {
        ...context,
        originModulePath: path.join(root, "local", "pins.ts"),
      };
      expect(
        first.resolver.resolveRequest(sourceContext, "../convex/embedded.generated.js", "ios"),
      ).toEqual({ moduleName: generated, source: "previous" });
      expect(previous).toHaveBeenLastCalledWith(sourceContext, generated, "ios");
    });
  });

  test("materializes device-only modules from every root and resolves their sources", async () => {
    await withFixture(async ({ convexDir, root }) => {
      await writeEmbeddedEntrypoint(convexDir);
      const localDir = path.join(root, "local");
      const deviceDir = path.join(root, "device");
      const drafts = path.join(localDir, "sync/drafts.ts");
      await file(localDir, "sync/drafts.ts", localFunctions(2));
      await file(deviceDir, "prefs.ts", localFunctions());
      const previous = vi.fn((_context, moduleName: string, _platform: string | null) =>
        moduleName === "./setup"
          ? { filePath: drafts, moduleName, source: "previous" }
          : { moduleName, source: "previous" },
      );
      const config: TestMetroConfig = { projectRoot: root, resolver: { resolveRequest: previous } };

      const resolved = await withConvexEmbedded(config, {
        local: [localDir, deviceDir],
        schema: fixtureSchema,
      });
      const registry = await readFile(
        path.join(root, "node_modules", ".cache", "convex-embedded", "registry.js"),
        "utf8",
      );

      expect(registry).toContain(
        `"local/sync/drafts": () => embeddedLocalModule("local/sync/drafts", () => import("${Virtual.source.encode(
          drafts,
        )}"))`,
      );
      expect(registry).toContain(
        `"local/prefs": () => embeddedLocalModule("local/prefs", () => import("${Virtual.source.encode(
          path.join(deviceDir, "prefs.ts"),
        )}"))`,
      );

      const fallback = vi.fn((_context, moduleName: string) => ({ moduleName, source: "default" }));
      const context = { resolveRequest: fallback };
      for (const source of [drafts, path.join(deviceDir, "prefs.ts")]) {
        resolved.resolver.resolveRequest(context, Virtual.source.encode(source), "ios");
        expect(previous).toHaveBeenLastCalledWith(context, source, "ios");
      }

      const imported = resolved.resolver.resolveRequest(context, "./setup", "ios") as {
        moduleName: string;
      };
      expect(imported.moduleName).toMatch(/node_modules\/\.cache\/convex-embedded\/local\/.+\.js$/);
      const shim = await readFile(imported.moduleName, "utf8");
      expect(shim).toContain(`import * as source from "${Virtual.source.encode(drafts)}"`);
      expect(shim).toContain('localFacade("local/sync/drafts",');
      expect(shim).toContain('export const setCompact = embeddedLocal["setCompact"]');
      expect(shim).not.toContain("stampLocal");
      expect(shim).toContain(`export * from "${Virtual.source.encode(drafts)}"`);
    });
  });

  test("removes the facade of a device-only module the project no longer has", async () => {
    await withFixture(async ({ convexDir, root }) => {
      await writeEmbeddedEntrypoint(convexDir);
      const localDir = path.join(root, "local");
      const drafts = path.join(localDir, "drafts.ts");
      await file(localDir, "drafts.ts", localFunctions());
      await file(localDir, "prefs.ts", localFunctions());
      const previous = vi.fn((_context, moduleName: string) =>
        moduleName === "./drafts" ? { filePath: drafts, moduleName } : { moduleName },
      );
      const config: TestMetroConfig = { projectRoot: root, resolver: { resolveRequest: previous } };
      const context = { resolveRequest: previous };
      const first = await withConvexEmbedded(config, { local: localDir, schema: fixtureSchema });
      const shim = record(first.resolver.resolveRequest(context, "./drafts", "ios"))?.moduleName;
      if (typeof shim !== "string") throw new Error("the facade did not resolve to a file");
      await expect(readFile(shim, "utf8")).resolves.toContain("localFacade");

      await rm(drafts);
      await withConvexEmbedded(config, { local: localDir, schema: fixtureSchema });

      await expect(readFile(shim, "utf8")).rejects.toThrow();
    });
  });

  test("rejects encoded source paths outside the discovered graph", async () => {
    await withFixture(async ({ convexDir, root }) => {
      await writeEmbeddedEntrypoint(convexDir);
      await file(root, "secret.ts", "export const secret = true;\n");
      await generateFixture(root);
      const config = await withConvexEmbedded<TestMetroConfig>(
        {
          projectRoot: root,
          resolver: {
            resolveRequest: (context, moduleName, platform) =>
              context.resolveRequest(context, moduleName, platform),
          },
        },
        { schema: fixtureSchema },
      );
      const context = { resolveRequest: () => ({}) };

      expect(() =>
        config.resolver.resolveRequest(
          context,
          Virtual.source.encode(path.join(root, "secret.ts")),
          "ios",
        ),
      ).toThrow("outside the generated module graph");
    });
  });

  test("forwards a custom generated contract path", async () => {
    await withFixture(async ({ convexDir, root }) => {
      await writeEmbeddedEntrypoint(convexDir);
      const generatedPath = "generated/device.ts";

      await expect(
        withConvexEmbedded({ projectRoot: root }, { generatedPath, schema: fixtureSchema }),
      ).resolves.toBeDefined();
      await expect(readFile(path.join(convexDir, generatedPath), "utf8")).resolves.toContain(
        "embeddedManifest",
      );
    });
  });

  test("prints a diagnostic for a silent Convex module and adds no config key", async () => {
    await withFixture(async ({ convexDir, root }) => {
      await writeEmbeddedEntrypoint(convexDir);
      await file(convexDir, "messages.ts", canonical("replicated", "query", "list"));
      await file(
        convexDir,
        "hosted.ts",
        `import { action } from "./_generated/server";

export const echo = action({ args: {}, handler: async () => null });
`,
      );
      const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
      const config = { projectRoot: root, resolver: { sourceExts: ["ts"] } };

      try {
        const next = await withConvexEmbedded(config, { schema: fixtureSchema });

        expect(warn.mock.calls).toEqual([
          [
            `convex-embedded: hosted (${path.join(convexDir, "hosted.ts")}) exports echo but ` +
              "registers no embedded function; the device manifest has no entry for it.",
          ],
        ]);
        expect(Object.keys(next).sort()).toEqual(["projectRoot", "resolver"]);
        expect(next.projectRoot).toBe(root);
        expect(next.resolver.sourceExts).toEqual(["ts"]);
      } finally {
        warn.mockRestore();
      }
    });
  });

  test("returns the original config without scanning when disabled", async () => {
    const root = await mkdtemp(path.join(tmpdir(), "embedded-metro-disabled-"));
    try {
      const config = { projectRoot: root };
      await expect(
        withConvexEmbedded(config, { disabled: true, schema: fixtureSchema }),
      ).resolves.toBe(config);
    } finally {
      await rm(root, { force: true, recursive: true });
    }
  });
});

async function withFixture(
  run: (fixture: { convexDir: string; root: string }) => Promise<void>,
): Promise<void> {
  const root = await mkdtemp(path.join(tmpdir(), "embedded-metro-"));
  try {
    const convexDir = path.join(root, "convex");
    await run({ convexDir, root });
  } finally {
    await rm(root, { force: true, recursive: true });
  }
}

async function generateFixture(root: string): Promise<void> {
  const bundle = await Bundle.open(
    new Project({ analysis: embedded(fixtureSchema).analysis, root }),
  );
  await bundle.generated.write();
}

function canonical(
  placement: "replicated" | "remote",
  builder: "query" | "mutation",
  name: string,
): string {
  return `import { ${placement} } from "./embedded";
export const ${name} = ${placement}.${builder}({});
`;
}

function localFunctions(depth = 1): string {
  return `import { local } from "${"../".repeat(depth)}convex/embedded.generated";

export const setCompact = local.mutation({ args: {}, handler: async () => null });
`;
}
