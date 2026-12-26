/**
 * The TypeScript half of the engines' parity harness, run on Node by `run.ts --race gates`
 * (`bench/walker.config.ts` bundles it): `chunk kinds <seeds>` runs the chunk core's kinds search as
 * `bench/merge/src/merge/chunk.rs` does (`walker/chunk.ts`): every line must match.
 */
import { ChunkParity } from "./walker/chunk";

const [command, ...rest] = process.argv.slice(2);
if (command === "chunk") {
  if (!ChunkParity.run(rest)) process.exitCode = 1;
} else {
  process.stderr.write("usage: walker chunk …\n");
  process.exitCode = 1;
}
