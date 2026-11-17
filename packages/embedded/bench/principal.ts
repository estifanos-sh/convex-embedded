import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type {
  Clear,
  Partition,
  Principal,
  Unpushed,
} from "../../../docs/spec/sync/auth/partitions.yaml";
import type { Paused } from "../../../docs/spec/sync/auth/switch.yaml";

const signUp = makeFunctionReference<"mutation">("accounts:signUpWithUsernamePassword");
const signIn = makeFunctionReference<"mutation">("accounts:signInWithUsernamePassword");
const signOut = makeFunctionReference<"mutation">("accounts:signOut");
const refresh = makeFunctionReference<"mutation">("accounts:refreshSession");
const seed = makeFunctionReference<"mutation">("owned:seed");
const add = makeFunctionReference<"mutation">("owned:add");
const mine = makeFunctionReference<"query">("owned:mine");
const whoami = makeFunctionReference<"query">("owned:whoami");

type Owned = { owner: string; n: number }[] | null;
type Who = { user: string | null; session: string | null };
type Counts = {
  bodies: number;
  identities: number;
  pushes: number;
  opens: number;
  watches: number;
  known: number;
  watched: number;
};

const record = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** One Convex Auth session: its tokens, which the device's token reads rotate. */
class Session {
  constructor(
    private readonly hosted: ConvexHttpClient,
    private access: string,
    private refreshToken: string,
    readonly user: string,
  ) {}

  /** The session the access token names, its `sub`. */
  get id(): string {
    const payload = this.access.split(".")[1] ?? "";
    const claims: unknown = JSON.parse(Buffer.from(payload, "base64url").toString("utf8"));
    return record(claims) && typeof claims.sub === "string" ? claims.sub : "";
  }

  get token(): string {
    return this.access;
  }

  /** The token a read after the first answers: rotated, as Convex Auth's client refreshes. */
  async rotate(): Promise<string> {
    const rotated: unknown = await this.hosted.mutation(refresh, {
      refreshToken: this.refreshToken,
    });
    if (!record(rotated) || rotated.kind !== "rotated" || !record(rotated.tokens))
      throw new Error(`refreshSession answered ${JSON.stringify(rotated)}`);
    const { accessToken, refreshToken } = rotated.tokens;
    if (typeof accessToken !== "string" || typeof refreshToken !== "string")
      throw new Error("refreshSession's tokens are not text");
    this.access = accessToken;
    this.refreshToken = refreshToken;
    return accessToken;
  }

  async end(): Promise<void> {
    await this.hosted.mutation(signOut, { refreshToken: this.refreshToken });
  }

  static decode(hosted: ConvexHttpClient, answer: unknown): Session {
    const tokens = record(answer) && answer.status === "complete" ? answer.tokens : undefined;
    if (
      !record(tokens) ||
      typeof tokens.accessToken !== "string" ||
      typeof tokens.refreshToken !== "string" ||
      typeof tokens.userId !== "string"
    )
      throw new Error(`a sign-in answered ${JSON.stringify(answer)}`);
    return new Session(hosted, tokens.accessToken, tokens.refreshToken, tokens.userId);
  }
}

/**
 * What the device received and sent: row bodies, identity reads, push calls, page opens, and
 * page watches with the fingerprints they name.
 */
class Wire {
  bodies = 0;
  identities = 0;
  pushes = 0;
  opens = 0;
  watches = 0;
  known = 0;
  /** The row bodies that answered a `rows` watch, of `bodies`. */
  watched = 0;
  readonly keys = new Set<string>();
  readonly users = new Set<string>();
  readonly #identity = new Set<number>();
  readonly #kinds = new Map<number, string>();

  sent(text: string): void {
    const frame: unknown = JSON.parse(text);
    if (!record(frame)) return;
    if (frame.type === "Mutation" && frame.udfPath === "embedded:push") this.pushes += 1;
    if (frame.type !== "ModifyQuerySet" || !Array.isArray(frame.modifications)) return;
    for (const change of frame.modifications) {
      if (!record(change) || change.type !== "Add" || change.udfPath !== "embedded:pull") continue;
      const args: unknown = Array.isArray(change.args) ? change.args[0] : undefined;
      const request = record(args) ? args.request : undefined;
      if (!record(request)) continue;
      if (typeof change.queryId === "number" && typeof request.kind === "string")
        this.#kinds.set(change.queryId, request.kind);
      if (request.kind === "open" || request.kind === "rerun") this.opens += 1;
      if (request.kind === "rows") {
        this.watches += 1;
        const known = record(request.known) ? request.known.$bytes : undefined;
        if (typeof known === "string") this.known += Buffer.from(known, "base64").length / 8;
      }
      if (request.kind !== "identity" || typeof change.queryId !== "number") continue;
      this.identities += 1;
      this.#identity.add(change.queryId);
    }
  }

  received(text: string): void {
    const frame: unknown = JSON.parse(text);
    if (!record(frame) || frame.type !== "Transition" || !Array.isArray(frame.modifications))
      return;
    for (const change of frame.modifications) {
      if (!record(change) || !record(change.value)) continue;
      const { value } = change;
      if (typeof change.queryId === "number" && this.#identity.has(change.queryId)) {
        if (typeof value.identityKey === "string") this.keys.add(value.identityKey);
        if (typeof value.userId === "string") this.users.add(value.userId);
      }
      let bodies = 0;
      for (const page of Array.isArray(value.pages) ? value.pages : [value])
        if (record(page) && Array.isArray(page.changes)) bodies += page.changes.length;
      this.bodies += bodies;
      if (
        bodies > 0 &&
        typeof change.queryId === "number" &&
        this.#kinds.get(change.queryId) === "rows"
      )
        this.watched += bodies;
    }
  }

  /** The counts since the last take, which starts them again. */
  take(): Counts {
    const { bodies, identities, pushes, opens, watches, known, watched } = this;
    this.bodies = 0;
    this.identities = 0;
    this.pushes = 0;
    this.opens = 0;
    this.watches = 0;
    this.known = 0;
    this.watched = 0;
    return { bodies, identities, pushes, opens, watches, known, watched };
  }
}

/**
 * The `principal` product check: {@link Principal}, {@link Partition} and {@link Unpushed} under
 * Convex Auth 2.0, whose token names a session, so each sign-in a new `tokenIdentifier`. One
 * device on the addon signs up a user (`linear/convex/accounts.ts`) whose `scale` rows the
 * deployment holds (`owned:seed`), every token read after the first a refresh of its session.
 *
 * 1. `read`: signed in, the device's held `owned:mine` reads the user's rows whole: N row bodies.
 * 2. `whoami`: `owned:whoami`, whose handler calls `getAuthUserId`, run on the device with the
 *    network cut answers the user and session the deployment's run answers.
 * 3. `again`: signed out on both sides (`clearAuth`, then the session's `signOut`), and signed in
 *    with a new session: the identity read names the same partition key, and the held list
 *    answers every row again with 0 row bodies on the partition's watch. The signed-out
 *    partition's open, which Convex runs again under the new token before the identity read
 *    moves the store ({@link Paused}), is counted beside it in `bodies`.
 * 4. `left`: a write online binds the replica to the principal; one written offline in that
 *    session, which then signs out and ends, lands once the next session of the same user signs
 *    in, its replay's `getAuthUserId` the user.
 *
 * 5. `clear`: a write offline, then `clear()`: the user's rows held go (0 held), the writes in
 *    flight stay as many, and back online the owed write lands once, under the user ({@link Clear}).
 *
 * Counted: row bodies, identity reads and push calls in each phase; each identity read and push
 * call is one `getSession` on the deployment, and the device's own runs make none.
 */
export class PrincipalCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "principal");
    verdict.watch();
    let stage = "signup";
    const guard = setTimeout(
      () => verdict.fail(`the principal check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const username = `principal-${run}`;
    const password = `correct-horse-${crypto.randomUUID()}`;
    const hosted = new ConvexHttpClient(url);
    const wire = new Wire();
    const device = new Replica(join(stores, `principal-${run}`, "store.db"), url, {
      taps: { sent: (text) => wire.sent(text), received: (text) => wire.received(text) },
    });
    const bounded = async <T>(what: string, wait: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const answer = await Promise.race([wait.then((value) => ({ value })), late]);
      clearTimeout(timer);
      if (answer === undefined)
        failures.push(
          `${what}: no answer within ${settleMs} ms, ${JSON.stringify(device.state())}`,
        );
      return answer?.value;
    };
    const enter = async (session: Session): Promise<boolean> => {
      let read = 0;
      const admitted = new Promise<boolean>((resolve) =>
        device.auth(async () => (read++ === 0 ? session.token : await session.rotate()), resolve),
      );
      return (await bounded(`${stage}: admission`, admitted)) === true;
    };
    const as = (session: Session): ConvexHttpClient => {
      const client = new ConvexHttpClient(url);
      client.setAuth(session.token);
      return client;
    };

    const first = Session.decode(hosted, await hosted.mutation(signUp, { username, password }));
    await as(first).mutation(seed, { run, count: scale });
    await device.open(true);
    wire.take();

    stage = "read";
    if (!(await enter(first))) failures.push("read: the first session was not admitted");
    const held = await bounded(
      stage,
      device.hold<Owned>(mine, { run }, (rows) => rows?.length === scale),
    );
    await bounded(`${stage}: idle`, device.idle());
    const read = wire.take();

    stage = "whoami";
    const deployed = (await as(first).query(whoami, {})) as Who;
    device.network.cut();
    const local = (await device.query(whoami, {})) as Who;
    device.network.raise();
    await bounded(`${stage}: idle`, device.idle());
    if (local.user !== deployed.user || local.session !== deployed.session)
      failures.push(
        `whoami: the device answered ${JSON.stringify(local)}, the deployment ${JSON.stringify(deployed)}`,
      );
    if (deployed.user !== first.user || deployed.session !== first.id)
      failures.push(`whoami: the deployment answered ${JSON.stringify(deployed)}`);
    wire.take();

    stage = "signout";
    device.signOut();
    await first.end();
    const revoked = (await as(first).query(whoami, {})) as Who;
    if (revoked.user !== null)
      failures.push(`signout: a revoked session's getAuthUserId answered ${revoked.user}`);
    await bounded(`${stage}: idle`, device.idle());
    const signedOut = wire.take();

    stage = "again";
    const second = Session.decode(hosted, await hosted.mutation(signIn, { username, password }));
    if (second.id === first.id) failures.push("again: the second sign-in named the first session");
    if (!(await enter(second))) failures.push("again: the second session was not admitted");
    const reread = await bounded(
      stage,
      device.until<Owned>(mine, { run }, (rows) => rows?.length === scale),
    );
    await bounded(`${stage}: idle`, device.idle());
    const again = wire.take();
    if (again.watched > 0)
      failures.push(`again: the partition's watch received ${again.watched} row bodies`);

    stage = "bind";
    await bounded(stage, device.mutation(add, { run, n: scale }));
    await bounded(`${stage}: idle`, device.idle());
    const bind = wire.take();

    stage = "clear";
    device.network.cut();
    await bounded(stage, device.mutation(add, { run, n: scale + 2 }));
    const heldBefore = (await device.query(mine, { run })) as Owned;
    const owedBefore = device.inflight();
    await bounded(`${stage}: clear`, device.clear());
    const heldAfter = (await device.query(mine, { run })) as Owned;
    const owedAfter = device.inflight();
    device.network.raise();
    await bounded(`${stage}: idle`, device.idle());
    const landing = ((await as(second).query(mine, { run })) as Owned) ?? [];
    const cleared = landing.filter((row) => row.n === scale + 2);
    if (heldAfter?.length !== 0)
      failures.push(`clear: the store holds ${heldAfter?.length} rows after clear, not 0`);
    if (owedAfter !== owedBefore)
      failures.push(`clear: ${owedBefore} writes in flight before clear, ${owedAfter} after`);
    if (cleared.length !== 1 || cleared[0]?.owner !== first.user)
      failures.push(`clear: the deployment holds ${JSON.stringify(cleared)} for the owed write`);
    wire.take();

    stage = "left";
    device.network.cut();
    await bounded(stage, device.mutation(add, { run, n: scale + 1 }));
    const offline = await device.query(mine, { run });
    device.signOut();
    await second.end();
    device.network.raise();
    await bounded(`${stage}: idle`, device.idle());
    const left = wire.take();

    stage = "next";
    const third = Session.decode(hosted, await hosted.mutation(signIn, { username, password }));
    const live = new ConvexClient(url);
    live.setAuth(async () => third.token);
    const holds = (rows: Owned, n: number) => rows?.some((row) => row.n === n) === true;
    const arrived = new Promise<Owned>((resolve) =>
      live.onUpdate(mine, { run }, (rows: Owned) => {
        if (holds(rows, scale) && holds(rows, scale + 1)) resolve(rows);
      }),
    );
    if (!(await enter(third))) failures.push("next: the third session was not admitted");
    const landed = (await bounded(stage, arrived)) ?? null;
    await live.close();
    await bounded(`${stage}: idle`, device.idle());
    const next = wire.take();
    const wrote = (n: number) => landed?.filter((row) => row.n === n) ?? [];
    for (const n of [scale, scale + 1]) {
      const rows = wrote(n);
      if (rows.length !== 1 || rows[0]?.owner !== first.user)
        failures.push(`next: the deployment holds ${JSON.stringify(rows)} for row ${n}`);
    }
    if (wire.keys.size !== 1)
      failures.push(`the identity reads named ${wire.keys.size} partition keys for one user`);
    if (wire.users.size !== 1 || !wire.users.has(first.user))
      failures.push(`the identity reads named users ${JSON.stringify([...wire.users])}`);

    await device.destroy();
    clearTimeout(guard);
    for (const failure of failures) console.error(`principal: ${failure}`);
    const phases = { read, signedOut, again, bind, left, next };
    const clearing = {
      heldBefore: heldBefore?.length,
      heldAfter: heldAfter?.length,
      owedBefore,
      owedAfter,
      landed: cleared.length,
    };
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "principal",
      phase: "once",
      ops: 1,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      sessions: [first.id, second.id, third.id],
      user: first.user,
      keys: [...wire.keys],
      held: held?.length,
      reread: reread?.length,
      offline: Array.isArray(offline) ? offline.length : offline,
      whoami: { deployed, local, revoked },
      phases,
      clearing,
      check: { pass: failures.length === 0, failures },
    };
    console.log(`principal: ${JSON.stringify(report)}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.principal.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
