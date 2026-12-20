/**
 * {@link Hold}: one record's step as a walker row hands it to `Runs.run`, and the call's state the
 * next record's step carries from what this one answered, as `component/crossing.ts` carries it.
 */
import { Meter } from "../../src/component/meter";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import type { Step, Stepped } from "../../src/server/batch";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";

export const stepOf = (functionName: string, args: unknown, counter: number): Step => ({
  replicaId: "1".repeat(32),
  replicaRoot: "1".repeat(32),
  contractId: CURRENT_WIRE_CONTRACT_ID,
  epoch: null,
  acked: 0,
  seq: counter + 1,
  pushed: {
    functionName,
    counter,
    clock: counter,
    minted: 0,
    fields: [],
    logicalFingerprint: "",
    mutationTime: counter,
    randomSeed: "0".repeat(32),
    inserts: "",
    schedules: [],
    uploads: [],
    files: [],
    revisionCheckpoints: [],
  },
  functionName,
  args,
  rows: [],
  written: [],
  tails: [],
  woken: [],
  named: [],
  numbers: [],
  roots: [],
  unmetered: Meter.UNREAD,
  minted: [],
  left: [],
  expected: [],
  files: [],
  patch: { rendered: [] },
});

/** `next` carrying what `stepped` left of the call: the rows its records wrote, the fields they
 * woke, their lineages and table numbers, and what they left of held fields. */
export const carried = (next: Step, before: Step, stepped: Stepped): Step => {
  const left = new Map(
    [...before.left, ...(stepped.held?.left ?? [])].map((leaving) => [
      `${leaving.table}\u0000${leaving.rowId}\u0000${leaving.name}`,
      leaving,
    ]),
  );
  const written = new Map(
    [...before.written, ...stepped.written].map((row) => [`${row.table}\u0000${row.rowId}`, row]),
  );
  const woken = new Map([...before.woken, ...stepped.woken].map(({ field, job }) => [field, job]));
  return {
    ...next,
    written: [...written.values()],
    woken: [...woken].map(([field, job]) => ({ field, job })),
    named: stepped.named,
    numbers: stepped.numbers,
    roots: stepped.roots,
    unmetered: stepped.unmetered,
    born: [...(before.born ?? []), ...(stepped.held?.born ?? [])],
    left: [...left.values()],
    patch: { rendered: [] },
  };
};
