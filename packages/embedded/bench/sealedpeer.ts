import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Session, type SessionState } from "../src/peer/session";
import { record, text } from "../src/lib/record";
import { Replica } from "./linear/replica";
import type { Venue } from "./search";
import { Verdict, type Row } from "./verdict";
import type { Keyrings, Sealed } from "../../../docs/spec/sync/peers.yaml";
import type { Delivered } from "../../../docs/spec/fields/sealed.yaml";

const signUp = makeFunctionReference<"mutation">("accounts:signUpWithUsernamePassword");
const signIn = makeFunctionReference<"mutation">("accounts:signInWithUsernamePassword");
const refresh = makeFunctionReference<"mutation">("accounts:refreshSession");
const keysState = makeFunctionReference<"query">("_embedded/keys:state");
const keysUnlock = makeFunctionReference<"mutation">("_embedded/keys:unlock");
const create = makeFunctionReference<"mutation">("vaults:create");
const write = makeFunctionReference<"mutation">("vaults:write");
const list = makeFunctionReference<"query">("vaults:list");
const vaultOf = makeFunctionReference<"query">("vaults:vault");
const named = makeFunctionReference<"query">("vaults:named");

type Tokens = { access: string; refresh: string };
type Secret = { n: number; pay: unknown };

function tokens(answer: unknown): Tokens {
  const held = record(record(answer)?.tokens);
  const access = text(held?.accessToken);
  const refreshToken = text(held?.refreshToken);
  if (access === undefined || refreshToken === undefined)
    throw new Error(`a sign-in answered ${JSON.stringify(answer)}`);
  return { access, refresh: refreshToken };
}

function owner(secret: Secret | undefined): string | undefined {
  return text(record(secret?.pay)?.owner);
}

function secrets(answer: unknown): Secret[] {
  return Array.isArray(answer)
    ? answer.filter((row): row is Secret => record(row) !== undefined)
    : [];
}

function code(error: unknown): string {
  return (
    text(record(error)?.code) ??
    text(record(record(error)?.data)?.code) ??
    String(error).slice(0, 300)
  );
}

/**
 * The `sealedpeer` product check ({@link Sealed}, {@link Keyrings}): three devices of one Convex
 * Auth user, each with a {@link Session} open. A creates a vault and B, joined to the account by
 * A's link code, writes its first row sealed online, so both hold the vault's keyring; C signs in
 * and is never unlocked, so it is a session member outside the audience. Every device names the
 * vault by the hosted id A reads back once its create settled, as a plain Convex app would use
 * the id a settled mutation returned; A's minted id never leaves A.
 *
 * 1. `link`: every session links both other devices. C holds no keyring, and key records cross
 *    only a link whose two ends hold it ({@link Keyrings}), so a cut before A and B link would
 *    leave a path through C alone, carrying A's frame and never its sender record.
 * 2. `peer`: every device's socket to the deployment is cut; A writes `operations` rows whose pay
 *    is `e.sealed`, its first sealed write, so its sender record exists on A alone. Each row is
 *    awaited until B's own run of `vaults:list` answers its plaintext: B can hold it only through
 *    A's frame, its envelope placed, and A's sender record, carried as a key record.
 * 3. `outside`: C's run of `vaults:list` answers each row it holds with its pay as its envelope in
 *    place: it holds the envelope and no key that opens it ({@link Delivered}).
 * 4. `land`: the sockets come back; once every device is idle the deployment holds every row,
 *    none of whose bytes name its owner, and B answers each plaintext.
 */
export class SealedPeerCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, operations, out, stores, settleMs, guardMs } = this.setting;
    const name = "sealedpeer";
    const verdict = new Verdict(out, scale, name);
    verdict.watch();
    let stage = "signup";
    const guard = setTimeout(
      () => verdict.fail(`the sealedpeer check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const run = crypto.randomUUID().slice(0, 8);
    const username = `sealedpeer-${run}`;
    const password = `correct-horse-${crypto.randomUUID()}`;
    const hosted = new ConvexHttpClient(url);
    const bounded = async <T>(what: string, wait: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const answer = await Promise.race([wait.then((value) => ({ value })), late]);
      clearTimeout(timer);
      if (answer === undefined) failures.push(`${what}: no answer within ${settleMs} ms`);
      return answer?.value;
    };
    const enter = (device: Replica, held: Tokens): Promise<boolean> => {
      let reads = 0;
      let current = held;
      return new Promise<boolean>((resolve) =>
        device.auth(async () => {
          if (reads++ === 0) return current.access;
          current = tokens(await hosted.mutation(refresh, { refreshToken: current.refresh }));
          return current.access;
        }, resolve),
      );
    };
    const signed = [tokens(await hosted.mutation(signUp, { username, password }))];
    for (let at = 0; at < 2; at++)
      signed.push(tokens(await hosted.mutation(signIn, { username, password })));
    const devices = ["a", "b", "c"].map(
      (label) => new Replica(join(stores, `sealedpeer-${run}`, `${label}.db`), url),
    );
    const [a, b, c] = devices;
    if (a === undefined || b === undefined || c === undefined) throw new Error("three devices");
    for (const [at, device] of devices.entries()) {
      await device.open(true);
      const held = signed[at];
      if (held === undefined || (await bounded(`signin ${at}`, enter(device, held))) !== true)
        failures.push(`device ${at} was not admitted`);
    }

    stage = "keys";
    const stated = async (device: Replica): Promise<Record<string, unknown>> =>
      record(await bounded(`${stage}: state`, device.query(keysState, {}))) ?? {};
    const shown = await stated(a);
    const linkCode = text(shown.link);
    if (linkCode === undefined) failures.push(`keys: a reads ${String(shown.kind)} with no link`);
    await bounded(`${stage}: b unlocks`, b.mutation(keysUnlock, { value: linkCode ?? "" }));
    const unlocked = await stated(b);
    if (unlocked.kind !== "unlocked") failures.push(`keys: b reads ${String(unlocked.kind)}`);
    const outside = await stated(c);
    if (outside.kind === "unlocked") failures.push("keys: c, never unlocked, reads unlocked");

    stage = "seed";
    await bounded(`${stage}: create`, a.mutation(create, { run }));
    await bounded(`${stage}: create settles`, a.idle());
    const filed = text(await hosted.query(named, { run }));
    const read = text(await bounded(`${stage}: a reads the vault`, a.query(named, { run })));
    if (read !== filed) failures.push(`seed: a reads the vault ${read}, the deployment ${filed}`);
    const vault = filed;
    if (vault === undefined) throw new Error(`sealedpeer: ${failures.join("; ")}`);
    for (const device of devices)
      await bounded(
        `${stage}: holds the vault`,
        device.hold<unknown>(vaultOf, { vault }, (held) => record(held) !== undefined),
      );
    await bounded(
      `${stage}: b writes`,
      b.mutation(write, { vault, n: 0, pay: { owner: `${run}-b`, salary: 0 } }),
    );
    for (const device of devices) await bounded(`${stage}: idle`, device.idle());

    stage = "link";
    const linked = (session: Session): Promise<SessionState> =>
      new Promise((resolve) => {
        const now = session.state();
        const meshed = (state: SessionState): boolean =>
          state.kind === "open" && state.links === devices.length - 1;
        if (meshed(now)) return resolve(now);
        const stop = session.subscribeToState((state) => {
          if (!meshed(state)) return;
          stop();
          resolve(state);
        });
      });
    const sessions =
      (await bounded(
        `${stage}: open`,
        Promise.all(devices.map((device) => Session.open(device.embedded))),
      )) ?? [];
    const states = await bounded(stage, Promise.all(sessions.map(linked)));

    stage = "peer";
    for (const device of devices) device.network.cut();
    const began = performance.now();
    let seen = 0;
    for (let n = 1; n <= operations; n++) {
      const want = `${run}-a-${n}`;
      await a.mutation(write, { vault, n, pay: { owner: want, salary: n } });
      const got = await bounded(
        `${stage}: row ${n}`,
        b.until<unknown>(list, { vault }, (rows) =>
          secrets(rows).some((row) => row.n === n && owner(row) === want),
        ),
      );
      if (got === undefined) break;
      seen += 1;
    }
    const peerMs = (performance.now() - began) / Math.max(seen, 1);
    if (seen !== operations) failures.push(`peer: b opened ${seen} of ${operations} of a's rows`);

    stage = "outside";
    let refused = "answered";
    try {
      const held = secrets(await c.query(list, { vault }));
      const opened = held.filter((row) => !(row.pay instanceof ArrayBuffer)).length;
      if (held.length === 0 || opened > 0) refused = `${opened} of ${held.length} rows opened`;
    } catch (error) {
      refused = code(error);
    }
    if (refused !== "answered")
      failures.push(`outside: c's read of the sealed rows answered ${refused}`);

    stage = "land";
    for (const device of devices) device.network.raise();
    for (const device of devices) await bounded(`${stage}: idle`, device.idle());
    const deployed = secrets(await hosted.query(list, { vault }));
    const plain = deployed.filter((row) => {
      const bytes = row.pay instanceof ArrayBuffer ? new Uint8Array(row.pay) : undefined;
      return bytes === undefined || new TextDecoder("latin1").decode(bytes).includes(run);
    }).length;
    if (deployed.length !== operations + 1)
      failures.push(`land: the deployment holds ${deployed.length} of ${operations + 1} rows`);
    if (plain !== 0) failures.push(`land: ${plain} of the deployment's rows are not envelopes`);
    const opens = (rows: unknown): Secret[] =>
      secrets(rows).filter((row) => owner(row)?.startsWith(run) === true);
    const listed = secrets(await b.query(list, { vault }));
    const opened = opens(listed).length;
    const missing = deployed.map((row) => row.n).filter((n) => !listed.some((row) => row.n === n));
    const unopened = listed.filter((row) => opens([row]).length === 0).map((row) => row.n);
    let converged = opened === operations + 1;
    if (!converged) {
      failures.push(
        `land: b opens ${opened} of ${operations + 1} rows (lists ${listed.length}, lacks n ${missing.join(",")}, unopened n ${unopened.join(",")})`,
      );
      converged =
        (await bounded(
          `${stage}: b opens every row later`,
          b.until<unknown>(list, { vault }, (rows) => opens(rows).length === operations + 1),
        )) !== undefined;
    }
    const peered = await Promise.all(devices.map((device) => device.peered()));

    for (const session of sessions) await session.close();
    for (const device of devices) await device.destroy();
    clearTimeout(guard);
    for (const failure of failures) console.error(`sealedpeer: ${failure}`);
    const row: Row = { browser: "node", scale, workload: name, ops: operations };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      operations,
      states,
      peer: { seen, ms: peerMs },
      outside: refused,
      deployed: deployed.length,
      plain,
      opened,
      missing,
      unopened,
      converged,
      peered,
      check: { pass: failures.length === 0, failures },
    };
    console.log(`sealedpeer: ${JSON.stringify(report)}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.${name}.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
