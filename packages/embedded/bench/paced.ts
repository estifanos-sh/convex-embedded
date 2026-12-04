import type { ConvexHttpClient } from "convex/browser";
import type { FunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { Code } from "./code";

/**
 * The deployment's mutations a check seeds or marks with, each run again while Convex refuses it
 * `TooManyWrites`: a cloud deployment writes at most 8 MiB a second, so a write past it is sent
 * again on the refusal, matched by the code Convex answers it with. Convex checks that limit
 * before the mutation's handler runs and drops its transaction, so the refusal committed nothing,
 * and backs off and retries the mutation itself before answering it (convex-backend
 * `crates/application/src/application_function_runner/mod.rs` at 221545df:
 * `acquire_mutation_permit`, `run_mutation_inner`, and the mutation loop's `TooManyWrites` arm);
 * its client retries no failed mutation, so the refusal's round trip is the wait: no timer stands
 * between the two.
 */
export class Paced {
  static readonly #LIMITED = "TooManyWrites";

  constructor(private readonly hosted: ConvexHttpClient) {}

  async mutation(
    reference: FunctionReference<"mutation">,
    args: Record<string, Value>,
  ): Promise<unknown> {
    for (;;) {
      const ran = await this.hosted.mutation(reference, args).then(
        (result: unknown) => ({ result }),
        (error: unknown) => {
          if (Code.decode(error) === Paced.#LIMITED) return undefined;
          throw error;
        },
      );
      if (ran !== undefined) return ran.result;
    }
  }
}
