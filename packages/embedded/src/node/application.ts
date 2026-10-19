import { EmbeddedDefinitionError } from "../lib/error";
import { record, text } from "../lib/record";
import { ICU_DATA } from "../lib/icu";
import { packaged } from "../lib/packaged";
import { stampLocal } from "../local/internal";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

import type { RuntimeFunctionManifest } from "../runtime/described";

type ModuleMap = Record<string, () => Promise<Record<string, unknown>>>;
type LocalModuleMap = Record<string, () => Promise<unknown>>;
import { EmbeddedSchema } from "../schema/define";
import { BundleIdentity } from "../worker/identity";
import type { WorkerBundle } from "../worker/runtime";

type Kind = RuntimeFunctionManifest[string][string]["kind"];
type Placement = RuntimeFunctionManifest[string][string]["placement"];
type Visibility = RuntimeFunctionManifest[string][string]["visibility"];

const KINDS: readonly Kind[] = ["query", "mutation", "action"];
const PLACEMENTS: readonly Placement[] = ["replicated", "remote"];
const VISIBILITIES: readonly Visibility[] = ["public", "internal"];

/**
 * The application a Node or Bun worker runs: what the bundler's generated contract
 * (`embedded.generated.ts`) exports, its schema, its modules' loaders, its device-only modules and
 * its module graph hash, as one bundle. Both realms load it: the worker runs it, and the main
 * thread names its device-only functions with it, since a call names a local function by the
 * reference its module was stamped with in the realm that holds it.
 */
export class Application {
  constructor(
    readonly bundle: WorkerBundle & {
      readonly moduleGraphHash: string;
      /** The application's device-only modules, which the main thread names its functions by. */
      readonly localModules?: LocalModuleMap;
      readonly modules?: ModuleMap;
    },
    readonly schemaHash: string,
  ) {}

  /** The application the module at `url` exports. */
  static async open(url: string): Promise<Application> {
    let exports: unknown;
    try {
      exports = await import(url);
    } catch (cause) {
      throw new EmbeddedDefinitionError(`ConvexEmbeddedClient could not load ${url}.`, { cause });
    }
    const application = Application.decode(exports, url);
    if (application !== undefined) {
      const pack = new URL(url.replace(/\.[^./]+$/, ".pack"));
      try {
        application.bundle.pack = new Uint8Array(await readFile(fileURLToPath(pack)));
      } catch (cause) {
        throw new EmbeddedDefinitionError(
          `ConvexEmbeddedClient could not read the device pack ${pack.href}; build the application with the bundler adapter.`,
          { cause },
        );
      }
    }
    const data = packaged("icu", "icu.dat");
    if (application !== undefined && data === undefined) {
      throw new EmbeddedDefinitionError(
        "The ICU data (dist/icu/icu.dat) is not part of this installation of the package; run `node scripts/build.ts icu` in a checkout.",
      );
    }
    if (application !== undefined && data !== undefined)
      application.bundle.data = { file: data, offset: 0, length: ICU_DATA.size };
    if (application === undefined) {
      throw new EmbeddedDefinitionError(
        `ConvexEmbeddedClient's application ${url} is not the bundler's embedded.generated module; regenerate it.`,
      );
    }
    return application;
  }

  /** The application a generated module's exports are, or `undefined` for any other module. */
  static decode(input: unknown, url: string): Application | undefined {
    const exports = record(input);
    const schema = EmbeddedSchema.decode(exports?.schema);
    const moduleGraphHash = text(exports?.moduleGraphHash);
    const modules = decodeModules(exports?.modules);
    const localModules = decodeLocalModules(exports?.localModules, url);
    const manifest = decodeManifest(exports?.embeddedManifest);
    if (
      schema === undefined ||
      moduleGraphHash === undefined ||
      modules === undefined ||
      localModules === undefined ||
      manifest === undefined
    )
      return undefined;
    const storeSchema = schema.runtime;
    const schemaHash = storeSchema.hash;
    if (schemaHash === undefined) return undefined;
    return new Application(
      {
        localModules,
        manifest,
        moduleGraphHash,
        modules,
        pack: new Uint8Array(0),
        data: { file: "", offset: 0, length: 0 },
        storeSchema,
      },
      schemaHash,
    );
  }

  /** What every runtime of this application presents, and every worker admits. */
  get identity(): BundleIdentity {
    return new BundleIdentity(this.bundle.moduleGraphHash, this.schemaHash);
  }

  /** Names every device-only function of the application in this realm. */
  async stamp(): Promise<void> {
    await Promise.all(
      Object.entries(this.bundle.localModules ?? {}).map(async ([moduleId, load]) =>
        stampLocal(moduleId, record(await load()) ?? {}),
      ),
    );
  }
}

function decodeModules(input: unknown): ModuleMap | undefined {
  const entries = record(input);
  if (entries === undefined) return undefined;
  const modules: ModuleMap = {};
  for (const [moduleId, load] of Object.entries(entries)) {
    if (typeof load !== "function") return undefined;
    modules[moduleId] = async () => {
      const exports = record(await Reflect.apply(load, undefined, []));
      if (exports === undefined)
        throw new EmbeddedDefinitionError(`Convex module ${moduleId} exports nothing.`);
      return exports;
    };
  }
  return modules;
}

/** Each device-only module's specifier, resolved from the generated module's own URL. */
function decodeLocalModules(input: unknown, url: string): LocalModuleMap | undefined {
  const entries = record(input);
  if (entries === undefined) return undefined;
  const localModules: LocalModuleMap = {};
  for (const [moduleId, specifier] of Object.entries(entries)) {
    if (typeof specifier !== "string") return undefined;
    const href = new URL(specifier, url).href;
    localModules[moduleId] = () => import(href);
  }
  return localModules;
}

function decodeManifest(input: unknown): RuntimeFunctionManifest | undefined {
  const modules = record(input);
  if (modules === undefined) return undefined;
  const manifest: RuntimeFunctionManifest = {};
  for (const [moduleId, functions] of Object.entries(modules)) {
    const entries = record(functions);
    if (entries === undefined) return undefined;
    const decoded: RuntimeFunctionManifest[string] = {};
    for (const [name, entry] of Object.entries(entries)) {
      const fields = record(entry);
      const kind = KINDS.find((each) => each === fields?.kind);
      const placement = PLACEMENTS.find((each) => each === fields?.placement);
      const visibility = VISIBILITIES.find((each) => each === fields?.visibility);
      if (kind === undefined || placement === undefined || visibility === undefined)
        return undefined;
      decoded[name] = { kind, placement, visibility };
    }
    manifest[moduleId] = decoded;
  }
  return manifest;
}
