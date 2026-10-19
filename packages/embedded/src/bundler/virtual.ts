import { EmbeddedDefinitionError } from "../lib/error";
import type { Bundle } from "./bundle";
import type { Packed } from "./packer";
import { VirtualId } from "./id";

export const VIRTUAL_MODULE_ID = "virtual:convex-embedded";
export const VIRTUAL_IDENTITY_MODULE_ID = "virtual:convex-embedded/identity";
export const VIRTUAL_SERVER_MODULE_ID = "virtual:convex-embedded/server";
/** The package's server entry, as an application's Convex modules import it. */
export const SERVER_ENTRY = "@estifanos-sh/convex-embedded/server";
/** What a device's build reads for `SERVER_ENTRY`: the replicated builders, never the endpoints. */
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

  /** The registry module: schema, manifest, and lazy module thunks. */
  registry(): string {
    const { bundle } = this;
    const moduleEntries = Object.entries(bundle.modules)
      .map(
        ([moduleId, filePath]) =>
          `  ${key(moduleId)}: () => import(${JSON.stringify(Virtual.source.encode(filePath))}),`,
      )
      .join("\n");
    const localEntries = Object.entries(bundle.localModules)
      .map(
        ([moduleId, module]) =>
          `  ${key(moduleId)}: () => embeddedLocalModule(${JSON.stringify(
            moduleId,
          )}, () => import(${JSON.stringify(Virtual.source.encode(module.file))})),`,
      )
      .join("\n");

    return `${this.header()}export const embeddedSchema = ${JSON.stringify(bundle.project.analysis)};
export const embeddedManifest = ${JSON.stringify(bundle.manifest)};
export const pack = ${JSON.stringify(packed(bundle.pack))};
export const modules = {
${moduleEntries}
};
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
      .map((name) => `export const ${name} = embeddedLocal[${JSON.stringify(name)}];`)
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
   * The identity module: the hashes the runtime checks its store and artifact against, and the
   * app shell's service worker the browser client registers (`null` where the build emits none).
   */
  identity(shell: string | null = null): string {
    const schemaHash = this.bundle.project.analysis.runtimeStoreSchema.hash;
    if (schemaHash === undefined) {
      throw new EmbeddedDefinitionError(
        "Embedded identity requires a generated runtime storage schema hash",
      );
    }
    return `export const embeddedIdentity = ${JSON.stringify({
      moduleGraphHash: this.bundle.moduleGraphHash,
      schemaHash,
    })};
export const embeddedShell = ${JSON.stringify(shell)};
`;
  }
}

/** The files a host places to install `pack`, each base64, and the root among them. */
function packed(pack: Packed | undefined): { root: string; files: Record<string, string> } {
  if (pack === undefined) return { root: "", files: {} };
  const files: Record<string, string> = {};
  for (const [file, bytes] of Object.entries(pack.files))
    files[file] = Buffer.from(bytes).toString("base64");
  return { root: pack.root, files };
}

function key(value: string): string {
  return /^[$A-Z_a-z][$\w]*$/.test(value) ? value : JSON.stringify(value);
}
