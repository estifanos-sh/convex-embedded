import type { EmbeddedSchema } from "../schema/define";
import { Deployment } from "./deployment";
import { Mounted, type ModuleOptions } from "./mounted";

export type { ModuleOptions, MutationCtxOf, QueryCtxOf } from "./mounted";

/** A replicated module's builders. */
export class Module<Schema extends EmbeddedSchema = EmbeddedSchema> extends Mounted<Schema> {
  constructor(options: ModuleOptions) {
    super(options, new Deployment());
  }
}
