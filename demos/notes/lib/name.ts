import type { ConvexReactClient } from "convex/react";

import { api } from "../convex/_generated/api.ts";
import type { Id } from "../convex/_generated/dataModel.ts";

/**
 * Seals a new private space's name once the device holds the rows `spaces.seal` reads: the
 * space with its membership, and its name row. A call with a sealed argument is never handed to
 * the deployment to decide (docs/spec/fields/sealed.yaml, Unkeyed), so on rows the device does not
 * hold it refuses `NOT_FOUND` and the name stays unsealed. Each wait ends on its query's answer; a
 * refusal of either read, or of the seal, is thrown for the caller to show.
 */
export async function sealName(
  client: Pick<ConvexReactClient, "watchQuery" | "mutation">,
  space: Id<"spaces">,
  name: string,
): Promise<void> {
  const watches = [
    client.watchQuery(api.spaces.get, { id: space }),
    client.watchQuery(api.spaces.name, { id: space }),
  ];
  const stops: (() => void)[] = [];
  try {
    await Promise.all(
      watches.map(
        (watch) =>
          new Promise<void>((resolve, reject) => {
            const check = (): void => {
              try {
                if (watch.localQueryResult() != null) resolve();
              } catch (error) {
                reject(error);
              }
            };
            stops.push(watch.onUpdate(check));
            check();
          }),
      ),
    );
    await client.mutation(api.spaces.seal, { space, sealed: name });
  } finally {
    for (const stop of stops) stop();
  }
}
