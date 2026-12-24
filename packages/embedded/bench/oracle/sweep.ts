/**
 * `sweep [kind] [axis]`: the deployment's growth sweep ({@link Growth.sweep}) over every kind and
 * axis, or over the one named, each failure printed. The rows of the whole push path run only over
 * every kind and the items axis.
 */
import { AXES, Growth, KINDS } from "./growth";

const [kind, axis] = process.argv.slice(2);
const kinds = KINDS.filter((each) => kind === undefined || kind === each);
const axes = AXES.map(([each]) => each).filter((each) => axis === undefined || axis === each);
const held = await Growth.sweep(kinds, axes, (line) => {
  process.stdout.write(`${line}\n`);
});
process.exitCode = held ? 0 : 1;
