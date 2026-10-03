import { readFile, readdir, realpath, rm } from "node:fs/promises";
import path from "node:path";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { rspack } from "@rspack/core";
import { build as esbuild } from "esbuild";
import { rollup } from "rollup";
import { build as vite } from "vite";
import { describe, expect, test } from "vitest";
import webpack from "webpack";

import { Shell } from "../../src/browser/shell";
import { ShellWorker } from "../../src/bundler/shell";
import { convexEmbeddedUnplugin } from "../../src/bundler/unplugin";
import { VIRTUAL_IDENTITY_MODULE_ID } from "../../src/bundler/virtual";
import { convexEmbedded } from "../../src/bundler/vite";
import { defineEmbeddedSchema } from "../../src/schema/define";
import { call, hooks } from "../testkit/bundler";
import { writeEmbeddedEntrypoint, writeFixtureFile as file } from "../testkit/files";
import { settings } from "../testkit/merge/history";
import { Scratch } from "../testkit/scratch";
import { at, rows, text } from "../testkit/value";

const schema = defineEmbeddedSchema({});

const MAIN = `import { embeddedShell } from "${VIRTUAL_IDENTITY_MODULE_ID}";
globalThis.shell = embeddedShell;
export const lazy = () => import("./lazy.js");
`;

/** The precache list a rendered worker carries. */
function precache(worker: string): string[] {
  const line = /\bFILES\s*=\s*(\[[^\]]*\])/.exec(worker)?.[1];
  if (line === undefined) throw new Error("the service worker names no precache list");
  return rows(JSON.parse(line)).map(text);
}

/** Whether `code` spells the string `value`, in whichever quotes the bundler minified it to. */
function spells(code: string, value: string): boolean {
  return ['"', "'", "`"].some((quote) => code.includes(`${quote}${value}${quote}`));
}

/** Every file under `dir`, by its path relative to it. */
async function written(dir: string): Promise<string[]> {
  const entries = await readdir(dir, { recursive: true, withFileTypes: true });
  return entries
    .filter((entry) => entry.isFile())
    .map((entry) =>
      path.relative(dir, path.join(entry.parentPath, entry.name)).split(path.sep).join("/"),
    );
}

/** What a precache must hold: every file the build wrote but source maps and the worker itself. */
function shellOf(files: readonly string[]): string[] {
  return files.filter((name) => name !== Shell.FILE && !name.endsWith(".map")).sort();
}

async function withApp(
  run: (app: { convexDir: string; out: string; root: string }) => Promise<void>,
): Promise<void> {
  // Rspack's virtual modules miss under a symlinked path, which the system temp dir is on macOS.
  const root = await realpath(Scratch.directory("embedded-shell-"));
  try {
    const convexDir = path.join(root, "convex");
    await writeEmbeddedEntrypoint(convexDir);
    await file(root, "src/main.js", MAIN);
    await file(root, "src/lazy.js", "export const lazy = 1;\n");
    await run({ convexDir, out: path.join(root, "out"), root });
  } finally {
    await rm(root, { force: true, recursive: true });
  }
}

describe("app shell service worker", () => {
  const drawn = gs.fromRegex("[a-z]{1,6}(/[a-z]{1,6}){0,2}\\.(js|css|html|wasm|map)", {
    fullmatch: true,
  });

  test("precaches every drawn file but maps, and its bytes move exactly with theirs", () => {
    hegel.test((tc) => {
      const names = [...new Set(tc.draw(gs.arrays(drawn, { maxSize: 8 })))];
      const files = names.map((name) => ({ bytes: tc.draw(gs.text({ maxSize: 8 })), path: name }));
      const shell = new ShellWorker();
      const worker = shell.render(files);

      expect(precache(worker)).toEqual(shellOf(names));
      expect(shell.render([...files].reverse())).toBe(worker);
      const kept = files.filter((entry) => !entry.path.endsWith(".map"));
      if (kept.length === 0) return;
      const index = tc.draw(gs.integers({ maxValue: kept.length - 1, minValue: 0 }));
      const changed = kept.map((entry, at) =>
        at === index ? { ...entry, bytes: `${entry.bytes}!` } : entry,
      );
      const maps = files.filter((entry) => entry.path.endsWith(".map"));
      expect(shell.render([...changed, ...maps])).not.toBe(worker);
      const remapped = maps.map((entry) => ({ ...entry, bytes: `${entry.bytes}!` }));
      expect(shell.render([...kept, ...remapped])).toBe(worker);
    }, settings(100));
  });

  test("Vite emits the worker over the HTML entry, hashed JS and CSS, and the WASM", async () => {
    await withApp(async ({ convexDir, root }) => {
      await file(
        root,
        "index.html",
        '<!doctype html><script type="module" src="/src/entry.js"></script>\n',
      );
      await file(
        root,
        "src/entry.js",
        `import "./style.css";\nimport "./main.js";\nglobalThis.wasm = new URL("./app.wasm", import.meta.url).href;\n`,
      );
      await file(root, "src/style.css", "body { color: red; }\n");
      await file(root, "src/app.wasm", "\0asm\u0001\0\0\0");

      const output = await vite({
        base: "/app/",
        build: { assetsInlineLimit: 0, write: false },
        logLevel: "silent",
        plugins: [convexEmbedded({ convexDir, schema })],
        root,
      });

      const files = (Array.isArray(output) ? output : [output]).flatMap((bundle) =>
        rows(at(bundle, "output")),
      );
      const names = files.map((entry) => text(at(entry, "fileName")));
      const worker = files.find((entry) => at(entry, "fileName") === Shell.FILE);
      const listed = precache(text(at(worker, "source")));
      expect(listed).toEqual(shellOf(names));
      expect(listed).toContain("index.html");
      expect(listed.some((name) => /^assets\/.+-[\w-]{8}\.js$/.test(name))).toBe(true);
      expect(listed.some((name) => /^assets\/.+-[\w-]{8}\.css$/.test(name))).toBe(true);
      expect(listed.some((name) => /^assets\/.+-[\w-]{8}\.wasm$/.test(name))).toBe(true);
      const code = files
        .filter((entry) => at(entry, "type") === "chunk")
        .map((entry) => text(at(entry, "code")))
        .join("\n");
      expect(spells(code, `/app/${Shell.FILE}`)).toBe(true);
    });
  });

  test("the Vite dev server names no worker, so the client unregisters a stale one", async () => {
    await withApp(async ({ convexDir, root }) => {
      const plugin = convexEmbedded({ convexDir, schema })[1];
      call(plugin, "configResolved", { base: "/", build: { watch: null }, command: "serve", root });
      const id = await hooks(plugin).resolveId(VIRTUAL_IDENTITY_MODULE_ID);
      const identity = text(await hooks(plugin).load(text(id)));

      expect(identity).toContain("export const embeddedShell = null;");
    });
  });

  test("Rollup emits the worker beside its chunks", async () => {
    await withApp(async ({ convexDir, root }) => {
      const bundle = await rollup({
        input: path.join(root, "src/main.js"),
        logLevel: "silent",
        plugins: [convexEmbeddedUnplugin.rollup({ convexDir, schema })],
      });
      const { output } = await bundle.generate({
        entryFileNames: "[name]-[hash].js",
        format: "es",
        sourcemap: true,
      });
      await bundle.close();

      const worker = output.find((entry) => entry.fileName === Shell.FILE);
      const listed = precache(worker?.type === "asset" ? String(worker.source) : "");
      expect(listed).toEqual(shellOf(output.map((entry) => entry.fileName)));
      expect(listed.filter((name) => name.endsWith(".js"))).toHaveLength(2);
      const main = output.find((entry) => entry.type === "chunk" && entry.isEntry);
      expect(spells(main?.type === "chunk" ? main.code : "", Shell.FILE)).toBe(true);
    });
  });

  test("Rolldown emits the worker beside its chunks", async () => {
    const { rolldown } = await import("vite/rolldown");
    await withApp(async ({ convexDir, root }) => {
      const bundle = await rolldown({
        input: path.join(root, "src/main.js"),
        logLevel: "silent",
        plugins: [convexEmbeddedUnplugin.rolldown({ convexDir, schema })],
      });
      const { output } = await bundle.generate({
        entryFileNames: "[name]-[hash].js",
        format: "es",
      });
      await bundle.close();

      const worker = output.find((entry) => entry.fileName === Shell.FILE);
      const listed = precache(worker?.type === "asset" ? String(worker.source) : "");
      expect(listed).toEqual(shellOf(output.map((entry) => entry.fileName)));
      expect(listed.filter((name) => name.endsWith(".js"))).toHaveLength(2);
    });
  });

  test("esbuild writes the worker over its outputs and the HTML it serves", async () => {
    await withApp(async ({ convexDir, out, root }) => {
      await file(
        out,
        "index.html",
        '<!doctype html><script type="module" src="main.js"></script>\n',
      );
      await esbuild({
        absWorkingDir: root,
        bundle: true,
        entryNames: "[name]",
        chunkNames: "[name]-[hash]",
        entryPoints: [path.join(root, "src/main.js")],
        format: "esm",
        logLevel: "silent",
        outdir: out,
        plugins: [convexEmbeddedUnplugin.esbuild({ convexDir, schema })],
        sourcemap: true,
        splitting: true,
      });

      const listed = precache(await readFile(path.join(out, Shell.FILE), "utf8"));
      expect(listed).toEqual(shellOf(await written(out)));
      expect(listed).toContain("index.html");
      expect(listed).toContain("main.js");
      expect(spells(await readFile(path.join(out, "main.js"), "utf8"), Shell.FILE)).toBe(true);
    });
  });

  test("webpack emits the worker over every asset it wrote", async () => {
    await withApp(async ({ convexDir, out, root }) => {
      const compiler = webpack({
        context: root,
        devtool: "source-map",
        entry: "./src/main.js",
        mode: "production",
        output: { filename: "[name].[contenthash].js", path: out, publicPath: "/static/" },
        plugins: [convexEmbeddedUnplugin.webpack({ convexDir, schema })],
      });
      await new Promise<void>((resolve, reject) => {
        compiler.run((error, stats) => {
          compiler.close(() => undefined);
          if (error) reject(error);
          else if (stats?.hasErrors()) reject(new Error(stats.toString()));
          else resolve();
        });
      });

      const listed = precache(await readFile(path.join(out, Shell.FILE), "utf8"));
      const files = await written(out);
      expect(listed).toEqual(shellOf(files));
      expect(listed.filter((name) => name.endsWith(".js")).length).toBeGreaterThanOrEqual(2);
      const main = files.find((name) => name.startsWith("main."));
      const code = await readFile(path.join(out, main ?? ""), "utf8");
      expect(spells(code, `/static/${Shell.FILE}`)).toBe(true);
    });
  });

  test("Rspack emits the worker over every asset it wrote", async () => {
    await withApp(async ({ convexDir, out, root }) => {
      const compiler = rspack({
        context: root,
        devtool: "source-map",
        entry: "./src/main.js",
        mode: "production",
        output: { filename: "[name].[contenthash].js", path: out },
        plugins: [convexEmbeddedUnplugin.rspack({ convexDir, schema })],
      });
      await new Promise<void>((resolve, reject) => {
        compiler.run((error, stats) => {
          compiler.close(() => undefined);
          if (error) reject(error);
          else if (stats?.hasErrors()) reject(new Error(stats.toString()));
          else resolve();
        });
      });

      const listed = precache(await readFile(path.join(out, Shell.FILE), "utf8"));
      const files = await written(out);
      expect(listed).toEqual(shellOf(files));
      expect(listed.filter((name) => name.endsWith(".js")).length).toBeGreaterThanOrEqual(2);
      const main = files.find((name) => name.startsWith("main."));
      expect(spells(await readFile(path.join(out, main ?? ""), "utf8"), Shell.FILE)).toBe(true);
    });
  });
});
