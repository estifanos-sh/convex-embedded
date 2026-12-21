/**
 * The TypeScript half of the engines' parity harness, run on Node by `run.ts --race gates`
 * (`bench/walker.config.ts` bundles it):
 *
 * - `chunk search <seeds>`, `chunk marks <seeds>`, `chunk hostile`, `chunk codec`,
 *   `chunk lists <seeds>` and the rest of the chunk core's searches run the chunk core's
 *   adversarial search, with and without marks, its hostile span, its codec fixtures, the lists,
 *   trees, keyed values and kinds, as `bench/merge/src/merge/chunk.rs` does (`walker/chunk.ts`
 *   and its ports): every line must match; `chunk oracle` folds the keyed register's traces for
 *   the Lean oracle (`walker/chunkoracle.ts`);
 * - `fold replay <trace.json>...` runs each trace through the order-independent fold, as
 *   `bench/merge/src/merge/fold.rs replay` does (`walker/fold.ts`): every line must match;
 * - `layouts <path>` reads the frozen sealed vectors `bench-core scale layouts <path>` wrote
 *   through the TypeScript port of their layout, each as the Rust port read it
 *   (`walker/layouts.ts`);
 * - `outcome <trace.json> [plain]` steps the outcome domain's trace through the deployment's
 *   step for the Lean oracle (`walker/outcome.ts`).
 */
import { ChunkParity } from "./walker/chunk";
import { FoldReplay } from "./walker/fold";
import { Layouts } from "./walker/layouts";
import { OutcomeReplay } from "./walker/outcome";

const [command, ...rest] = process.argv.slice(2);
if (command === "chunk") {
  if (!ChunkParity.run(rest)) process.exitCode = 1;
} else if (command === "fold" && rest[0] === "replay") {
  FoldReplay.run(rest.slice(1));
} else if (command === "outcome") {
  OutcomeReplay.run(rest);
} else if (command === "layouts") {
  if (!new Layouts(rest[0] ?? "").check()) process.exitCode = 1;
} else {
  process.stderr.write(
    "usage: walker chunk … | walker fold replay <trace.json>... | walker layouts <path> | walker outcome <trace.json> [plain]\n",
  );
  process.exitCode = 1;
}
