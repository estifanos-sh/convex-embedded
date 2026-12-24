/**
 * `sweep [kind] [axis]`: the deployment's growth sweep ({@link Growth.sweep}) over every kind and
 * axis, or over the one named, each failure printed. The rows of the whole push path run only over
 * every kind and the items axis. A name that selects no kind or no axis fails, for it judges nothing.
 */
import { AXES, Growth, KINDS } from "./growth";

const [kind, axis] = process.argv.slice(2);
const kinds = KINDS.filter((each) => kind === undefined || kind === each);
const axes = AXES.map(([each]) => each).filter((each) => axis === undefined || axis === each);
const say = (line: string): void => {
  process.stdout.write(`${line}\n`);
};
if (kinds.length === 0 || axes.length === 0) {
  say(
    `growth: RED deployment \`sweep ${process.argv.slice(2).join(" ")}\` names no row: kinds ${KINDS.join(", ")}; axes ${AXES.map(([each]) => each).join(", ")}`,
  );
  process.exitCode = 1;
} else process.exitCode = (await Growth.sweep(kinds, axes, say)) ? 0 : 1;
