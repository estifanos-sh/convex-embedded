import type { EmbeddedSchema } from "../../schema/define";
import type { DefineEmbeddedOptions } from "../define";
import { Installation } from "../installation";
import { Surface } from "../surface";
import { Device } from "./registrar";

/**
 * An embedded application as a device's build reads it: the replicated builders and revision
 * helpers. The `pull`, `push` and `page` endpoints run on the deployment alone, so a device's
 * build holds none of them.
 */
export class Embedded<Schema extends EmbeddedSchema = EmbeddedSchema> extends Surface<Schema> {
  constructor(options: DefineEmbeddedOptions<Schema>) {
    super(new Installation(options), new Device());
  }
}

export function defineEmbedded<Schema extends EmbeddedSchema>(
  options: DefineEmbeddedOptions<Schema>,
): Embedded<Schema> {
  return new Embedded(options);
}
