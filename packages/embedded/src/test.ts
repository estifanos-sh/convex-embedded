import type { GenericSchema, SchemaDefinition } from "convex/server";

import type { ComponentApi } from "./component/_generated/component";
import schema from "./component/schema";

/**
 * The component's function modules by path, as `convex-test` reads the `import.meta.glob` of a
 * component's directory: the `_generated` entry places their root. Each is the published module
 * Convex deploys, so a test runs the code a deployment does.
 */
const modules: Record<string, () => Promise<unknown>> = {
  "./component/_generated/component.js": () => import("./component/_generated/component"),
  "./component/protocol.js": () => import("./component/protocol"),
  "./component/rev.js": () => import("./component/rev"),
  "./component/rows.js": () => import("./component/rows"),
  "./component/sequencer.js": () => import("./component/sequencer"),
};

/** What `register` asks of a `convex-test` instance, `TestConvex` from `convexTest(...)`. */
export interface TestConvex {
  registerComponent<Api>(
    componentPath: string,
    schema: SchemaDefinition<GenericSchema, boolean>,
    glob: Record<string, () => Promise<unknown>>,
  ): Api;
}

/**
 * Registers the embedded component with a `convex-test` instance, as `app.use(embedded)` does in
 * `convex.config.ts`.
 *
 * @param t The test instance `convexTest(schema, modules)` returned.
 * @param name The component's name in `convex.config.ts`.
 * @returns The component's API, as `components.embedded` types it.
 */
export function register(t: TestConvex, name: string = "embedded"): ComponentApi {
  return t.registerComponent<ComponentApi>(name, schema, modules);
}

/** `register`, the component's `schema` and its function `modules`, for a test that wires the component itself. */
export default { register, schema, modules };
