import type { ConvexClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { record } from "../src/lib/record";
import type { Replica } from "./linear/replica";
import type { Shown as ShownLaw } from "../../../docs/spec/queries/watches.yaml";
import type { Deployment } from "../../../docs/spec/mutations/online.yaml";
import type { Held, Release } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("nests:seed");
const list = makeFunctionReference<"query">("nests:list");
const seen = makeFunctionReference<"mutation">("nests:seen");
const touch = makeFunctionReference<"mutation">("nests:touch");
const held = makeFunctionReference<"query">("local/nests:held");

type Nest = { _id: string; body: string };

export type Shown = {
  watch: "held" | "dropped";
  shown: number;
  stored: number;
  read: { rows: number; got: boolean } | string;
  touched: string;
  deployment: string | undefined;
  refusal: string | undefined;
};

/**
 * The `nested` check's first stage, {@link ShownLaw}: what the store holds of rows a device watch
 * showed, kept and dropped ({@link Held}, {@link Release}), and what runs after read ({@link Deployment}).
 */
export class ShownStage {
  constructor(
    private readonly device: Replica,
    private readonly hosted: ConvexClient,
    private readonly settleMs: number,
  ) {}

  async run(calls: number): Promise<{ cases: Shown[]; failures: string[] }> {
    const failures: string[] = [];
    const cases: Shown[] = [];
    for (const watch of ["held", "dropped"] as const) {
      const run = `shown-${watch}-${crypto.randomUUID().slice(0, 8)}`;
      await this.hosted.mutation(seed, { run, from: 0, count: calls, body: "a" });
      let stop = () => {};
      const rows = await Promise.race([
        new Promise<Nest[]>((resolve) => {
          stop = this.device.watch<Nest[]>(list, { run }, (answer) => {
            if (answer.length === calls) resolve(answer);
          });
        }),
        new Promise<undefined>((resolve) => setTimeout(resolve, this.settleMs)),
      ]);
      if (rows === undefined) {
        stop();
        failures.push(`shown ${watch}: the watch did not answer ${calls} rows`);
        continue;
      }
      if (watch === "dropped") {
        stop();
        await Promise.race([
          this.device.idle(),
          new Promise((resolve) => setTimeout(resolve, this.settleMs)),
        ]);
      }
      const first = rows[0]?._id ?? "";
      const stored = Number(await this.device.query(held, { run }));
      const read = await this.device.mutation(seen, { run, id: first }).then(
        (answer) => ({
          rows: Number(record(answer)?.rows ?? -1),
          got: record(answer)?.got === true,
        }),
        (error: unknown) => String(error).slice(0, 200),
      );
      const touched = await this.device.mutation(touch, { id: first }).then(
        () => "resolved",
        (error: unknown) => String(error).slice(0, 200),
      );
      if (watch === "held") stop();
      let deployment: string | undefined;
      let unwatch = () => {};
      await Promise.race([
        new Promise<void>((resolve) => {
          unwatch = this.hosted.onUpdate(list, { run }, (there: Nest[]) => {
            deployment = there.find(({ _id }) => _id === first)?.body;
            if (deployment === "touched") resolve();
          });
        }),
        new Promise((resolve) => setTimeout(resolve, this.settleMs)),
      ]);
      unwatch();
      const refusal = this.device.pushes.error;
      const shown: Shown = {
        watch,
        shown: rows.length,
        stored,
        read,
        touched,
        deployment,
        refusal,
      };
      cases.push(shown);
      console.log(`nested: shown ${JSON.stringify(shown)}`);
      if (touched !== "resolved" || deployment !== "touched" || refusal !== undefined)
        failures.push(
          `shown ${watch}: a run refusing a row it cannot find: ${touched}, the deployment's body ${deployment}, refused ${refusal}`,
        );
      if (
        watch === "held" &&
        (stored !== calls || typeof read === "string" || read.rows !== calls || !read.got)
      )
        failures.push(
          `shown held: the watch showed ${calls} rows, the store holds ${stored}, a run after it read ${JSON.stringify(read)}`,
        );
    }
    return { cases, failures };
  }
}
