import type { EmbeddedSchema } from "../../schema/define";
import { Installation } from "../installation";
import type { ModuleOptions } from "../module";
import { Serialized } from "../serialized";
import { Surface } from "../surface";
import { Device } from "./registrar";

export class Module<Schema extends EmbeddedSchema = EmbeddedSchema> extends Surface<Schema> {
  constructor({ component, analysis }: ModuleOptions) {
    super(new Installation({ component, schema: new Serialized(analysis) }), new Device());
  }
}
