import { EmbeddedDefinitionError } from "../lib/error";
import { RuntimeSchema } from "../schema/runtime";
import type { Bundle, EmbeddedFunctionManifest } from "./bundle";
import type { Packed } from "./packer";
import { VirtualId } from "./id";
import type { Trusted } from "../../../../docs/spec/runtime/pack/signing.yaml";
import type { Stranded } from "../../../../docs/spec/runtime/tabs.yaml";

export const VIRTUAL_MODULE_ID = "virtual:convex-embedded";
export const VIRTUAL_IDENTITY_MODULE_ID = "virtual:convex-embedded/identity";
export const VIRTUAL_SERVER_MODULE_ID = "virtual:convex-embedded/server";
/** The package's server entry, as an application's Convex modules import it. */
export const SERVER_ENTRY = "@estifanos-sh/convex-embedded/server";
/** The entry an application module's generated builders import (`server/module.ts`). */
export const MODULE_ENTRY = "@estifanos-sh/convex-embedded/internal/replicated";
/**
 * What a device's build reads for `SERVER_ENTRY` and `MODULE_ENTRY`: the replicated builders,
 * never the endpoints.
 */
export const DEVICE_SERVER_ENTRY = "@estifanos-sh/convex-embedded/internal/device";

/** The virtual modules a host bundler serves for one bundle, rendered on demand. */
export class Virtual {
  /** Ids that name one admitted project source. */
  static readonly source = new VirtualId(`${VIRTUAL_MODULE_ID}/source/`);
  /** Ids that name the immutable facade of one device-only module. */
  static readonly facade = new VirtualId(`${VIRTUAL_MODULE_ID}/facade/`);

  constructor(private readonly bundle: Bundle) {}

  /**
   * The server entry a device's build reads: the deployment's run of a record, its pages and its
   * endpoints are a third of the worker's code and never run on a device, so its build holds only
   * what the device runtime calls.
   */
  static server(): string {
    return `export * from ${JSON.stringify(DEVICE_SERVER_ENTRY)};\n`;
  }

  /**
   * The registry module: schema, manifest, pack, and device-only module thunks; a device runs its
   * Convex modules from the pack, so the registry names none of them. A browser build names each
   * file of the device pack by the URL its bundler serves it from (`files: "url"`); a Metro build
   * names each by its name alone (`files: "name"`), which the app's build puts beside its
   * JavaScript bundle and a development server serves under `PACK_SERVED`.
   */
  registry(files: "url" | "name" = "url"): string {
    const { bundle } = this;
    const localEntries = Object.entries(bundle.localModules)
      .map(
        ([moduleId, module]) =>
          `  ${key(moduleId)}: () => embeddedLocalModule(${JSON.stringify(
            moduleId,
          )}, () => import(${JSON.stringify(Virtual.source.encode(module.file))})),`,
      )
      .join("\n");

    const pack = packed(bundle.pack, files);
    return `${pack.imports}${this.header()}export const embeddedSchema = ${JSON.stringify({
      ...bundle.project.analysis,
      runtimeStoreSchema: RuntimeSchema.join(bundle.project.analysis.storeSchema),
    })};
export const pack = ${pack.literal};
export const localModules = {
${localEntries}
};
`;
  }

  private header(): string {
    if (Object.keys(this.bundle.localModules).length === 0) return "";
    return `import { stampLocal } from "@estifanos-sh/convex-embedded/internal/local";

const embeddedLocalModules = new Map();
const embeddedLocalModule = (moduleId, load) => {
  let loaded = embeddedLocalModules.get(moduleId);
  if (loaded === undefined) {
    loaded = load().then((source) => {
      stampLocal(moduleId, source, ${JSON.stringify(this.bundle.moduleGraphHash)});
      return source;
    });
    embeddedLocalModules.set(moduleId, loaded);
  }
  return loaded;
};
`;
  }

  /** The immutable facade of the device-only module at `file`, or `undefined` for other files. */
  facade(file: string): string | undefined {
    const moduleId = this.bundle.local(file);
    if (moduleId === undefined) return undefined;
    const source = JSON.stringify(Virtual.source.encode(file));
    const named = (this.bundle.localExports[moduleId] ?? [])
      .map((name) =>
        name === "default"
          ? `const embeddedDefault = embeddedLocal["default"];\nexport { embeddedDefault as default };`
          : `export const ${name} = embeddedLocal[${JSON.stringify(name)}];`,
      )
      .join("\n");
    return `import * as source from ${source};
import { localFacade } from "@estifanos-sh/convex-embedded/internal/local";

const embeddedLocal = localFacade(${JSON.stringify(moduleId)}, ${JSON.stringify(
      this.bundle.moduleGraphHash,
    )}, source);

export * from ${source};
${named}
`;
  }

  /**
   * The identity module: the hashes the runtime checks its store and artifact against, the
   * device's functions ({@link Stranded}), and the app shell's service worker the browser client
   * registers (`null` where the build emits none).
   */
  identity(shell: string | null = null): string {
    const schemaHash = RuntimeSchema.join(this.bundle.project.analysis.storeSchema).hash;
    if (schemaHash === undefined) {
      throw new EmbeddedDefinitionError(
        "Embedded identity requires a generated runtime storage schema hash",
      );
    }
    const replicated: EmbeddedFunctionManifest = {};
    for (const [moduleId, registrations] of Object.entries(this.bundle.manifest)) {
      const placed = Object.entries(registrations).filter(
        ([, { placement }]) => placement === "replicated",
      );
      if (placed.length > 0) replicated[moduleId] = Object.fromEntries(placed);
    }
    return `export const embeddedIdentity = ${JSON.stringify({
      moduleGraphHash: this.bundle.moduleGraphHash,
      schemaHash,
    })};
export const embeddedFunctions = ${JSON.stringify(replicated)};
export const embeddedShell = ${JSON.stringify(shell)};
`;
  }
}

/**
 * The device pack as the registry module names it: `root`, and each file a host places by name
 * with its length and, for a browser, the URL the bundler serves it from; and the public `key` its
 * manifest is signed with, which the core verifies it under ({@link Trusted}).
 */
function packed(
  pack: Packed | undefined,
  files: "url" | "name",
): { imports: string; literal: string } {
  if (pack === undefined) return { imports: "", literal: `{ root: "", files: {} }` };
  let imports = "";
  const entries = Object.entries(pack.files).map(([name, { file, size }], at) => {
    if (files === "name") return `${JSON.stringify(name)}: { size: ${size} }`;
    imports += `import section${at} from ${JSON.stringify(`${file}?url&no-inline`)};\n`;
    return `${JSON.stringify(name)}: { size: ${size}, url: section${at} }`;
  });
  return {
    imports,
    literal: `{ root: ${JSON.stringify(pack.root)}, files: { ${entries.join(", ")} }${
      pack.key === undefined ? "" : `, key: ${JSON.stringify(pack.key)}`
    } }`,
  };
}

function key(value: string): string {
  return /^[$A-Z_a-z][$\w]*$/.test(value) ? value : JSON.stringify(value);
}
