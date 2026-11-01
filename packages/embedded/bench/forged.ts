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
import { Lineage } from "../src/component/sequenced/lineage";
import { encodeRecord, type Sealed } from "../src/sequence/op";
import { Hex } from "../src/lib/digest";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { ReclaimCheck, type Wire } from "./reclaim";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type {
  Based,
  Bound,
  Partitioned,
  Unbound,
} from "../../../docs/spec/mutations/admission.yaml";
import type { Refused } from "../../../docs/spec/sync/auth/switch.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const flagged = makeFunctionReference<"query">("notes:flagged");
const text = makeFunctionReference<"query">("notes:text");
const push = makeFunctionReference<"mutation">("embedded:push");
const pull = makeFunctionReference<"query">("embedded:pull");
const disclose = makeFunctionReference<"query">("sequencer:disclose");
const removals = makeFunctionReference<"query">("notes:removals");

/** Whole-text rewrites before the forged pushes, so the field holds versions older than its head. */
const REWRITES = 3;
/** The device's writes before its tokens are refused, while they are, and after it signs in again. */
const WRITES = 3;
/** How long the device's first tokens stay good: the deployment refuses them once they expire. */
const EXPIRING_MS = 4_000;
/** A signed token's lifetime (`demos/notes/lib/signin.ts`). */
const LIFETIME_MS = 24 * 60 * 60 * 1000;

interface Answer {
  outcome: string;
  readyThrough: number;
  follow?: unknown[];
  error?: { code: string; data?: { code?: string; refusal?: string } };
}

/**
 * The `forged` product check, {@link Bound}, {@link Partitioned} and {@link Based}, as
 * `bench/SPEC.md` states it, and {@link Refused} and {@link Unbound} on one device: signed in, it
 * writes; its token expires and the deployment refuses each fresh one it is given until the
 * session runs signed out and `onChange` reports it; it writes on, then signs in again. No push
 * leaves it while refused, no record is answered `unbound`, rejected or out of order, and every
 * write lands.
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
    const wait = async (what: string, done: () => Promise<boolean>): Promise<boolean> => {
      const deadline = performance.now() + settleMs;
      while (performance.now() < deadline) {
        if (await done()) return true;
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
      failures.push(`${what} within ${settleMs} ms`);
      return false;
    };
    const run = crypto.randomUUID().slice(0, 8);
    const replica = () => Hex.encode(crypto.getRandomValues(new Uint8Array(16)));
    const { epoch } = (await hosted.query(pull, {
      request: { kind: "identity", contractIds: [CURRENT_WIRE_CONTRACT_ID] },
    })) as { epoch: { id: string } | null };
    const encoder = new TextEncoder();
    interface Entry {
      counter: number;
      functionName: string;
      args: unknown;
      write?: { ref: string; base: number; cap?: Sealed };
      read?: { id: string; ref: string; base: number; cap?: { seq: number; cap: string } };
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
      const records = entries.map(({ counter, functionName, args, write, read }) => {
        const record = encodeRecord({
          counter,
          clock: 0,
          since: counter,
          fields:
            write === undefined
              ? []
              : [
                  {
                    field: encoder.encode(write.ref),
                    base: write.base,
                    cap: write.cap,
                    edits: { kind: "resolved", edits: [] },
                  },
                ],
        });
        return {
          functionName,
          args,
          record: record.slice().buffer,
          logicalFingerprint: "forged",
          mutationTime: Date.now(),
          randomSeed: `${run}-${counter}`,
          inserts: [],
          schedules: [],
          uploads: [],
          files: [],
          revisionCheckpoints: [],
          reads: read === undefined ? [] : [{ table: "notes", rowId: read.id }],
          bases: [
            ...(write === undefined ? [] : [{ ref: write.ref, base: write.base }]),
            ...(read === undefined
              ? []
              : [
                  {
                    ref: read.ref,
                    base: read.base,
                    ...(read.cap === undefined ? {} : { cap: read.cap }),
                  },
                ]),
          ],
        };
      });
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
          pending: [],
          pins: [],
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
      write?: Entry["write"],
      named?: string | null,
    ): Promise<Answer | undefined> =>
      (
        await batch(
          client,
          replicaId,
          replicaRoot,
          [{ counter, functionName, args, ...(write === undefined ? {} : { write }) }],
          named,
        )
      )[0];
    const counts = { bound: 0, based: 0, read: 0, refused: 0, unbound: 0 };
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
      undefined,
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
      undefined,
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

    stage = "based";
    const [id] = (await hosted.mutation(seed, { run, count: 1 })) as GenericId<"notes">[];
    if (id === undefined) throw new Error("forged: the seed made no note");
    const ref = Lineage.ref("notes", id, "plain");
    const read = async () =>
      ((await hosted.query(text, { id, plain: true })) as string | null) ?? "";
    let early: { seq: number; cap: string } | undefined;
    for (let at = 0; at < REWRITES; at += 1) {
      const before = Array.from(await read());
      const next = String.fromCodePoint(0x61 + at).repeat(8);
      await hosted.mutation(edit, { id, pos: 0, remove: before.length, text: next, plain: true });
      await wait("a rewrite to land", async () => (await read()) === next);
      if (at === 0) early = (await hosted.query(disclose, { field: ref })) as typeof early;
    }
    const shown = await read();
    const disclosed = (await hosted.query(disclose, { field: ref })) as {
      seq: number;
      cap: string;
    };
    const seal = Hex.decode(disclosed.cap);
    if (disclosed.seq <= 1 || seal === undefined)
      failures.push(`based: the field's head ${disclosed.seq} holds no older version`);
    const old = 1;
    const writer = replica();
    const typed = { id, pos: 0, remove: 0, text: "X", plain: true };
    const cases: [string, Sealed | undefined, string][] = [
      [
        "an old base under the head's capability",
        { seq: disclosed.seq, seal: seal ?? new Uint8Array(16) },
        "capabilityForeign",
      ],
      [
        "an old base under a forged seal",
        { seq: old, seal: new Uint8Array(16) },
        "capabilityForeign",
      ],
      ["an old base under no capability", undefined, "capabilityMissing"],
    ];
    for (const [what, cap, refusal] of cases) {
      const answer = await send(hosted, writer, writer, counts.based, "notes:edit", typed, {
        ref,
        base: old,
        ...(cap === undefined ? {} : { cap }),
      });
      counts.based += 1;
      if (!refused(answer, "EMBEDDED_INVALID_ARGUMENT", refusal))
        failures.push(`based: ${what} was answered ${JSON.stringify(answer)}`);
      if ((await read()) !== shown) failures.push(`based: ${what} wrote the text`);
    }
    const admitted = await send(hosted, writer, writer, counts.based, "notes:edit", typed, {
      ref,
      base: disclosed.seq,
      cap: { seq: disclosed.seq, seal: seal ?? new Uint8Array(16) },
    });
    if (admitted === undefined || admitted.outcome === "rejected")
      failures.push(
        `based: the head's base under its capability was answered ${JSON.stringify(admitted)}`,
      );
    await wait("the admitted write to land", async () => (await read()).startsWith("X"));
    const segment = replica();
    const mixed = await batch(hosted, segment, segment, [
      { counter: 0, functionName: "notes:flag", args: { run: `${run}-s0` } },
      {
        counter: 1,
        functionName: "notes:edit",
        args: typed,
        write: { ref, base: old },
      },
      { counter: 2, functionName: "notes:flag", args: { run: `${run}-s2` } },
    ]);
    const outcomes = mixed.map(({ outcome }) => outcome).join(",");
    if (
      mixed.length !== 3 ||
      !refused(mixed[1], "EMBEDDED_INVALID_ARGUMENT", "capabilityMissing") ||
      mixed[0]?.outcome === "rejected" ||
      mixed[2]?.outcome === "rejected"
    )
      failures.push(`based: one call of three records, the second forged, answered ${outcomes}`);
    counts.based += 1;
    if (!(await raised("s0")) || !(await raised("s2")))
      failures.push("based: the records beside a forged one wrote no row");

    stage = "read";
    const reader = replica();
    const reads: [string, { seq: number; cap: string } | undefined, string][] = [
      ["an old read-only base under no capability", undefined, "capabilityMissing"],
      [
        "an old read-only base under the head's capability",
        { seq: disclosed.seq, cap: disclosed.cap },
        "capabilityForeign",
      ],
      [
        "an old read-only base under a forged seal",
        { seq: old, cap: Hex.encode(new Uint8Array(16)) },
        "capabilityForeign",
      ],
    ];
    for (const [what, cap, refusal] of reads) {
      const mark = `r${counts.read}`;
      const answer = (
        await batch(hosted, reader, reader, [
          {
            counter: counts.read,
            functionName: "notes:flag",
            args: { run: `${run}-${mark}` },
            read: { id, ref, base: old, ...(cap === undefined ? {} : { cap }) },
          },
        ])
      )[0];
      counts.read += 1;
      if (!refused(answer, "EMBEDDED_INVALID_ARGUMENT", refusal))
        failures.push(`read: ${what} was answered ${JSON.stringify(answer)}`);
      if (await raised(mark)) failures.push(`read: ${what} ran its handler`);
    }
    const twice = (
      await batch(hosted, reader, reader, [
        {
          counter: counts.read,
          functionName: "notes:flag",
          args: { run: `${run}-honest` },
          ...(early === undefined ? {} : { read: { id, ref, base: early.seq, cap: early } }),
        },
      ])
    )[0];
    if (early === undefined || early.seq >= disclosed.seq || twice?.outcome === "rejected")
      failures.push(
        `read: a read at ${early?.seq} under its own capability, the head since at ${disclosed.seq}, was answered ${JSON.stringify(twice)}`,
      );
    await wait("the honest read's record to run", () => raised("honest"));

    stage = "zero";
    const kept = await read();
    const removed = ((await hosted.query(removals, { run })) as string[]).length;
    const zero = await send(
      hosted,
      writer,
      writer,
      counts.based,
      "notes:edit",
      { id, pos: 0, remove: Array.from(kept).length, text: "Y", plain: true },
      { ref, base: 0 },
    );
    if (zero === undefined || zero.outcome === "rejected")
      failures.push(
        `zero: a base-0 write under no capability was answered ${JSON.stringify(zero)}`,
      );
    if ((zero?.follow?.length ?? 0) > 0)
      failures.push(`zero: its answer handed a capability ${JSON.stringify(zero?.follow)}`);
    await wait(
      "the base-0 write to land",
      async () => Array.from(await read()).length === Array.from(kept).length + 1,
    );
    const landed = await read();
    if (landed.replace("Y", "") !== kept)
      failures.push(
        `zero: the text ${JSON.stringify(landed)} lost what it held, ${JSON.stringify(kept)}`,
      );
    const taken = ((await hosted.query(removals, { run })) as string[]).slice(removed);
    if (taken.length > 0)
      failures.push(
        `zero: its run read the field it was never shown, removing ${JSON.stringify(taken)}`,
      );

    stage = "refused";
    const device = await this.refused(run, url, stores, settleMs, raised, failures);
    const ended = performance.now();

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "forged",
      phase: "once",
      ops: counts.bound + counts.based + counts.read + 9 + 3 * WRITES,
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
        intended: { heads: 0, rejected: counts.bound + counts.based + counts.read },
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

  /** {@link Refused} and {@link Unbound} on one device, as the class states them. */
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
      changes: [] as boolean[],
    };
    const wire: Wire = { batches: [], removed: [], outcomes: new Map() };
    let phase: "expiring" | "refused" | "good" = "expiring";
    let refusedFrom: number | undefined;
    let signal = (): void => {};
    const device = new Replica(join(stores, `forged-${run}`, "store.db"), url, {
      taps: {
        sent: (text) => {
          ReclaimCheck.sent(wire, text);
          if (
            ReclaimCheck.parse(text)?.type === "Connect" &&
            phase === "refused" &&
            seen.authErrors > 2
          ) {
            seen.refusedConnects += 1;
            refusedFrom ??= wire.batches.length;
          }
        },
        received: (text) => {
          ReclaimCheck.received(wire, text);
          if (ReclaimCheck.parse(text)?.type === "AuthError") seen.authErrors += 1;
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
      for (const written of marks) await device.mutation(flag, { run: `${run}-${written}` });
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
      "the deployment to refuse the session's tokens and onChange to report it",
      () => seen.refusedConnects > 0 && seen.changes.at(-1) === false,
    );
    during.push(...(await write(2 * WRITES)));
    const refusedThrough = wire.batches.length;
    phase = "good";
    if (!(await signIn())) failures.push("refused: the sign-in after the refusal was not admitted");
    await landed("the writes before, during and after the refusal", [...before, ...during]);
    await device.destroy();
    seen.pushesWhileRefused = wire.batches
      .slice(refusedFrom ?? refusedThrough, refusedThrough)
      .filter((batch) => batch.records > 0).length;
    const outcomes = Object.fromEntries(wire.outcomes);
    if (seen.authErrors < 3)
      failures.push(`refused: the deployment refused ${seen.authErrors} tokens, not 3`);
    if (seen.changes.join() !== "true,false,true")
      failures.push(`refused: onChange reported ${seen.changes.join()}, not true,false,true`);
    if (seen.pushesWhileRefused > 0)
      failures.push(`refused: ${seen.pushesWhileRefused} pushes left the device while refused`);
    if (
      ["unbound", "out-of-order", "rejected", "reclaimed"].some((kept) => wire.outcomes.has(kept))
    )
      failures.push(`refused: records were answered ${JSON.stringify(outcomes)}`);
    return { ...seen, outcomes };
  }
}
