import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Session, type SessionState } from "../src/peer/session";
import { record } from "../src/lib/record";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict, type Row } from "./verdict";
import { Stopper } from "./stopper";
import type { Carried, Return } from "../../../docs/spec/sync/peers.yaml";
import type { Carried as Admitted, Resend } from "../../../docs/spec/mutations/admission.yaml";
import type { Idle } from "../../../docs/spec/sync/status.yaml";

const signUp = makeFunctionReference<"mutation">("accounts:signUpWithUsernamePassword");
const signIn = makeFunctionReference<"mutation">("accounts:signInWithUsernamePassword");
const refresh = makeFunctionReference<"mutation">("accounts:refreshSession");
const create = makeFunctionReference<"mutation">("structured:create");
const place = makeFunctionReference<"mutation">("structured:place");
const held = makeFunctionReference<"query">("structured:held");

/** What a device sent: push calls and their bytes on its socket, the carried batches among them,
 * every byte on its socket, and the messages and bytes its endpoint sent. */
type Counted = {
  mutations: number;
  pushBytes: number;
  pushRecords: number;
  asked: number;
  carried: number;
  sentBytes: number;
  peerSent: number;
  peerSentBytes: number;
};

function through(left: Counted, right: Counted, join: (l: number, r: number) => number): Counted {
  return {
    mutations: join(left.mutations, right.mutations),
    pushBytes: join(left.pushBytes, right.pushBytes),
    pushRecords: join(left.pushRecords, right.pushRecords),
    asked: join(left.asked, right.asked),
    carried: join(left.carried, right.carried),
    sentBytes: join(left.sentBytes, right.sentBytes),
    peerSent: join(left.peerSent, right.peerSent),
    peerSentBytes: join(left.peerSentBytes, right.peerSentBytes),
  };
}

type Phase = {
  ms: number;
  records: number;
  a: Counted;
  b: Counted;
  perRecord: { a: Counted; b: Counted };
  /** Records pushed whole past one each, by either device. */
  resent: number;
  /** Both devices' push bytes per record. */
  pushBytesPerRecord: number;
};

type Tokens = { access: string; refresh: string };

function token(answer: unknown): Tokens {
  const tokens = record(record(answer)?.tokens);
  const access = tokens?.accessToken;
  const refresh = tokens?.refreshToken;
  if (typeof access !== "string" || typeof refresh !== "string")
    throw new Error(`a sign-in answered ${JSON.stringify(answer)}`);
  return { access, refresh };
}

/** The contents of the run's blocks, as `structured:held` answers them. */
function contents(answer: unknown): string[] {
  const blocks = record(answer)?.blocks;
  if (!Array.isArray(blocks)) return [];
  return blocks.flatMap((block) => {
    const content = record(block)?.content;
    return typeof content === "string" ? [content] : [];
  });
}

/**
 * The `carry` product check: two devices of one principal, each on the addon in this process, each
 * with a {@link Session} open. Each keystroke of device A inserts a block naming it
 * (`structured:place`), so a record run twice holds two blocks.
 *
 * 1. `carry`: A's socket to the deployment is cut, its link to B kept; A types `operations`
 *    keystrokes, and B pushes each for A as a carried batch ({@link Carried}, {@link Admitted}):
 *    awaited until the deployment's watch holds every one.
 * 2. `return`: A types `operations` more and its socket comes back half-way; once both are idle,
 *    B's watch showing every keystroke, the deployment holds each of A's keystrokes once, its return answered from the receipts B's
 *    pushes left ({@link Resend}, {@link Return}): 0 lost, 0 duplicated.
 *
 * `plain` (`carry-plain`, its control) runs the same devices, keystrokes, cut and return with no
 * session: A pushes every record itself on its reconnect. Each phase reports, per record, the push
 * calls and bytes each device sent on its socket and the bytes its endpoint sent.
 */
export class CarryCheck {
  constructor(
    private readonly setting: Setting,
    private readonly plain = false,
  ) {}

  async run(): Promise<void> {
    const { url, scale, operations, out, stores, settleMs, guardMs } = this.setting;
    const name = this.plain ? "carry-plain" : "carry";
    const verdict = new Verdict(out, scale, name);
    verdict.watch();
    let stage = "signup";
    const guard = setTimeout(
      () => verdict.fail(`the carry check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const run = crypto.randomUUID().slice(0, 8);
    const username = `carry-${run}`;
    const password = `correct-horse-${crypto.randomUUID()}`;
    const hosted = new ConvexHttpClient(url);
    const live = new ConvexClient(url);
    const first = token(await hosted.mutation(signUp, { username, password }));
    const second = token(await hosted.mutation(signIn, { username, password }));
    const a = new Replica(join(stores, `carry-${run}`, "a.db"), url);
    const b = new Replica(join(stores, `carry-${run}`, "b.db"), url);
    const bounded = async <T>(what: string, wait: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const answer = await Promise.race([wait.then((value) => ({ value })), late]);
      clearTimeout(timer);
      if (answer === undefined) {
        failures.push(`${what}: no answer within ${settleMs} ms`);
        console.error(
          `${name}: ${what}: no answer within ${settleMs} ms, a ${JSON.stringify(a.state())}, b ${JSON.stringify(b.state())}`,
        );
      }
      return answer?.value;
    };
    const enter = (device: Replica, given: Tokens): Promise<boolean> => {
      let reads = 0;
      let tokens = given;
      return new Promise<boolean>((resolve) =>
        device.auth(async () => {
          if (reads++ === 0) return tokens.access;
          tokens = token(await hosted.mutation(refresh, { refreshToken: tokens.refresh }));
          return tokens.access;
        }, resolve),
      );
    };
    const linked = (session: Session): Promise<SessionState> =>
      new Promise((resolve) => {
        const now = session.state();
        if (now.kind === "open" && now.links > 0) return resolve(now);
        const stop = session.subscribeToState((state) => {
          if (state.kind !== "open" || state.links === 0) return;
          stop();
          resolve(state);
        });
      });
    const counted = async (device: Replica): Promise<Counted> => {
      const frames = record(await bounded("frames", device.frames()));
      const peered = record(await bounded("peered", device.peered()));
      const read = (from: Record<string, unknown> | undefined, field: string): number => {
        const value = from?.[field];
        return typeof value === "number" ? value : 0;
      };
      return {
        mutations: read(frames, "mutations"),
        pushBytes: read(frames, "pushBytes"),
        pushRecords: read(frames, "pushRecords"),
        asked: read(frames, "asked"),
        carried: read(frames, "carried"),
        sentBytes: read(frames, "sentBytes"),
        peerSent: read(peered, "sent"),
        peerSentBytes: read(peered, "sentBytes"),
      };
    };
    const less = (after: Counted, before: Counted): Counted =>
      through(after, before, (later, earlier) => later - earlier);
    const per = (counted: Counted, records: number): Counted =>
      through(counted, counted, (value) => value / Math.max(records, 1));
    /**
     * B learns of A's last push only from the transition carrying it, which reaches B's socket
     * apart from A's and the hosted watch's, so B reading idle may predate it ({@link Idle}): B is
     * awaited until its own watch shows every keystroke.
     */
    const shows = (answer: unknown): boolean => contents(answer).length >= 2 * operations;
    const holding = (want: number): Promise<number> =>
      new Promise((resolve) => {
        new Stopper().watch((stop) =>
          live.onUpdate(held, { run }, (answer: unknown) => {
            const count = contents(answer).length;
            if (count < want) return;
            stop();
            resolve(count);
          }),
        );
      });

    await a.open(true);
    await b.open(true);
    for (const [device, label, tokens] of [
      [a, "a", first],
      [b, "b", second],
    ] as const)
      if ((await bounded(`signin: ${label}`, enter(device, tokens))) !== true)
        failures.push(`${label} was not admitted`);
    await hosted.mutation(create, { run, name: "" });
    const seeded = (answer: unknown): boolean => record(record(answer)?.sheet)?.name === "";
    await bounded("seed: a holds the sheet", a.hold<unknown>(held, { run }, seeded));
    await bounded("seed: b holds the sheet", b.hold<unknown>(held, { run }, seeded));

    stage = "link";
    const sessions = this.plain
      ? []
      : ((await bounded(
          "link: open",
          Promise.all([Session.open(a.embedded), Session.open(b.embedded)]),
        )) ?? []);
    if (!this.plain) await bounded("link", Promise.all(sessions.map(linked)));

    let typed = 0;
    const type = async (count: number, midway?: () => void): Promise<void> => {
      for (let at = 0; at < count; at++) {
        if (at === Math.floor(count / 2)) midway?.();
        await a.mutation(place, { run, content: `a${typed}` });
        typed += 1;
      }
    };
    const phase = async (
      label: string,
      work: () => Promise<void>,
      records: number,
    ): Promise<Phase> => {
      stage = label;
      console.error(`${name}: ${label}`);
      const beforeA = await counted(a);
      const beforeB = await counted(b);
      const began = performance.now();
      await work();
      const ms = performance.now() - began;
      const deltaA = less(await counted(a), beforeA);
      const deltaB = less(await counted(b), beforeB);
      return {
        ms,
        records,
        a: deltaA,
        b: deltaB,
        perRecord: { a: per(deltaA, records), b: per(deltaB, records) },
        resent: deltaA.pushRecords + deltaB.pushRecords - records,
        pushBytesPerRecord: (deltaA.pushBytes + deltaB.pushBytes) / Math.max(records, 1),
      };
    };

    a.network.cut();
    const carry = await phase(
      "carry",
      async () => {
        await type(operations);
        if (this.plain) a.network.raise();
        await bounded(`carry: the deployment holds ${operations}`, holding(operations));
        if (this.plain) await bounded("carry: a idle", a.idle());
      },
      operations,
    );
    if (this.plain) a.network.cut();
    const back = await phase(
      "return",
      async () => {
        await type(operations, () => a.network.raise());
        await bounded(`return: the deployment holds ${2 * operations}`, holding(2 * operations));
        await bounded("return: a idle", a.idle());
        await bounded(`return: b holds ${2 * operations}`, b.hold<unknown>(held, { run }, shows));
        await bounded("return: b idle", b.idle());
      },
      operations,
    );

    stage = "count";
    const deployed = contents(await hosted.query(held, { run }));
    const times = new Map<string, number>();
    for (const content of deployed) times.set(content, (times.get(content) ?? 0) + 1);
    let lost = 0;
    let duplicated = 0;
    for (let at = 0; at < typed; at++) {
      const seen = times.get(`a${at}`) ?? 0;
      if (seen === 0) lost += 1;
      duplicated += Math.max(0, seen - 1);
    }
    const strays = deployed.length - typed + lost - duplicated;
    if (lost !== 0) failures.push(`the deployment lacks ${lost} of ${typed} keystrokes`);
    if (duplicated !== 0) failures.push(`the deployment holds ${duplicated} keystrokes twice`);
    if (strays !== 0) failures.push(`the deployment holds ${strays} blocks no keystroke made`);
    const heldA = contents(await a.query(held, { run })).length;
    const heldB = contents(await b.query(held, { run })).length;
    if (heldA !== deployed.length || heldB !== deployed.length)
      failures.push(`a holds ${heldA} blocks, b ${heldB}, the deployment ${deployed.length}`);
    const carriedCalls = carry.b.carried + back.b.carried;
    if (!this.plain && carriedCalls === 0) failures.push("b pushed no carried batch");
    if (this.plain && carriedCalls !== 0) failures.push("b pushed a carried batch with no session");

    for (const session of sessions) await session.close();
    await live.close();
    await a.destroy();
    await b.destroy();
    clearTimeout(guard);
    for (const failure of failures) console.error(`${name}: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      workload: name,
      ops: 2 * operations,
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      operations,
      carry,
      return: back,
      deployed: deployed.length,
      lost,
      duplicated,
      check: { pass: failures.length === 0, failures, lost, duplicated },
    };
    console.log(`${name}: ${JSON.stringify(report)}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.${name}.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
