import type { ConvexHttpClient } from "convex/browser";
import type { FunctionReference } from "convex/server";
import type { Value } from "convex/values";

/**
 * The deployment's mutations a check seeds or marks with, each run again while Convex refuses it
 * `TooManyWrites`: a cloud deployment writes at most 8 MiB a second, so a write past it is sent
 * again on the refusal, whose round trip is the wait: no timer stands between the two.
 */
export class Paced {
  constructor(private readonly hosted: ConvexHttpClient) {}

  async mutation(
    reference: FunctionReference<"mutation">,
    args: Record<string, Value>,
  ): Promise<unknown> {
    for (;;) {
      const ran = await this.hosted.mutation(reference, args).then(
        (result: unknown) => ({ result }),
        (error: unknown) => {
          if (String(error).includes("TooManyWrites")) return undefined;
          throw error;
        },
      );
      if (ran !== undefined) return ran.result;
    }
  }
}
