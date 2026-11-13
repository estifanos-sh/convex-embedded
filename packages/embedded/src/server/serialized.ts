import type { EmbeddedSchema, EmbeddedSchemaAnalysis } from "../schema/define";
import type { Analysis } from "../../../../docs/engineering/size.yaml";

/**
 * {@link Analysis}: a schema's analysis as the bundler generates it, the JSON its own build wrote,
 * parsed at the first read, so a context that reads none parses none.
 */
export class Serialized implements Pick<EmbeddedSchema, "analysis"> {
  constructor(private readonly text: string) {}

  get analysis(): EmbeddedSchemaAnalysis {
    const analysis: EmbeddedSchemaAnalysis = JSON.parse(this.text);
    return analysis;
  }
}
