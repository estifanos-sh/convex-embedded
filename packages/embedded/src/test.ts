import type { GenericSchema, SchemaDefinition } from "convex/server";

import type { ComponentApi } from "./component/_generated/component";
import schema from "./component/schema";
import type { Tested } from "../../../docs/spec/runtime/entries.yaml";

/** {@link Tested} */
const modules: Record<string, () => Promise<unknown>> = {
  "./component/_generated/component.js": () => import("./component/_generated/component"),
  "./component/protocol.js": () => import("./component/protocol"),
  "./component/receipts.js": () => import("./component/receipts"),
  "./component/rev.js": () => import("./component/rev"),
  "./component/fields.js": () => import("./component/fields"),
  "./component/steps.js": () => import("./component/steps"),
};

/** {@link Tested} */
export interface TestConvex {
  registerComponent: <ComponentApi = unknown>(
    componentPath: string,
    schema: SchemaDefinition<GenericSchema, boolean>,
    glob: Record<string, () => Promise<unknown>>,
  ) => ComponentApi;
}

/** {@link Tested} */
export function register(t: TestConvex, name: string = "embedded"): ComponentApi {
  return t.registerComponent<ComponentApi>(name, schema, modules);
}

/** {@link Tested} */
export default { register, schema, modules };
