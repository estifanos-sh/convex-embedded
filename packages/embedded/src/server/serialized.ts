import { EmbeddedDefinitionError } from "../lib/error";
import { decodeAnalysis } from "../schema/analysis";
import type { EmbeddedSchema, EmbeddedSchemaAnalysis } from "../schema/define";
import type { Analysis } from "../../../../docs/engineering/size.yaml";

/**
 * {@link Analysis}: a schema's analysis as the bundler generates it, the JSON its own build wrote,
 * parsed at the first read, so a context that reads none parses none.
 */
export class Serialized implements Pick<EmbeddedSchema, "analysis"> {
  constructor(private readonly text: string) {}

  get analysis(): EmbeddedSchemaAnalysis {
    const parsed: unknown = JSON.parse(this.text);
    const analysis = decodeAnalysis(parsed);
    if (analysis === undefined)
      throw new EmbeddedDefinitionError(
        "_embedded/schema.ts holds no schema analysis this package reads: regenerate it.",
      );
    return analysis;
  }
}
