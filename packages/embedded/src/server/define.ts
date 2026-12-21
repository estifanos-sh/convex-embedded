import type { ComponentApi } from "../component/_generated/component";
import { EmbeddedDefinitionError } from "../lib/error";
import { encodeAnalysis } from "../schema/analysis";
import type { EmbeddedSchema, MergeField } from "../schema/define";
import { decodeContexts, decodeStamp } from "../schema/stamp";
import { Computed } from "./computed";
import { Deployment } from "./deployment";
import { Installation } from "./installation";
import { Admit } from "./admit";
import { Pull } from "./pull";
import { Push } from "./push";
import { Queries } from "./queries";
import type { FunctionManifest } from "./query";
import { Surface } from "./surface";
import type { Drift } from "../../../../docs/engineering/size.yaml";

export type EmbeddedComponent = ComponentApi<string | undefined>;
export type MergeFields = ReadonlyMap<string, ReadonlyMap<string, MergeField>>;

export type DefineEmbeddedOptions<Schema extends EmbeddedSchema> = {
  component: EmbeddedComponent;
  manifest?: FunctionManifest;
  schema: Schema;
  /** docs/spec/sync/pages.yaml, Reduced */
  modules: Readonly<Record<string, Readonly<Record<string, unknown>>>>;
};

export class Embedded<Schema extends EmbeddedSchema = EmbeddedSchema> extends Surface<Schema> {
  readonly pull: Pull["query"];
  readonly push: Push["mutation"];
  readonly admit: Admit["query"];
  // docs/engineering/size.yaml, Drift
  /** {@link Drift} */
  constructor(options: DefineEmbeddedOptions<Schema>) {
    const written = decodeStamp(options.manifest);
    if (
      written !== undefined &&
      JSON.stringify(written) !== JSON.stringify(encodeAnalysis(options.schema.analysis))
    )
      throw new EmbeddedDefinitionError(
        "convex/schema.ts changed since the bundler wrote convex/_embedded/: rebuild to regenerate them.",
      );
    const installation = new Installation({
      ...options,
      schema: new Computed(options.schema),
      contexts: decodeContexts(options.manifest),
      queries: new Queries(options),
    });
    super(installation, new Deployment());
    this.pull = new Pull(installation).query;
    this.push = new Push(installation).mutation;
    this.admit = new Admit(installation).query;
    for (const endpoint of [this.pull, this.push, this.admit])
      Object.assign(endpoint, { __embeddedPlacement: "transport" });
  }
}

export function defineEmbedded<Schema extends EmbeddedSchema>(
  options: DefineEmbeddedOptions<Schema>,
): Embedded<Schema> {
  return new Embedded(options);
}
