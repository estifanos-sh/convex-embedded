import { EmbeddedDefinitionError } from "../lib/error";
import { packaged } from "../lib/packaged";
import { record, text } from "../lib/record";
import { stampLocal } from "../local/internal";
import { Carried } from "./carried";
import { Functions } from "../client/described";
import { access, readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

import type { StoreSchema } from "../storage/types";
import { BundleIdentity } from "../worker/identity";
import type { ThreadBundle } from "./host";
import type { Named } from "../../../../docs/spec/runtime/node.yaml";
import type { Trusted } from "../../../../docs/spec/runtime/pack/signature.yaml";

type LocalModuleMap = Record<string, () => Promise<unknown>>;

/** {@link Named} */
export class Application {
  constructor(
    readonly bundle: ThreadBundle,
    readonly functions: Functions,
    readonly storeSchema: () => Promise<StoreSchema>,
    private readonly localModules?: LocalModuleMap,
  ) {}

  /** {@link Named} */
  static async open(url: string): Promise<Application> {
    let exports: unknown;
    try {
      exports = await import(url);
    } catch (cause) {
      throw new EmbeddedDefinitionError(`ConvexEmbeddedClient could not load ${url}.`, { cause });
    }
    const carried = Carried.decode(record(exports)?.embeddedExecutable);
    const placed = (bundle: Omit<ThreadBundle, "root" | "icu">) =>
      (carried === undefined ? Application.installed(url) : carried.place()).then((place) => ({
        ...bundle,
        ...place,
      }));
    const decoded = Application.decode(exports, url);
    if (decoded === undefined) {
      throw new EmbeddedDefinitionError(
        `ConvexEmbeddedClient's application ${url} is not the bundler's _embedded/contract module; regenerate it.`,
      );
    }
    return new Application(
      await placed(decoded.bundle),
      decoded.functions,
      () => Application.layout(exports, url),
      decoded.localModules,
    );
  }

  private static async installed(
    url: string,
  ): Promise<{ root: string; icu: string; key?: string }> {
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
    return { root, icu, ...(await Application.key(url)) };
  }

  /** {@link Trusted} */
  private static async key(url: string): Promise<{ key?: string }> {
    try {
      return { key: await readFile(new URL(url.replace(/\.[^./]+$/, ".key")), "utf8") };
    } catch (error) {
      if (error instanceof Error && "code" in error && error.code === "ENOENT") return {};
      throw error;
    }
  }

  private static decode(
    input: unknown,
    url: string,
  ):
    | {
        bundle: Omit<ThreadBundle, "root" | "icu">;
        functions: Functions;
        localModules: LocalModuleMap;
      }
    | undefined {
    const exports = record(input);
    const moduleGraphHash = text(exports?.moduleGraphHash);
    const schemaHash = text(exports?.schemaHash);
    const functions = Functions.decode(exports?.embeddedManifest);
    const localModules = decodeLocalModules(exports?.localModules, url);
    if (
      moduleGraphHash === undefined ||
      schemaHash === undefined ||
      functions === undefined ||
      localModules === undefined
    )
      return undefined;
    return {
      bundle: { moduleGraphHash, schemaHash },
      functions,
      localModules,
    };
  }

  private static async layout(exports: unknown, url: string): Promise<StoreSchema> {
    const [{ EmbeddedSchema }, { RuntimeSchema }] = await Promise.all([
      import("../schema/define"),
      import("../schema/runtime"),
    ]);
    const schema = EmbeddedSchema.decode(record(exports)?.schema);
    if (schema === undefined)
      throw new EmbeddedDefinitionError(`${url} exports no embedded schema; regenerate it.`);
    return new RuntimeSchema(schema.analysis.storeSchema);
  }

  /** {@link Named} */
  get identity(): BundleIdentity {
    return new BundleIdentity(this.bundle.moduleGraphHash, this.bundle.schemaHash);
  }

  /** {@link Named} */
  async stamp(): Promise<void> {
    await Promise.all(
      Object.entries(this.localModules ?? {}).map(async ([moduleId, load]) =>
        stampLocal(moduleId, record(await load()) ?? {}),
      ),
    );
  }
}

/** {@link Named} */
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
