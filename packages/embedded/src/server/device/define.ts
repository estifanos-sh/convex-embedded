import type { EmbeddedSchema } from "../../schema/define";
import { Computed } from "../computed";
import type { DefineEmbeddedOptions } from "../define";
import { Installation } from "../installation";
import { Serialized } from "../serialized";
import type { ModuleOptions } from "../module";
import { Surface } from "../surface";
import { Device } from "./registrar";

export class Embedded<Schema extends EmbeddedSchema = EmbeddedSchema> extends Surface<Schema> {
  constructor(options: DefineEmbeddedOptions<Schema>) {
    super(new Installation({ ...options, schema: new Computed(options.schema) }), new Device());
  }
}

export class Module<Schema extends EmbeddedSchema = EmbeddedSchema> extends Surface<Schema> {
  constructor({ component, analysis }: ModuleOptions) {
    super(new Installation({ component, schema: new Serialized(analysis) }), new Device());
  }
}

export function defineEmbedded<Schema extends EmbeddedSchema>(
  options: DefineEmbeddedOptions<Schema>,
): Embedded<Schema> {
  return new Embedded(options);
}
