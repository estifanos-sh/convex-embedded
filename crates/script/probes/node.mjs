// Runs every coverage row that V8 decides under Node and prints one JSON line a row: its name and
// its answer, or what it threw, as `examples/probe.rs coverage` prints QuickJS-ng's.
import { answer, rows } from "./coverage.js";

for (const row of rows) {
  if (row.expect !== "v8") continue;
  let got;
  try {
    got = answer(await row.run({}, {}));
  } catch (error) {
    got = `threw ${error?.name}: ${error?.message}`;
  }
  process.stdout.write(`${JSON.stringify({ name: row.name, answer: got })}\n`);
}
