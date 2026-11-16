import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { SignIn } from "../../../demos/notes/lib/signin";
import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
} from "../src/contract/wire";
import { Hex } from "../src/lib/digest";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { ReclaimCheck, type Wire } from "./reclaim";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Bound, Partitioned, Unbound } from "../../../docs/spec/mutations/admission.yaml";
import type { Room } from "../../../docs/spec/runtime/limits/transactions.yaml";
import type { Unpushed } from "../../../docs/spec/sync/auth/partitions.yaml";
import type { Refused } from "../../../docs/spec/sync/auth/switch.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const flagged = makeFunctionReference<"query">("notes:flagged");
const push = makeFunctionReference<"mutation">("embedded:push");
const pull = makeFunctionReference<"query">("embedded:pull");

/** The device's writes before its tokens are refused, while they are, and after it signs in again. */
const WRITES = 3;
/** How long the device's first tokens stay good: the deployment refuses them once they expire. */
const EXPIRING_MS = 4_000;
/** A signed token's lifetime (`demos/notes/lib/signin.ts`). */
const LIFETIME_MS = 24 * 60 * 60 * 1000;

interface Answer {
  outcome: string;
  readyThrough: number;
  error?: { code: string; data?: { code?: string; refusal?: string } };
}

/**
 * The `forged` product check, {@link Bound} and {@link Partitioned}, as
 * `bench/SPEC.md` states it, and {@link Refused}, {@link Unpushed} and {@link Unbound} on one
 * device: signed in, it writes; its token expires and the deployment refuses each fresh one it is
 * given until `onChange` reports signed out and the identity reads signed out, which moves its
 * store; it writes on, then signs in again. No push of the user's replica leaves while refused, the
 * writes made before the move land under the user's replica, those after it under the signed-out
 * partition's while it is signed out, and no record is answered `unbound`, rejected or out of
 * order. A row forged against a field's capability or frontier is `--race fields`'s
 * (`walker/fieldauth.ts`); here a record whose row cannot be decoded takes its call's whole room
 * ({@link Room}), so the records after it go in the next call.
 */
export class ForgedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "forged");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const replica = () => Hex.encode(crypto.getRandomValues(new Uint8Array(16)));
    const { epoch } = (await hosted.query(pull, {
      request: { kind: "identity", contractIds: [CURRENT_WIRE_CONTRACT_ID] },
    })) as { epoch: { id: string } | null };
    interface Entry {
      counter: number;
      functionName: string;
      args: unknown;
      fields?: unknown[];
    }
    const partition = async (client: ConvexHttpClient) =>
      (
        (await client.query(pull, {
          request: { kind: "identity", contractIds: [CURRENT_WIRE_CONTRACT_ID] },
        })) as { identityKey?: string }
      ).identityKey ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;
    const batch = async (
      client: ConvexHttpClient,
      replicaId: string,
      replicaRoot: string,
      entries: Entry[],
      named?: string | null,
    ): Promise<Answer[]> => {
      const records = entries.map(({ counter, functionName, args, fields }) => ({
        functionName,
        args,
        counter,
        clock: 0,
        minted: 0,
        fields: fields ?? [],
        logicalFingerprint: "forged",
        mutationTime: Date.now(),
        randomSeed: `${run}-${counter}`,
        inserts: [],
        schedules: [],
        uploads: [],
        files: [],
        revisionCheckpoints: [],
      }));
      const answered = (await client.mutation(push, {
        request: {
          kind: "batch",
          deployment: url,
          epoch: epoch?.id ?? null,
          ...(named === null ? {} : { partition: named ?? (await partition(client)) }),
          replicaId,
          replicaRoot,
          runtime: { schemaHash: "", moduleGraphHash: "", contractId: CURRENT_WIRE_CONTRACT_ID },
          acked: (entries[0]?.counter ?? 0) - 1,
          records,
        },
      })) as { answers: Answer[] };
      return answered.answers;
    };
    const send = async (
      client: ConvexHttpClient,
      replicaId: string,
      replicaRoot: string,
      counter: number,
      functionName: string,
      args: unknown,
      named?: string | null,
    ): Promise<Answer | undefined> =>
      (await batch(client, replicaId, replicaRoot, [{ counter, functionName, args }], named))[0];
    const counts = { bound: 0, refused: 0, unbound: 0 };
    const refused = (answer: Answer | undefined, code: string, refusal?: string) => {
      const held =
        answer?.outcome === "rejected" &&
        answer.error?.data?.code === code &&
        (refusal === undefined || answer.error.data.refusal === refusal);
      if (held) counts.refused += 1;
      return held;
    };
    const unbound = (answer: Answer | undefined) => {
      const held = answer?.outcome === "unbound";
      if (held) counts.unbound += 1;
      return held;
    };

    stage = "bound";
    const signed = async (name: string) => {
      const client = new ConvexHttpClient(url);
      client.setAuth(await new SignIn(`${name}-${run}`).token(Date.now()));
      return client;
    };
    const [alice, bob] = await Promise.all([signed("forged-alice"), signed("forged-bob")]);
    const victim = replica();
    const raised = async (mark: string) =>
      (await hosted.query(flagged, { run: `${run}-${mark}` })) as boolean;
    const first = await send(alice, victim, victim, 0, "notes:flag", { run: `${run}-a0` });
    if (first?.outcome !== "none" && first?.outcome !== "merge")
      failures.push(`bound: the replica's first record was answered ${JSON.stringify(first)}`);
    const forgeries: [string, ConvexHttpClient, string, number][] = [
      ["another identity's next counter", bob, victim, 1],
      ["a signed-out push of the next counter", hosted, victim, 1],
      ["a fresh replica under the bound root", bob, replica(), 0],
    ];
    for (const [what, client, replicaId, counter] of forgeries) {
      const mark = `forged${counts.bound}`;
      const answer = await send(client, replicaId, victim, counter, "notes:flag", {
        run: `${run}-${mark}`,
      });
      counts.bound += 1;
      if (!unbound(answer)) failures.push(`bound: ${what} was answered ${JSON.stringify(answer)}`);
      if (await raised(mark)) failures.push(`bound: ${what} wrote its row`);
    }
    const unclaimed = replica();
    const misnamed = await send(
      hosted,
      unclaimed,
      unclaimed,
      0,
      "notes:flag",
      { run: `${run}-misnamed` },
      await partition(alice),
    );
    counts.bound += 1;
    if (!unbound(misnamed))
      failures.push(
        `partitioned: a signed-out push naming a signed-in partition was answered ${JSON.stringify(misnamed)}`,
      );
    if (await raised("misnamed")) failures.push("partitioned: the misnamed push wrote its row");
    const unnamed = replica();
    const nameless = await send(
      alice,
      unnamed,
      unnamed,
      0,
      "notes:flag",
      { run: `${run}-nameless` },
      null,
    );
    counts.bound += 1;
    if (!unbound(nameless))
      failures.push(
        `partitioned: a push of an unadmitted replica naming no partition was answered ${JSON.stringify(nameless)}`,
      );
    if (await raised("nameless")) failures.push("partitioned: the nameless push wrote its row");
    const claimed = await send(alice, unclaimed, unclaimed, 0, "notes:flag", {
      run: `${run}-claimed`,
    });
    if (claimed?.outcome !== "none" && claimed?.outcome !== "merge")
      failures.push(
        `partitioned: the root the misnamed push named was bound by it: ${JSON.stringify(claimed)}`,
      );
    const next = await send(alice, victim, victim, 1, "notes:flag", { run: `${run}-a1` });
    if (next?.outcome !== "none" && next?.outcome !== "merge")
      failures.push(
        `bound: the bound identity's next counter was answered ${JSON.stringify(next)}`,
      );
    if (!(await raised("a0")) || !(await raised("a1")))
      failures.push("bound: the bound identity's records wrote no row");
    const own = replica();
    const fresh = await send(bob, own, own, 0, "notes:flag", { run: `${run}-b0` });
    if (fresh?.outcome !== "none" && fresh?.outcome !== "merge")
      failures.push(
        `bound: a replica of the second identity's own was answered ${JSON.stringify(fresh)}`,
      );
    const rerooted = await send(bob, own, victim, 1, "notes:flag", { run: `${run}-rerooted` });
    counts.bound += 1;
    if (!unbound(rerooted))
      failures.push(`bound: a writer naming another root was answered ${JSON.stringify(rerooted)}`);
    if (await raised("rerooted"))
      failures.push("bound: a writer naming another root wrote its row");

    stage = "mixed";
    const [id] = (await hosted.mutation(seed, { run, count: 1 })) as GenericId<"notes">[];
    if (id === undefined) throw new Error("forged: the seed made no note");
    const segment = replica();
    const mixed = await batch(hosted, segment, segment, [
      { counter: 0, functionName: "notes:flag", args: { run: `${run}-s0` } },
      {
        counter: 1,
        functionName: "notes:edit",
        args: { id, pos: 0, remove: 0, text: "X", plain: true },
        fields: [
          {
            table: "notes",
            rowId: id,
            field: "plain",
            row: new Uint8Array(4).buffer,
          },
        ],
      },
      { counter: 2, functionName: "notes:flag", args: { run: `${run}-s2` } },
    ]);
    if (
      mixed.length !== 2 ||
      !refused(mixed[1], "EMBEDDED_INVALID_ARGUMENT") ||
      mixed[0]?.outcome === "rejected"
    )
      failures.push(
        `mixed: one call of three records, the second forged, answered ${JSON.stringify(mixed)}, not the first and the forged one`,
      );
    const alone = await batch(hosted, segment, segment, [
      { counter: 2, functionName: "notes:flag", args: { run: `${run}-s2` } },
    ]);
    if (alone.length !== 1 || alone[0]?.outcome === "rejected")
      failures.push(
        `mixed: the record past the forged one, sent alone, answered ${JSON.stringify(alone)}`,
      );
    if (!(await raised("s0")) || !(await raised("s2")))
      failures.push("mixed: the records beside a forged one wrote no row");

    stage = "refused";
    const device = await this.refused(run, url, stores, settleMs, raised, failures);
    const ended = performance.now();

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "forged",
      phase: "once",
      ops: counts.bound + 9 + 3 * WRITES,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: counts.bound + 1 },
        happened: { heads: 0, rejected: counts.refused + counts.unbound },
        device,
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: true, valuesMatch: true }],
      },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.forged.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check forged: ${JSON.stringify(report.check)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** {@link Refused}, {@link Unpushed} and {@link Unbound} on one device, as the class states them. */
  private async refused(
    run: string,
    url: string,
    stores: string,
    settleMs: number,
    raised: (mark: string) => Promise<boolean>,
    failures: string[],
  ) {
    const seen = {
      authErrors: 0,
      refusedConnects: 0,
      pushesWhileRefused: 0,
      badTokens: 0,
      signedOutReads: 0,
      changes: [] as boolean[],
    };
    const wire: Wire = { batches: [], outcomes: new Map() };
    const identityReads = new Set<unknown>();
    const carriers = new Map<string, string>();
    const moved = new Map<string, boolean>();
    let phase: "expiring" | "refused" | "good" = "expiring";
    let refusedFrom: number | undefined;
    let signal = (): void => {};
    const device = new Replica(join(stores, `forged-${run}`, "store.db"), url, {
      taps: {
        sent: (text) => {
          const batches = wire.batches.length;
          ReclaimCheck.sent(wire, text);
          const frame = ReclaimCheck.parse(text);
          const batch = wire.batches.length > batches ? wire.batches.at(-1) : undefined;
          if (batch !== undefined)
            for (const mark of moved.keys())
              if (!carriers.has(mark) && new RegExp(`${run}-${mark}(?!\\d)`).test(text))
                carriers.set(mark, batch.replicaId);
          if (frame?.type === "Connect" && phase === "refused" && seen.authErrors > 2) {
            seen.refusedConnects += 1;
            refusedFrom ??= wire.batches.length;
          }
          if (frame?.type !== "ModifyQuerySet") return;
          for (const change of (frame.modifications as Record<string, unknown>[]) ?? []) {
            const [first] = (change.args as { request?: { kind?: string } }[] | undefined) ?? [];
            if (change.type === "Add" && first?.request?.kind === "identity")
              identityReads.add(change.queryId);
          }
        },
        received: (text) => {
          ReclaimCheck.received(wire, text);
          const frame = ReclaimCheck.parse(text);
          if (frame?.type === "AuthError") seen.authErrors += 1;
          if (frame?.type === "Transition" && refusedFrom !== undefined && phase === "refused")
            for (const change of (frame.modifications as Record<string, unknown>[]) ?? [])
              if (change.type === "QueryUpdated" && identityReads.has(change.queryId))
                seen.signedOutReads += 1;
          signal();
        },
      },
    });
    const until = (what: string, done: () => boolean) =>
      new Promise<boolean>((resolve) => {
        const timer = setTimeout(() => {
          failures.push(`refused: ${what} within ${settleMs} ms`);
          resolve(false);
        }, settleMs);
        signal = () => {
          if (!done()) return;
          clearTimeout(timer);
          signal = () => {};
          resolve(true);
        };
        signal();
      });
    const landed = async (what: string, marks: string[]) => {
      const deadline = performance.now() + settleMs;
      while (performance.now() < deadline) {
        const raisedAll = await Promise.all(marks.map(raised));
        if (raisedAll.every(Boolean)) return;
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
      failures.push(`refused: ${what} did not all land within ${settleMs} ms`);
    };
    const person = new SignIn(`forged-carol-${run}`);
    const expires = Date.now() + EXPIRING_MS;
    const token = async () => {
      if (phase === "expiring") return await person.token(expires - LIFETIME_MS);
      const fresh = await person.token(Date.now());
      if (phase === "good") return fresh;
      seen.badTokens += 1;
      const flipped = fresh.at(-2) === "A" ? "B" : "A";
      return `${fresh.slice(0, -2)}${flipped}${fresh.slice(-1)}`;
    };
    const signIn = () =>
      new Promise<boolean>((resolve) => {
        device.auth(token, (admitted) => {
          seen.changes.push(admitted);
          signal();
          if (admitted) resolve(true);
        });
      });
    const flag = makeFunctionReference<"mutation">("notes:flag");
    const mark = (at: number) => `refused-${at}`;
    const write = async (from: number) => {
      const marks = Array.from({ length: WRITES }, (_, at) => mark(from + at));
      for (const written of marks) {
        moved.set(written, seen.signedOutReads > 0);
        await device.mutation(flag, { run: `${run}-${written}` });
      }
      return marks;
    };

    await device.open(true);
    if (!(await signIn())) failures.push("refused: the first sign-in was not admitted");
    const before = await write(0);
    await landed("the writes before the refusal", before);
    phase = "refused";
    await new Promise((resolve) => setTimeout(resolve, Math.max(0, expires - Date.now() + 1_000)));
    const during = await write(WRITES);
    await until(
      "the deployment to refuse the session's tokens, onChange to report it and the identity to read signed out",
      () => seen.refusedConnects > 0 && seen.changes.at(-1) === false && seen.signedOutReads > 0,
    );
    during.push(...(await write(2 * WRITES)));
    const signedOut = during.filter((written) => moved.get(written) === true);
    await landed("the writes made signed out, under signed out", signedOut);
    const refusedThrough = wire.batches.length;
    phase = "good";
    if (!(await signIn())) failures.push("refused: the sign-in after the refusal was not admitted");
    const kept = [...before, ...during.filter((written) => moved.get(written) !== true)];
    await landed("the writes made before the move, under the user", kept);
    await device.destroy();
    const carol = carriers.get(mark(0));
    const misfiled = [
      ...kept.filter((written) => carriers.get(written) !== carol),
      ...signedOut.filter((written) => carriers.get(written) === carol),
    ];
    if (carol === undefined) failures.push("refused: no batch carried the first write");
    if (misfiled.length > 0)
      failures.push(
        `refused: ${misfiled.join(", ")} went out under the other partition's replica (${JSON.stringify(Object.fromEntries(carriers))})`,
      );
    seen.pushesWhileRefused = wire.batches
      .slice(refusedFrom ?? refusedThrough, refusedThrough)
      .filter((batch) => batch.records > 0 && batch.replicaId === carol).length;
    const outcomes = Object.fromEntries(wire.outcomes);
    if (seen.authErrors < 3)
      failures.push(`refused: the deployment refused ${seen.authErrors} tokens, not 3`);
    if (seen.changes.join() !== "true,false,true")
      failures.push(`refused: onChange reported ${seen.changes.join()}, not true,false,true`);
    if (seen.pushesWhileRefused > 0)
      failures.push(
        `refused: ${seen.pushesWhileRefused} pushes of the user's replica left while refused`,
      );
    if (
      ["unbound", "out-of-order", "rejected", "reclaimed"].some((outcome) =>
        wire.outcomes.has(outcome),
      )
    )
      failures.push(`refused: records were answered ${JSON.stringify(outcomes)}`);
    return { ...seen, kept: kept.length, signedOut: signedOut.length, outcomes };
  }
}
