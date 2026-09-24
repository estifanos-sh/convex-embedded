import { defaultProjectLanes, runProjectLaneMain } from "./lane.ts";

let failed = false;
for (const lane of defaultProjectLanes) {
  runProjectLaneMain(lane, undefined, (code) => {
    failed ||= code !== 0;
  });
}
process.exitCode = failed ? 1 : 0;
