import { EmbeddedDefinitionError } from "../lib/error";
import { packaged } from "../lib/packaged";
import { record, text } from "../lib/record";
import { stampLocal } from "../local/internal";
import { Carried } from "./carried";
import { access } from "node:fs/promises";
import { fileURLToPath } from "node:url";

import { EmbeddedSchema } from "../schema/define";
import { RuntimeSchema } from "../schema/runtime";
import { BundleIdentity } from "../worker/identity";
import type { WorkerBundle } from "../worker/runtime";

type LocalModuleMap = Record<string, () => Promise<unknown>>;

/**
 * The application a Node or Bun worker runs: what the bundler's generated contract
 * (`embedded.generated.ts`) exports, its schema, its device-only modules and its module graph hash,
 * as one bundle. Both realms load it: the worker runs it, and the main thread names its device-only
 * functions with it, since a call names a local function by the reference its module was stamped
 * with in the realm that holds it.
 */
export class Application {
  constructor(
    readonly bundle: WorkerBundle & {
      readonly moduleGraphHash: string;
      /** The application's device-only modules, which the main thread names its functions by. */
      readonly localModules?: LocalModuleMap;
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
    if (application === undefined) {
      throw new EmbeddedDefinitionError(
        `ConvexEmbeddedClient's application ${url} is not the bundler's embedded.generated module; regenerate it.`,
      );
    }
    const carried = Carried.decode(record(exports)?.embeddedExecutable);
    const placed = carried === undefined ? await Application.installed(url) : await carried.place();
    application.bundle.root = placed.root;
    application.bundle.icu = placed.icu;
    return application;
  }

  /** The pack beside the generated module at `url` and the package's ICU data. */
  private static async installed(url: string): Promise<{ root: string; icu: string }> {
    const root = fileURLToPath(new URL(url.replace(/\.[^./]+$/, ".pack/manifest")));
    try {
      await access(root);
    } catch (cause) {
      throw new EmbeddedDefinitionError(
        `ConvexEmbeddedClient could not read the device pack ${root}; build the application with the bundler adapter.`,
        { cause },
      );
    }
    const icu = packaged("icu", "icu.dat");
    if (icu === undefined)
      throw new EmbeddedDefinitionError(
        "The ICU data (dist/icu/icu.dat) is not part of this installation of the package.",
      );
    return { root, icu };
  }

  /** The application a generated module's exports are, or `undefined` for any other module. */
  static decode(input: unknown, url: string): Application | undefined {
    const exports = record(input);
    const schema = EmbeddedSchema.decode(exports?.schema);
    const moduleGraphHash = text(exports?.moduleGraphHash);
    const key = text(exports?.packKey);
    const localModules = decodeLocalModules(exports?.localModules, url);
    if (schema === undefined || moduleGraphHash === undefined || localModules === undefined)
      return undefined;
    const storeSchema = RuntimeSchema.join(schema.analysis.storeSchema);
    const schemaHash = storeSchema.hash;
    if (schemaHash === undefined) return undefined;
    return new Application(
      {
        localModules,
        moduleGraphHash,
        root: "",
        storeSchema,
        ...(key === undefined ? {} : { key }),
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
