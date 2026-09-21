import { record } from "../lib/record";
import type { LocalModuleMap } from "./registry";

/** The device-only modules a client bundles, loaded once. */
export class LocalModules {
  private constructor(readonly modules: LocalModuleMap) {}

  /** Loads every module; `prefix` namespaces the keys the runtime addresses them by. */
  static async open(loaders: LocalModuleMap, prefix = ""): Promise<LocalModules> {
    const entries = await Promise.all(
      Object.entries(loaders).map(async ([modulePath, load]) => {
        const loaded = record(await load());
        return [`${prefix}${modulePath}`, async () => loaded] as const;
      }),
    );
    return new LocalModules(Object.fromEntries(entries));
  }
}
