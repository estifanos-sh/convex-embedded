import type {
  DeploymentMetadata,
  FunctionMetadata,
  FunctionType,
  FunctionVisibility,
} from "convex/server";

import { EmbeddedOfflineError } from "../lib/error";
import type { DeploymentSurface } from "../storage/types";

/**
 * What a run's `ctx.meta` answers about its function and its deployment, as Convex's does
 * (convex-js `server/meta.ts`, convex-backend `isolate/src/environment/udf/async_syscall.rs`
 * `function_metadata`, `deployment_metadata`). The deployment's metadata is what it answered when
 * the store last connected to it; a device that has never connected cannot know it.
 */
export class Metadata {
  constructor(
    private readonly deployments: DeploymentSurface,
    private readonly name: string,
    private readonly componentPath: string,
    private readonly type: FunctionType,
    private readonly visibility: FunctionVisibility,
  ) {}

  /** Convex's name: the module's path without `.js`, a default export named by its module alone. */
  function(): FunctionMetadata {
    const at = this.name.indexOf(":");
    const module = (at < 0 ? this.name : this.name.slice(0, at)).replace(/\.js$/, "");
    const exported = at < 0 ? "default" : this.name.slice(at + 1);
    return {
      name: exported === "default" ? module : `${module}:${exported}`,
      componentPath: this.componentPath,
      type: this.type,
      visibility: this.visibility,
    };
  }

  async deployment(): Promise<DeploymentMetadata> {
    const held = await this.deployments.read();
    if (held === undefined)
      throw new EmbeddedOfflineError(
        "The device has not connected to its deployment yet, so it does not know the deployment's metadata.",
      );
    return held;
  }
}
