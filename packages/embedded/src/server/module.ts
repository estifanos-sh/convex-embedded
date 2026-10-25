import type { EmbeddedSchema } from "../schema/define";
import type { DefineEmbeddedOptions } from "./define";
import { Deployment } from "./deployment";
import { Installation } from "./installation";
import { Surface } from "./surface";

/**
 * One application module's replicated builders and revision helpers, as its generated
 * `embeddedTransport/<module>.replicated.ts` builds them: over a manifest of that module's own
 * functions and of every function its handlers can reach, and without the `pull`, `push` and
 * `page` endpoints, which `convex/embedded.ts` alone builds with the whole manifest. A change to
 * another module's functions leaves this module's bundle as it was.
 *
 * @typeParam Schema The schema supplied to `defineEmbedded`.
 */
export class Module<Schema extends EmbeddedSchema = EmbeddedSchema> extends Surface<Schema> {
  constructor(options: DefineEmbeddedOptions<Schema>) {
    super(new Installation(options), new Deployment());
  }
}
