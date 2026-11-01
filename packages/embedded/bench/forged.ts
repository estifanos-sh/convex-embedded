import { mkdir, writeFile } from "node:fs/promises";
import { dirname } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { SignIn } from "../../../demos/notes/lib/signin";
import { CURRENT_WIRE_CONTRACT_ID } from "../src/contract/wire";
import { Lineage } from "../src/component/sequenced/lineage";
import { encodeRecord, type Sealed } from "../src/sequence/op";
import { Hex } from "../src/lib/digest";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Based, Bound } from "../../../docs/spec/mutations/admission.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const flagged = makeFunctionReference<"query">("notes:flagged");
const text = makeFunctionReference<"query">("notes:text");
const push = makeFunctionReference<"mutation">("embedded:push");
const pull = makeFunctionReference<"query">("embedded:pull");
const disclose = makeFunctionReference<"query">("sequencer:disclose");

/** Whole-text rewrites before the forged pushes, so the field holds versions older than its head. */
const REWRITES = 3;

interface Answer {
  outcome: string;
  readyThrough: number;
  error?: { code: string; data?: { code?: string; refusal?: string } };
}

/** The `forged` product check, {@link Bound} and {@link Based}, as `bench/SPEC.md` states it. */
export class ForgedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, settleMs, guardMs } = this.setting;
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
    const send = async (
      client: ConvexHttpClient,
      replicaId: string,
      replicaRoot: string,
      counter: number,
      functionName: string,
      args: unknown,
      write?: { ref: string; base: number; cap?: Sealed },
    ): Promise<Answer | undefined> => {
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
      const answered = (await client.mutation(push, {
        request: {
          kind: "batch",
          deployment: url,
          epoch: epoch?.id ?? null,
          replicaId,
          replicaRoot,
          runtime: { schemaHash: "", moduleGraphHash: "", contractId: CURRENT_WIRE_CONTRACT_ID },
          acked: counter - 1,
          pending: [],
          pins: [],
          records: [
            {
              functionName,
              args,
              record: record.slice().buffer,
              logicalFingerprint: "forged",
              mutationTime: Date.now(),
              randomSeed: run,
              inserts: [],
              schedules: [],
              uploads: [],
              files: [],
              revisionCheckpoints: [],
              reads: [],
              bases: write === undefined ? [] : [{ ref: write.ref, base: write.base }],
            },
          ],
        },
      })) as { answers: Answer[] };
      return answered.answers[0];
    };
    const counts = { bound: 0, based: 0, refused: 0 };
    const refused = (answer: Answer | undefined, code: string, refusal?: string) => {
      const held =
        answer?.outcome === "rejected" &&
        answer.error?.data?.code === code &&
        (refusal === undefined || answer.error.data.refusal === refusal);
      if (held) counts.refused += 1;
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
      if (!refused(answer, "EMBEDDED_INVALID_ARGUMENT"))
        failures.push(`bound: ${what} was answered ${JSON.stringify(answer)}`);
      if (await raised(mark)) failures.push(`bound: ${what} wrote its row`);
    }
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

    stage = "based";
    const [id] = (await hosted.mutation(seed, { run, count: 1 })) as GenericId<"notes">[];
    if (id === undefined) throw new Error("forged: the seed made no note");
    const ref = Lineage.ref("notes", id, "plain");
    const read = async () =>
      ((await hosted.query(text, { id, plain: true })) as string | null) ?? "";
    for (let at = 0; at < REWRITES; at += 1) {
      const before = Array.from(await read());
      const next = String.fromCodePoint(0x61 + at).repeat(8);
      await hosted.mutation(edit, { id, pos: 0, remove: before.length, text: next, plain: true });
      await wait("a rewrite to land", async () => (await read()) === next);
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
    const ended = performance.now();

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "forged",
      phase: "once",
      ops: counts.bound + counts.based + 4,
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
        intended: { heads: 0, rejected: counts.bound + counts.based },
        happened: { heads: 0, rejected: counts.refused },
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
}
