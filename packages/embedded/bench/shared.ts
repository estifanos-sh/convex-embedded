import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Session, type SessionState } from "../src/peer/session";
import { record } from "../src/lib/record";
import { Replica } from "./linear/replica";
import type { Venue } from "./search";
import { Verdict, type Row } from "./verdict";
import type { Members, Placed, Return, Scope } from "../../../docs/spec/sync/peers.yaml";
import type { Requested } from "../../../docs/spec/sync/seal.yaml";

const signUp = makeFunctionReference<"mutation">("accounts:signUpWithUsernamePassword");
const signIn = makeFunctionReference<"mutation">("accounts:signInWithUsernamePassword");
const refresh = makeFunctionReference<"mutation">("accounts:refreshSession");
const create = makeFunctionReference<"mutation">("structured:create");
const rename = makeFunctionReference<"mutation">("structured:rename");
const snapshot = makeFunctionReference<"query">("structured:snapshot");
const held = makeFunctionReference<"query">("structured:held");
const keysState = makeFunctionReference<"query">("_embedded/keys:state");
const unlock = makeFunctionReference<"mutation">("_embedded/keys:unlock");

type Peered = {
  sent: number;
  sentBytes: number;
  received: number;
  receivedBytes: number;
  dials: number;
  opened: number;
  ended: number;
  found: number;
};

function decodePeered(value: unknown): Peered {
  const held = record(value);
  const read = (name: keyof Peered): number => {
    const field = held?.[name];
    return typeof field === "number" ? field : 0;
  };
  return {
    sent: read("sent"),
    sentBytes: read("sentBytes"),
    received: read("received"),
    receivedBytes: read("receivedBytes"),
    dials: read("dials"),
    opened: read("opened"),
    ended: read("ended"),
    found: read("found"),
  };
}

function less(after: Peered, before: Peered): Peered {
  return {
    sent: after.sent - before.sent,
    sentBytes: after.sentBytes - before.sentBytes,
    received: after.received - before.received,
    receivedBytes: after.receivedBytes - before.receivedBytes,
    dials: after.dials - before.dials,
    opened: after.opened - before.opened,
    ended: after.ended - before.ended,
    found: after.found - before.found,
  };
}

/** One Convex Auth session's tokens, as a sign-in or a refresh answers them. */
type Tokens = { access: string; refresh: string };

function token(answer: unknown): Tokens {
  const tokens = record(record(answer)?.tokens);
  const access = tokens?.accessToken;
  const refresh = tokens?.refreshToken;
  if (typeof access !== "string" || typeof refresh !== "string")
    throw new Error(`a sign-in answered ${JSON.stringify(answer)}`);
  return { access, refresh };
}

/**
 * The `shared` product check: two devices of one principal, each on the addon in this process,
 * each with a {@link Session} open, write one sheet's plain name (`structured:rename`), each write
 * the name with one more mark ({@link Members}). Both sessions open, then A approves B's device
 * request (`_embedded/keys:unlock`), so the account's keyring names both ({@link Scope}): a locked
 * device shows its request only once its public rides its directory row, which it lists only while
 * a session is open ({@link Requested}). A frame carries a record's documents, not its
 * collaborative fields' log, so the name is a plain field.
 *
 * 1. `link`: timed until each session reports a link, found by DNS-SD and dialed.
 * 2. `peer`: device B's socket to the deployment is cut; A types `operations` keystrokes, each
 *    awaited until B's own run of `structured:snapshot` shows it: B can only hold it through A's frames,
 *    placed in B's store ({@link Placed}). Counted per keystroke: the messages and bytes each end
 *    sent and received.
 * 3. `both`: B, still cut off, types `operations` keystrokes, each awaited at A as in `peer`; B's
 *    records wait for its own lane ({@link Return}).
 * 4. `land`: B's socket comes back at once, A's pushes still on the wire; once both are idle the
 *    deployment's name holds every keystroke of both, once, and each device's name is the
 *    deployment's: 0 writes lost. B typed over A's name as its link showed it, so B's writes
 *    causally follow A's and land after them ({@link Return}); a late push of A's that overwrote
 *    B's later name would be no plain Convex outcome.
 *
 * `plain` (`shared-plain`, its control) runs the same devices, writes, cut and return with no
 * session: no link, and a keystroke is awaited only on its own device, so its pushes and write
 * conflicts are the plain path's ({@link Return}). B's socket comes back only once A is idle,
 * every push of its keystrokes answered: A's writes return before their pushes land, so a push
 * of A's still on the wire as B returns commits after B's and leaves A's last name, as plain
 * Convex's last commit does (`bench/core/src/scale/shared.rs`, `lazy`), not a write lost.
 */
export class SharedCheck {
  constructor(
    private readonly setting: Venue,
    private readonly plain = false,
  ) {}

  async run(): Promise<void> {
    const { url, scale, operations, out, stores, settleMs, guardMs } = this.setting;
    const name = this.plain ? "shared-plain" : "shared";
    const verdict = new Verdict(out, scale, name);
    verdict.watch();
    let stage = "signup";
    const guard = setTimeout(
      () => verdict.fail(`the shared check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const run = crypto.randomUUID().slice(0, 8);
    const username = `shared-${run}`;
    const password = `correct-horse-${crypto.randomUUID()}`;
    const hosted = new ConvexHttpClient(url);
    const first = token(await hosted.mutation(signUp, { username, password }));
    const second = token(await hosted.mutation(signIn, { username, password }));
    const a = new Replica(join(stores, `shared-${run}`, "a.db"), url);
    const b = new Replica(join(stores, `shared-${run}`, "b.db"), url);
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
          `shared: ${what}: no answer within ${settleMs} ms, a ${JSON.stringify(a.state())}, b ${JSON.stringify(b.state())}`,
        );
      }
      return answer?.value;
    };
    // A Convex Auth access token expires within minutes; each read after the first refreshes the
    // session, as Convex Auth's client does.
    const enter = (device: Replica, held: Tokens): Promise<boolean> => {
      let reads = 0;
      let tokens = held;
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
    const peered = async (device: Replica): Promise<Peered> =>
      decodePeered(await bounded("peered", device.peered()));

    await a.open(true);
    await b.open(true);
    for (const [name, device, access] of [
      ["a", a, first],
      ["b", b, second],
    ] as const)
      if ((await bounded(`signin: ${name}`, enter(device, access))) !== true) {
        failures.push(`${name} was not admitted`);
        console.error(`shared: ${name} was not admitted`);
      }
    await hosted.mutation(create, { run, name: "" });
    const named = (answer: unknown): unknown => record(answer)?.name;
    const whole = (answer: unknown): boolean => record(record(answer)?.sheet)?.name === "";
    await bounded("seed: a holds the sheet", a.hold<unknown>(held, { run }, whole));
    await bounded("seed: b holds the sheet", b.hold<unknown>(held, { run }, whole));

    stage = "approve";
    console.error(`shared: ${stage}`);
    const opened = this.plain
      ? []
      : await bounded(
          `${stage}: open`,
          Promise.all([Session.open(a.embedded), Session.open(b.embedded)]),
        );
    if (opened === undefined) throw new Error(`shared: ${failures.join("; ")}`);
    const sessions = opened;
    if (!this.plain) {
      const requested = (answer: unknown): unknown => record(answer)?.request;
      const pending = await bounded(
        `${stage}: b's request`,
        b.until<unknown>(keysState, {}, (state) => typeof requested(state) === "string"),
      );
      const request = requested(pending);
      if (typeof request !== "string") throw new Error(`shared: ${failures.join("; ")}`);
      await bounded(`${stage}: a unlocks b`, a.mutation(unlock, { value: request }));
    }

    stage = "link";
    console.error(`shared: ${stage}`);
    const linking = performance.now();
    const states = await bounded("link", Promise.all(sessions.map(linked)));
    const link = {
      ms: performance.now() - linking,
      states,
      a: await peered(a),
      b: await peered(b),
    };
    console.error(`shared: link ${JSON.stringify(link)}`);

    const keystrokes = async (
      from: Replica,
      to: Replica,
      expected: () => string,
    ): Promise<{ a: Peered; b: Peered; seen: number; ms: number }> => {
      const beforeA = await peered(a);
      const began = performance.now();
      const beforeB = await peered(b);
      let seen = 0;
      for (let at = 0; at < operations; at++) {
        const want = expected();
        await from.mutation(rename, { run, name: want });
        if (this.plain) {
          seen += 1;
          continue;
        }
        const got = await bounded(
          `${stage}: keystroke ${at}`,
          to.until<unknown>(snapshot, { run }, (shown) => named(shown) === want),
        );
        if (named(got) !== want) break;
        seen += 1;
      }
      const ms = (performance.now() - began) / Math.max(seen, 1);
      return { a: less(await peered(a), beforeA), b: less(await peered(b), beforeB), seen, ms };
    };

    stage = "peer";
    console.error(`shared: ${stage}`);
    b.network.cut();
    let typedA = "";
    let typedB = "";
    const peer = await keystrokes(a, b, () => (typedA += "a"));
    const traced = async (device: Replica) =>
      record(await bounded("trace", device.peered()))?.trace;
    if (peer.seen !== operations)
      console.error(
        `shared: trace a ${JSON.stringify(await traced(a))} b ${JSON.stringify(await traced(b))}`,
      );
    if (peer.seen !== operations)
      failures.push(`peer: b showed ${peer.seen} of ${operations} of a's keystrokes`);

    stage = "both";
    console.error(`shared: ${stage}`);
    const both = await keystrokes(b, a, () => typedA + (typedB += "b"));
    if (both.seen !== operations)
      failures.push(`both: a showed ${both.seen} of ${operations} of b's keystrokes`);

    stage = "land";
    console.error(`shared: ${stage}`);
    const beforeLandA = await peered(a);
    const beforeLandB = await peered(b);
    if (this.plain) await bounded(`${stage}: a idle`, a.idle());
    b.network.raise();
    const landing = performance.now();
    await bounded(`${stage}: b idle`, b.idle());
    await bounded(`${stage}: a idle again`, a.idle());
    const landed = performance.now() - landing;
    const deployed = named(await hosted.query(snapshot, { run }));
    const heldA = named(await a.query(snapshot, { run }));
    const heldB = named(await b.query(snapshot, { run }));
    const count = (held: unknown, mark: string): number =>
      typeof held === "string" ? held.split("").filter((c) => c === mark).length : 0;
    const lost = typedA.length - count(deployed, "a") + (typedB.length - count(deployed, "b"));
    if (lost !== 0) failures.push(`land: the deployment holds ${JSON.stringify(deployed)}`);
    if (heldA !== deployed || heldB !== deployed)
      failures.push(
        `land: a holds ${JSON.stringify(heldA)}, b ${JSON.stringify(heldB)}, the deployment ${JSON.stringify(deployed)}`,
      );
    const land = {
      ms: landed,
      a: less(await peered(a), beforeLandA),
      b: less(await peered(b), beforeLandB),
    };

    for (const session of sessions) await session.close();
    const closed = sessions.map((session) => session.state().kind);
    await a.destroy();
    await b.destroy();
    clearTimeout(guard);
    for (const failure of failures) console.error(`shared: ${failure}`);
    const perRecord = (counted: Peered) => ({
      sent: counted.sent / operations,
      sentBytes: counted.sentBytes / operations,
      received: counted.received / operations,
      receivedBytes: counted.receivedBytes / operations,
    });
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
      link,
      peer: { ...peer, perRecord: { a: perRecord(peer.a), b: perRecord(peer.b) } },
      both: { ...both, perRecord: { a: perRecord(both.a), b: perRecord(both.b) } },
      land,
      deployed,
      lost,
      closed,
      check: { pass: failures.length === 0, failures, lost },
    };
    console.log(`shared: ${JSON.stringify(report)}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.${name}.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
