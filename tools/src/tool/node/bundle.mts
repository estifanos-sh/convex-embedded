// Bundles each package entry the way an application's bundler would (minified, with every bare
// import left external) and prints what each output holds, module by module, as JSON.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { build } from "vite-plus";

const [packageRoot, entriesJson] = process.argv.slice(2);
const entries: Record<string, string> = JSON.parse(entriesJson);
const { version } = JSON.parse(readFileSync(resolve(packageRoot, "package.json"), "utf8")) as {
  version: string;
};

interface Module {
  id: string;
  rendered: number;
}

interface Output {
  code: string;
  name: string;
}

interface Bundle {
  externals: string[];
  outputs: Output[];
  modules: Module[];
}

const bare = (id: string): boolean =>
  !id.startsWith(".") && !id.startsWith("/") && !id.startsWith("\0");

const result: Record<string, Bundle> = {};
for (const [name, entry] of Object.entries(entries)) {
  const externals = new Set<string>();
  const external = (id: string): boolean => {
    const outside = bare(id) || /\.(wasm|node)(\?.*)?$/.test(id) || id.includes("?url");
    if (outside && bare(id)) externals.add(id);
    return outside;
  };
  const output = await build({
    configFile: false,
    logLevel: "silent",
    root: packageRoot,
    define: { __EMBEDDED_PACKAGE_VERSION__: JSON.stringify(version) },
    build: {
      write: false,
      minify: true,
      sourcemap: false,
      target: "es2022",
      // Not library mode, which inlines every asset (the WASM module too) as base64.
      rollupOptions: {
        external,
        input: resolve(packageRoot, entry),
        output: { codeSplitting: false },
        preserveEntrySignatures: "exports-only",
      },
    },
    worker: { format: "es", rollupOptions: { external } },
  });
  const [first] = Array.isArray(output) ? output : [output];
  if (!("output" in first)) throw new Error(`${name}: the build returned no output`);
  const chunks = first.output.filter((item) => item.type === "chunk");
  result[name] = {
    outputs: first.output
      .filter((item) => item.fileName.endsWith(".js") || item.fileName.endsWith(".mjs"))
      .map((item) => ({
        name: item.fileName,
        code:
          item.type === "chunk"
            ? item.code
            : typeof item.source === "string"
              ? item.source
              : new TextDecoder().decode(item.source),
      })),
    externals: [...externals].toSorted(),
    modules: chunks
      .flatMap((chunk) =>
        Object.entries(chunk.modules).map(([id, module]) => ({
          id: id.startsWith(packageRoot) ? id.slice(packageRoot.length + 1) : id,
          rendered: module.renderedLength,
        })),
      )
      .filter((module) => module.rendered > 0)
      .toSorted((a, b) => b.rendered - a.rendered),
  };
}
process.stdout.write(JSON.stringify(result));
