import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { EmbeddedError } from "../src/lib/error";
import { record, text } from "../src/lib/record";
import { Replica } from "./linear/replica";
import type { Speaks } from "./linear/tamper";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Identities } from "../../../docs/spec/sync/contracts.yaml";

const seed = makeFunctionReference<"mutation">("refused:seed");
const rows = makeFunctionReference<"query">("refused:rows");
const kept = makeFunctionReference<"query">("sequencer:kept");
const unpin = makeFunctionReference<"mutation">("sequencer:unpin");

const MISMATCH = "EMBEDDED_PROTOCOL_MISMATCH";

type Json = Record<string, unknown>;
type Row = { n: number; body: string };
type Counts = { connects: number; identities: number };

/** What one direction of the check observed. */
interface Observed {
  speaks: Speaks;
  code: string | undefined;
  data: unknown;
  answersBeforeError: number;
  queryCode: string | undefined;
  deployedQueryCode: string | undefined;
  deployedMutationCode: string | undefined;
  statusCode: string | undefined;
  inflightMutations: number;
  heldByDeployment: number;
  mismatched: Counts;
  reconnected: Counts;
  reconnectCode: string | undefined;
  landed: boolean;
  mismatchedMs: number;
  failures: string[];
}

/**
 * The `mismatch` product check: {@link Identities} (a device against a deployment of another
 * wire contract), Principles 1, 3, 4, 5 and 8 on one device, in each direction: the device built
 * against another contract (`device`: every contract id it sends names a foreign one, which the
 * deployment refuses), and the deployment built against another (`deployment`: the identity
 * answer the device receives is the refusal such a deployment answers it with). Both are what the
 * wire carries for a client and a deployment one release apart, whichever side is newer
 * (`linear/tamper.ts`, `Speaks`).
 *
 * 1. `refusal`: the device opens a held query: it answers `EMBEDDED_PROTOCOL_MISMATCH` once, with
 *    the expected and received contracts, after one connection and one identity read, and no rows
 *    before it; a query call answers the same, as do a watch of a query and a mutation of the
 *    deployment's alone, and replication reads `error` with the code.
 * 2. `write`: a replicated mutation commits on the device and stays queued there, unsent: the
 *    deployment holds none of it, and replication counts it in flight; nothing reconnects for it.
 * 3. `reconnect`: the network drops and returns: that event, and nothing else, connects once more
 *    and reads the identity once more, refused again.
 * 4. `update`: the store opens on a build of the deployment's contract: the kept write lands on the
 *    deployment, and the held query answers every row.
 */
export class MismatchCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { scale, out } = this.setting;
    const verdict = new Verdict(out, scale, "mismatch");
    const observed: Observed[] = [];
    for (const speaks of ["device", "deployment", "older"] as const) {
      observed.push(await this.direction(speaks, verdict));
    }
    const failures = observed.flatMap((seen) =>
      seen.failures.map((failure) => `${seen.speaks}: ${failure}`),
    );
    const report = {
      browser: "node",
      rows: [],
      scale,
      directions: observed,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.mismatch.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    console.log(`check mismatch: ${JSON.stringify(report)}`);
    if (failures.length > 0) {
      console.error(`check mismatch: ${failures.join("; ")}`);
      process.exitCode = 1;
    }
  }

  private async direction(speaks: Speaks, verdict: Verdict): Promise<Observed> {
    const { url, scale, stores, guardMs } = this.setting;
    let phase = "seed";
    const counts: Counts = { connects: 0, identities: 0 };
    const errors: unknown[] = [];
    const answers: Row[][] = [];
    const guard = setTimeout(
      () =>
        verdict.fail(
          `the mismatch check (${speaks}) stalled past its guard at ${phase}: ${answers.length} answers, ${errors.length} errors, ${JSON.stringify(counts)}, ${JSON.stringify(device.state())}`,
        ),
      guardMs,
    );
    const run = crypto.randomUUID().slice(0, 8);
    const side = `${run}:kept`;
    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(seed, { run, count: scale });
    const path = join(stores, `mismatch-${speaks}-${run}.db`);
    let identified = (): void => {};
    const sent = (text: string): void => {
      const frame = JSON.parse(text) as Json;
      if (frame.type === "Connect") counts.connects += 1;
      if (frame.type !== "ModifyQuerySet") return;
      for (const change of (frame.modifications as Json[]) ?? []) {
        if (change.type !== "Add" || change.udfPath !== "embedded:pull") continue;
        const [first] = (change.args as Json[] | undefined) ?? [];
        if ((first?.request as Json | undefined)?.kind !== "identity") continue;
        counts.identities += 1;
        identified();
      }
    };
    let device = new Replica(path, url, { speaks, taps: { sent } });

    phase = "refusal";
    const started = performance.now();
    await device.open(true);
    const args = { run };
    let refused = (): void => {};
    const refusal = new Promise<void>((resolve) => (refused = resolve));
    const stop = device.watch<Row[]>(
      rows,
      args,
      (answer) => answers.push(answer),
      (error) => {
        errors.push(error);
        refused();
      },
    );
    await refusal;
    const answersBeforeError = answers.length;
    const [first] = errors;
    const code = first instanceof EmbeddedError ? first.code : undefined;
    const data = first instanceof EmbeddedError ? first.data : undefined;
    const queryCode = await device.query(rows, args).then(
      () => undefined,
      (error: unknown) => (error instanceof EmbeddedError ? error.code : String(error)),
    );
    let unwatch = (): void => {};
    const deployedQueryCode = await new Promise<string | undefined>((resolve) => {
      unwatch = device.watch(
        kept,
        { field: run },
        () => {},
        (error) => resolve(error instanceof EmbeddedError ? error.code : String(error)),
      );
    });
    unwatch();
    const deployedMutationCode = await device.mutation(unpin, { replicaId: run }).then(
      () => undefined,
      (error: unknown) => (error instanceof EmbeddedError ? error.code : String(error)),
    );
    await device.replication((state) => state.status === "error");
    const statusCode = replicationCode(device.state());

    phase = "write";
    await device.mutation(seed, { run: side, count: 1 });
    const inflightMutations = inflight(device.state());
    const heldByDeployment = ((await hosted.query(rows, { run: side })) as Row[]).length;
    const mismatched = { ...counts };
    const mismatchedMs = Math.round(performance.now() - started);
    const errorsBeforeReconnect = errors.length;

    phase = "reconnect";
    const reread = new Promise<void>((resolve) => (identified = resolve));
    await device.online(false);
    await device.online(true);
    await reread;
    await device.replication((state) => state.status === "error");
    const reconnected = { connects: counts.connects, identities: counts.identities };
    const reconnectCode = replicationCode(device.state());
    stop();
    await device.close();

    phase = "update";
    device = new Replica(path, url, { taps: { sent } });
    await device.open(true);
    const landed = await device.until<Row[]>(rows, args, (answer) => answer.length === scale);
    await device.idle();
    const keptRows = (await hosted.query(rows, { run: side })) as Row[];
    await device.close();
    await device.destroy();
    clearTimeout(guard);

    const failures = [
      ...(code === MISMATCH ? [] : [`the watch answered ${String(first)}, not ${MISMATCH}`]),
      ...(errorsBeforeReconnect === 1
        ? []
        : [`the watch answered the mismatch ${errorsBeforeReconnect} times, not once`]),
      ...(answersBeforeError === 0
        ? []
        : [`the watch answered ${answersBeforeError} values before its error`]),
      ...(queryCode === MISMATCH ? [] : [`a query call answered ${queryCode}`]),
      ...(deployedQueryCode === MISMATCH
        ? []
        : [`a watch of the deployment's query answered ${deployedQueryCode}`]),
      ...(deployedMutationCode === MISMATCH
        ? []
        : [`a mutation of the deployment's answered ${deployedMutationCode}`]),
      ...(statusCode === MISMATCH ? [] : [`replication reads error ${statusCode}`]),
      ...(inflightMutations >= 1 ? [] : ["the kept write is not counted in flight"]),
      ...(heldByDeployment === 0 ? [] : ["the deployment holds a write sent while mismatched"]),
      ...(mismatched.connects === 1 && mismatched.identities === 1
        ? []
        : [
            `mismatched, the device connected ${mismatched.connects} times and read its identity ${mismatched.identities} times, not once each`,
          ]),
      ...(reconnected.connects === 2 && reconnected.identities === 2
        ? []
        : [
            `the reconnect left ${reconnected.connects} connections and ${reconnected.identities} identity reads, not 2 each`,
          ]),
      ...(reconnectCode === MISMATCH
        ? []
        : [`after the reconnect replication reads ${reconnectCode}`]),
      ...(keptRows.length === 1 ? [] : [`the kept write landed ${keptRows.length} rows, not 1`]),
    ];
    return {
      speaks,
      code,
      data,
      answersBeforeError,
      queryCode,
      deployedQueryCode,
      deployedMutationCode,
      statusCode,
      inflightMutations,
      heldByDeployment,
      mismatched,
      reconnected,
      reconnectCode,
      landed: landed.length === scale,
      mismatchedMs,
      failures,
    };
  }
}

function replicationCode(state: unknown): string | undefined {
  return text(record(record(record(state)?.replication)?.error)?.code);
}

function inflight(state: unknown): number {
  const count = record(record(state)?.session)?.inflightMutations;
  return typeof count === "number" ? count : 0;
}
