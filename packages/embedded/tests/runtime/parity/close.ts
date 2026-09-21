import { makeFunctionReference } from "convex/server";
import { expect, test } from "vitest";

import { EmbeddedClosedError } from "../../../src/lib/error";
import { ConvexEmbeddedClient } from "../../../src/node";
import { nativeModule } from "../../testkit/native";
import { embeddedModule, embeddedSchema } from "../../testkit/parity";
import { temporaryPath } from "../../testkit/runtime";

const seed = makeFunctionReference<"mutation">("parity:seed");
const count = makeFunctionReference<"query">("parity:countItems");

// A hosted Convex client settles every mutation it accepted before `close` resolves, and refuses
// calls after it; the embedded client owes the same to a mutation it accepted while open.
test("close settles a mutation already accepted and refuses the next call", async () => {
  const options = {
    modules: { parity: embeddedModule },
    native: nativeModule(),
    path: temporaryPath("parity_close"),
    schema: embeddedSchema,
  };
  const client = new ConvexEmbeddedClient(options);
  await client.open();
  const docs = Array.from({ length: 50 }, (_, rank) => ({ kind: "c", rank }));
  const running = client.mutation(seed, { docs });
  const closing = client.close();
  await expect(running).resolves.toHaveLength(50);
  await closing;
  await expect(client.query(count, {})).rejects.toBeInstanceOf(EmbeddedClosedError);
  await expect(client.mutation(seed, { docs: [] })).rejects.toBeInstanceOf(EmbeddedClosedError);

  const reopened = new ConvexEmbeddedClient(options);
  await reopened.open();
  await expect(reopened.query(count, {})).resolves.toBe(50);
  await reopened.close();
});
