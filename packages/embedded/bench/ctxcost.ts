import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

/** Bench-only: `node bench/ctxcost.ts <url> <rounds> [arms] [ks]`, each arm and k once a round, shuffled. */

const open = makeFunctionReference<"mutation", { arm: string; k: number; nonce: number }, null>(
  "ctxcost:open",
);
const ARMS = ["app-mutation", "app-query", "component-mutation", "component-query"];
const KS = [1, 4, 16, 60];

const [url = "", count = "30", armed = ARMS.join(","), ks = KS.join(",")] = process.argv.slice(2);
const client = new ConvexHttpClient(url);
const samples = [
  { arm: "app-mutation", k: 0 },
  ...armed.split(",").flatMap((arm) => ks.split(",").map((k) => ({ arm, k: Number(k) }))),
];
let nonce = Date.now();
for (let round = 0; round < Number(count); round += 1) {
  const order = samples
    .map((sample) => ({ sample, key: Math.random() }))
    .sort((a, b) => a.key - b.key);
  for (const { sample } of order) {
    nonce += 1;
    await client.mutation(open, { ...sample, nonce });
  }
  console.log("round", round, new Date().toISOString());
}
console.log("done");
