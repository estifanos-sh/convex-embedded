import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { convexToJson, jsonToConvex, type JSONValue } from "convex/values";

import { EmbeddedError } from "../src/lib/error";
import { record, text } from "../src/lib/record";
import { CURRENT_WIRE_CONTRACT_ID } from "../src/contract/wire";
import { Replica } from "./linear/replica";
import type { Speaks } from "./linear/tamper";
import type { Venue } from "./search";
import { Verdict } from "./verdict";
import type { Identities } from "../../../docs/spec/sync/contracts.yaml";
import type { Mismatch, Unaccepted } from "../../../docs/spec/sync/replication.yaml";
import type { Barrier } from "../../../docs/spec/mutations/online.yaml";

const seed = makeFunctionReference<"mutation">("refused:seed");
const rows = makeFunctionReference<"query">("refused:rows");
const kept = makeFunctionReference<"query">("sequencer:kept");
const mark = makeFunctionReference<"mutation">("sequencer:mark");
const pull = makeFunctionReference<"query">("embedded:pull");

const HELD = "offline";

type Json = Record<string, unknown>;
type Row = { n: number; body: string };
type Counts = { connects: number; identities: number };

/** What one direction of the check observed. */
interface Observed {
  speaks: Speaks;
  errors: string[];
  heldRows: number;
  queryRows: number | string;
  deployedQuery: string;
  deployedMutation: string;
  statusCode: string | undefined;
  protocolMismatched: string;
  protocolReconnected: string;
  protocolDeployed: string;
  data: unknown;
  inflightMutations: number;
  heldByDeployment: number;
  mismatched: Counts;
  reconnected: Counts;
  reconnectCode: string | undefined;
  deployed: Counts;
  deployedCode: string | undefined;
  keptRows: number;
  landed: boolean;
  mismatchedMs: number;
  failures: string[];
}

/**
 * The `mismatch` product check: {@link Identities} (a device against a deployment of another
 * wire contract), {@link Mismatch} and {@link Unaccepted}, in each direction: the device built
 * against another contract (`device`: every contract id it sends names a foreign one, which the
 * deployment refuses), the deployment built against another (`deployment`: the identity answer
 * the device receives is the refusal such a deployment answers it with), and one release apart
 * (`older`: Convex's untyped `ArgumentValidationError`) (`linear/tamper.ts`, `Speaks`).
 *
 * 0. `held`: the device lands the run's rows on a build of the deployment's contract.
 * 1. `refusal`: reopened against the other contract, the held query answers every row and never
 *    an error, a query call answers them too, a watch and a mutation of the deployment's own
 *    answer, and replication reads `offline` with no failure, the hold no error names
 *    (docs/spec/sync/upgrade.yaml, Shown), after one connection and one identity read.
 * 2. `write`: a replicated mutation commits on the device and stays queued there, unsent: the
 *    deployment holds none of it, and replication counts it in flight.
 * 3. `reconnect`: the network drops and returns: that connects once more and reads the identity
 *    once more, which answers the mismatch again; the phase ends on that answer's transition, the
 *    mismatch standing from before the reconnect telling nothing.
 * 4. `deploy`: the deployment comes to the device's contract, its identity read answering anew
 *    with no network event and the queries it added under the foreign contract run again, in the
 *    transition a deploy sends (`Tamper.deploy`), for while mismatched nothing else moves the
 *    deployment: the device reads `online` and lands the kept write, and the deployment's mutation
 *    held behind it ({@link Barrier}), connecting no more.
 * 5. `update`: the store opens on a build of the deployment's contract and answers every row.
 */
export class MismatchCheck {
  constructor(private readonly setting: Venue) {}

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
    const errors: string[] = [];
    const guard = setTimeout(
      () =>
        verdict.fail(
          `the mismatch check (${speaks}) stalled past its guard at ${phase}: ${errors.length} errors, ${JSON.stringify(counts)}, ${JSON.stringify(device.state())}`,
        ),
      guardMs,
    );
    const run = crypto.randomUUID().slice(0, 8);
    const side = `${run}:kept`;
    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(seed, { run, count: scale });
    const path = join(stores, `mismatch-${speaks}-${run}.db`);
    let identity: unknown;
    let answered = (): void => {};
    const sent = (text: string): void => {
      const frame = JSON.parse(text) as Json;
      if (frame.type === "Connect") counts.connects += 1;
      if (frame.type !== "ModifyQuerySet") return;
      for (const change of (frame.modifications as Json[]) ?? []) {
        if (change.type !== "Add" || change.udfPath !== "embedded:pull") continue;
        const [first] = (change.args as Json[] | undefined) ?? [];
        if ((first?.request as Json | undefined)?.kind !== "identity") continue;
        counts.identities += 1;
        identity = change.queryId;
      }
    };
    const received = (text: string): void => {
      if (identity === undefined || !text.includes('"Transition"')) return;
      const frame = JSON.parse(text) as Json;
      if (frame.type !== "Transition") return;
      if (((frame.modifications as Json[]) ?? []).some((change) => change.queryId === identity))
        answered();
    };
    const args = { run };
    const all = (answer: unknown): boolean => Array.isArray(answer) && answer.length === scale;

    phase = "held";
    let device = new Replica(path, url, { taps: { sent, received } });
    await device.open(true);
    await new Promise<void>((resolve) => {
      device.watch(rows, args, (answer) => {
        if (all(answer)) resolve();
      });
    });
    await device.idle();
    await device.close();
    counts.connects = 0;
    counts.identities = 0;

    phase = "refusal";
    const started = performance.now();
    device = new Replica(path, url, { speaks, taps: { sent, received } });
    await device.open(true);
    const stop = device.watch(
      rows,
      args,
      () => {},
      (error) => errors.push(code(error)),
    );
    await device.replication((state) => state.status === "offline");
    await device.reach((state) => state.protocol === "mismatched");
    const protocolMismatched = device.protocol();
    const heldRows = ((await device.until(rows, args, all)) as Row[]).length;
    const queryRows = await device.query(rows, args).then(
      (answer) => (answer as Row[]).length,
      (error: unknown) => code(error),
    );
    let unwatch = (): void => {};
    const deployedQuery = await new Promise<string>((resolve) => {
      unwatch = device.watch(
        kept,
        { field: run },
        () => resolve("answered"),
        (error) => resolve(code(error)),
      );
    });
    unwatch();
    const deployedMutation = await device.mutation(mark, {}).then(
      () => "answered",
      (error: unknown) => code(error),
    );
    const statusCode = held(device.state());
    const data = replicationData(device.state());

    phase = "write";
    await device.mutation(seed, { run: side, count: 1 });
    const inflightMutations = inflight(device.state());
    const heldByDeployment = ((await hosted.query(rows, { run: side })) as Row[]).length;
    const mismatched = { ...counts };
    const mismatchedMs = Math.round(performance.now() - started);

    phase = "reconnect";
    identity = undefined;
    const reread = new Promise<void>((resolve) => (answered = resolve));
    await device.online(false);
    await device.online(true);
    await reread;
    const reconnected = { ...counts };
    const reconnectCode = held(device.state());
    const protocolReconnected = device.protocol();

    phase = "deploy";
    const answer: unknown = await hosted.query(pull, {
      request: { kind: "identity", contractIds: [CURRENT_WIRE_CONTRACT_ID] },
    });
    await device.deploy(answer, async (udfPath, args) =>
      convexToJson(
        await hosted.query(
          makeFunctionReference<"query">(udfPath),
          jsonToConvex((args as JSONValue[])[0] ?? null),
        ),
      ),
    );
    await device.mutation(mark, {});
    await device.idle();
    const deployed = { ...counts };
    const deployedCode = replicationCode(device.state());
    const protocolDeployed = device.protocol();
    const keptRows = ((await hosted.query(rows, { run: side })) as Row[]).length;
    stop();
    await device.close();

    phase = "update";
    device = new Replica(path, url, { taps: { sent, received } });
    await device.open(true);
    const landed = all(await device.until(rows, args, all));
    await device.close();
    await device.destroy();
    clearTimeout(guard);

    const failures = [
      ...(errors.length === 0 ? [] : [`the held query answered ${errors.join(", ")}`]),
      ...(heldRows === scale ? [] : [`the held query answered ${heldRows} rows, not ${scale}`]),
      ...(queryRows === scale ? [] : [`a query call answered ${queryRows}`]),
      ...(deployedQuery === "answered"
        ? []
        : [`a watch of the deployment's query answered ${deployedQuery}`]),
      ...(deployedMutation === "answered"
        ? []
        : [`a mutation of the deployment's answered ${deployedMutation}`]),
      ...(statusCode === HELD ? [] : [`replication reads ${statusCode}, not ${HELD}`]),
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
      ...(reconnectCode === HELD ? [] : [`after the reconnect replication reads ${reconnectCode}`]),
      ...(deployed.connects === reconnected.connects
        ? []
        : [`the deploy connected ${deployed.connects - reconnected.connects} times`]),
      ...(protocolMismatched === "mismatched"
        ? []
        : [`while mismatched the protocol reads ${protocolMismatched}`]),
      ...(protocolReconnected === "mismatched"
        ? []
        : [`after the reconnect the protocol reads ${protocolReconnected}`]),
      ...(protocolDeployed === "current"
        ? []
        : [`after the deploy the protocol reads ${protocolDeployed}`]),
      ...(deployedCode === undefined ? [] : [`after the deploy replication reads ${deployedCode}`]),
      ...(keptRows === 1 ? [] : [`the kept write landed ${keptRows} rows, not 1`]),
      ...(landed ? [] : ["the updated store did not answer every row"]),
    ];
    return {
      speaks,
      errors,
      heldRows,
      queryRows,
      deployedQuery,
      deployedMutation,
      statusCode,
      protocolMismatched,
      protocolReconnected,
      protocolDeployed,
      data,
      inflightMutations,
      heldByDeployment,
      mismatched,
      reconnected,
      reconnectCode,
      deployed,
      deployedCode,
      keptRows,
      landed,
      mismatchedMs,
      failures,
    };
  }
}

function code(error: unknown): string {
  return error instanceof EmbeddedError ? error.code : String(error);
}

function replicationData(state: unknown): unknown {
  return record(record(record(state)?.replication)?.error)?.data;
}

/** A hold reads `offline` with no failure, never an error (docs/spec/sync/upgrade.yaml, Shown). */
function held(state: unknown): string {
  const replication = record(record(state)?.replication);
  const status = text(replication?.status) ?? "none";
  const failure = text(record(replication?.error)?.code);
  return failure === undefined ? status : `${status} ${failure}`;
}

function replicationCode(state: unknown): string | undefined {
  return text(record(record(record(state)?.replication)?.error)?.code);
}

function inflight(state: unknown): number {
  const count = record(record(state)?.session)?.inflightMutations;
  return typeof count === "number" ? count : 0;
}
