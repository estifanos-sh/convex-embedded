import type { EmbeddedSchema } from "../../schema/define";
import { Computed } from "../computed";
import type { DefineEmbeddedOptions } from "../define";
import { Installation } from "../installation";
import { Serialized } from "../serialized";
import type { ModuleOptions } from "../module";
import { Surface } from "../surface";
import { Device } from "./registrar";

/**
 * An embedded application as a device's build reads it: the replicated builders and revision
 * helpers. The `pull`, `push` and `page` endpoints run on the deployment alone, so a device's
 * build holds none of them.
 */
export class Embedded<Schema extends EmbeddedSchema = EmbeddedSchema> extends Surface<Schema> {
  constructor(options: DefineEmbeddedOptions<Schema>) {
    super(new Installation({ ...options, schema: new Computed(options.schema) }), new Device());
  }
}

/**
 * One application module's builders as a device's build reads them, which the bundler substitutes
 * for the deployment's (`../module.ts`) that the module's generated `_embedded/<module>.ts`
 * imports; a device's registration reads no manifest.
 */
export class Module<Schema extends EmbeddedSchema = EmbeddedSchema> extends Surface<Schema> {
  constructor({ component, analysis }: ModuleOptions) {
    super(new Installation({ component, schema: new Serialized(analysis) }), new Device());
  }
}

/**
 * The device build's `defineEmbedded`, which the bundler substitutes for the application's own
 * (`./server`) in the bundle a device runs; the options are the same.
 */
export function defineEmbedded<Schema extends EmbeddedSchema>(
  options: DefineEmbeddedOptions<Schema>,
): Embedded<Schema> {
  return new Embedded(options);
}
