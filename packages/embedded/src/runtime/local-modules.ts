import { record } from "../lib/record";
import { localGraphHash, localReferenceName } from "../local/internal";
import type { LocalModuleMap } from "./registry";

/** The device-only modules a client bundles, loaded once, with every stamped setup identity. */
export class LocalModules {
  private constructor(
    readonly modules: LocalModuleMap,
    readonly setupIdentities: Readonly<Record<string, string>>,
  ) {}

  /** Loads every module; `prefix` namespaces the keys the runtime addresses them by. */
  static async open(loaders: LocalModuleMap, prefix = ""): Promise<LocalModules> {
    const setupIdentities: Record<string, string> = {};
    const entries = await Promise.all(
      Object.entries(loaders).map(async ([modulePath, load]) => {
        const loaded = record(await load());
        for (const value of Object.values(loaded ?? {})) {
          const reference = localReferenceName(value);
          const graphHash = localGraphHash(value);
          if (reference !== undefined && graphHash !== undefined) {
            setupIdentities[reference] = graphHash;
          }
        }
        return [`${prefix}${modulePath}`, async () => loaded] as const;
      }),
    );
    return new LocalModules(Object.fromEntries(entries), setupIdentities);
  }
}
