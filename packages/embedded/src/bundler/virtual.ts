import { EmbeddedDefinitionError } from "../lib/error";
import type { Bundle } from "./bundle";
import { VirtualId } from "./id";

export const VIRTUAL_MODULE_ID = "virtual:convex-embedded";
export const VIRTUAL_IDENTITY_MODULE_ID = "virtual:convex-embedded/identity";

/** The virtual modules a host bundler serves for one bundle, rendered on demand. */
export class Virtual {
  /** Ids that name one admitted project source. */
  static readonly source = new VirtualId(`${VIRTUAL_MODULE_ID}/source/`);
  /** Ids that name the immutable facade of one device-only module. */
  static readonly facade = new VirtualId(`${VIRTUAL_MODULE_ID}/facade/`);

  constructor(private readonly bundle: Bundle) {}

  /** The registry module: schema, manifest, artifact, and lazy module thunks. */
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

    return `${this.header()}const embeddedSchemaBase = ${JSON.stringify(bundle.project.schema)};
export const embeddedSchema = embeddedSchemaBase;
export const embeddedManifest = ${JSON.stringify(bundle.manifest)};
export const embeddedArtifact = ${JSON.stringify(bundle.artifact)};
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
    const named = [...new Set(this.bundle.localExports[moduleId] ?? [])]
      .sort()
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
    const schemaHash = this.bundle.project.schema.runtimeStoreSchema.hash;
    if (schemaHash === undefined) {
      throw new EmbeddedDefinitionError(
        "Embedded identity requires a generated runtime storage schema hash",
      );
    }
    return `export const embeddedIdentity = ${JSON.stringify({
      artifactHash: this.bundle.artifact.artifactHash,
      moduleGraphHash: this.bundle.moduleGraphHash,
      schemaHash,
    })};
export const embeddedShell = ${JSON.stringify(shell)};
`;
  }
}

function key(value: string): string {
  return /^[$A-Z_a-z][$\w]*$/.test(value) ? value : JSON.stringify(value);
}
