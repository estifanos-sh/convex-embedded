import type { ModuleMap } from "../runtime/registry";

/** The component modules a replica runs in-process; the protocol stays on the deployment. */
export const embeddedComponentModules: ModuleMap = {
  rev: () => import("./rev"),
};
