import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { connect, createServer, type Server, type Socket } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { type BrowserContext, chromium, type Page } from "playwright";

import { Backend } from "../../../../tools/backend.ts";
import { Application } from "./application.ts";
import { record } from "./json.ts";
import { Origin } from "./origin.ts";

/** A hang guard for the harness, never a product clock. */
const GUARD = 60_000;
/** How long the row leaves a call with a worker, or Chromium with its log, before it looks. */
const SETTLE = 8_000;

const pause = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));

/** The deployment's port behind one that can hold back every byte the deployment answers, so a
 * device stays connected and what it asked stays unanswered. */
class Withheld {
  private readonly answers = new Set<Socket>();
  private readonly server: Server;
  private withheld = false;

  constructor(target: number) {
    this.server = createServer((device) => {
      const deployment = connect(target, "127.0.0.1");
      this.answers.add(deployment);
      if (this.withheld) deployment.pause();
      deployment.on("data", (bytes) => device.write(bytes));
      device.on("data", (bytes) => deployment.write(bytes));
      for (const [one, other] of [
        [device, deployment],
        [deployment, device],
      ] as const) {
        one.on("error", () => other.destroy());
        one.on("close", () => {
          this.answers.delete(deployment);
          other.destroy();
        });
      }
    });
  }

  async listen(): Promise<string> {
    await new Promise<void>((listening) => this.server.listen(0, "127.0.0.1", listening));
    const address = this.server.address();
    if (typeof address !== "object" || address === null)
      throw new Error("the withheld deployment has no port");
    return `http://127.0.0.1:${address.port}`;
  }

  hold(withheld: boolean): void {
    this.withheld = withheld;
    for (const answer of this.answers) {
      if (withheld) answer.pause();
      else answer.resume();
    }
  }

  close(): void {
    for (const answer of this.answers) answer.destroy();
    this.server.close();
  }
}

/** A new account's session, each token of it minted as an application's refresh mints one. */
class Session {
  /** The subject every token of the session names, which a stamp would hold. */
  readonly subject: string;
  private refresh: string;
  private refreshing: Promise<string> | undefined;
  private readonly application: Application;
  private readonly backend: Backend;

  private constructor(
    application: Application,
    backend: Backend,
    subject: string,
    refresh: string,
  ) {
    this.application = application;
    this.backend = backend;
    this.subject = subject;
    this.refresh = refresh;
  }

  static async open(application: Application, backend: Backend): Promise<Session> {
    const answer = await application.called(
      backend,
      "mutation",
      "accounts:signUpWithUsernamePassword",
      { username: "ada", password: "correct horse battery" },
    );
    const { access, refresh } = Session.tokens(answer);
    const claims: unknown = JSON.parse(
      Buffer.from(access.split(".")[1] ?? "", "base64url").toString(),
    );
    if (!record(claims) || typeof claims.sub !== "string")
      throw new Error("the sign-up's token names no subject");
    return new Session(application, backend, claims.sub, refresh);
  }

  /** A new access token. Calls that overlap share one refresh: a refresh token spent twice ends its
   * session. */
  token(): Promise<string> {
    this.refreshing ??= this.refreshed().finally(() => {
      this.refreshing = undefined;
    });
    return this.refreshing;
  }

  private async refreshed(): Promise<string> {
    const { access, refresh } = Session.tokens(
      await this.application.called(this.backend, "mutation", "accounts:refreshSession", {
        refreshToken: this.refresh,
      }),
    );
    this.refresh = refresh;
    return access;
  }

  private static tokens(answer: unknown): { access: string; refresh: string } {
    const tokens = record(answer) && record(answer.tokens) ? answer.tokens : {};
    const { accessToken: access, refreshToken: refresh } = tokens;
    if (typeof access !== "string" || typeof refresh !== "string")
      throw new Error(`the sign-in answered ${JSON.stringify(answer)}`);
    return { access, refresh };
  }
}

/** One device's tab, every value its page gave `localStorage`, and whether its session stands. */
class Device {
  readonly page: Page;
  readonly written: string[] = [];
  private readonly context: BrowserContext;
  private readonly heard = new Set<string>();
  private readonly waiting = new Map<string, () => void>();

  private constructor(context: BrowserContext, page: Page) {
    this.context = context;
    this.page = page;
  }

  static async open(
    profile: string,
    origin: Origin,
    deployment: string,
    session: Session,
  ): Promise<Device> {
    const context = await chromium.launchPersistentContext(profile, { headless: true });
    const device = new Device(context, await context.newPage());
    await device.page.exposeBinding("typistTold", (_source, told: unknown) => device.told(told));
    await device.page.exposeBinding("typistToken", () => session.token());
    await device.page.goto(`${origin.url}?open=${encodeURIComponent(deployment)}`);
    await device.until("opened");
    return device;
  }

  get version(): string {
    return this.context.browser()?.version() ?? "unknown";
  }

  private told(told: unknown): void {
    if (!record(told) || typeof told.kind !== "string") return;
    if (told.kind === "stored" && typeof told.value === "string") this.written.push(told.value);
    const event = told.kind === "signed" ? `signed ${String(told.authenticated)}` : told.kind;
    this.heard.add(event);
    this.waiting.get(event)?.();
  }

  private until(event: string): Promise<void> {
    if (this.heard.has(event)) return Promise.resolve();
    return new Promise((done, failed) => {
      const guard = setTimeout(
        () => failed(new Error(`staged: never heard ${event}, only ${[...this.heard].join(", ")}`)),
        GUARD,
      );
      this.waiting.set(event, () => {
        clearTimeout(guard);
        done();
      });
    });
  }

  async sign(): Promise<void> {
    await this.page.evaluate(() => globalThis.typist.sign(true));
    await this.until("signed true");
  }

  signOut(): Promise<void> {
    return this.page.evaluate(() => globalThis.typist.sign(false));
  }

  /** What the origin's `localStorage` holds, a key and its value a line. */
  async held(): Promise<string[]> {
    return await this.page.evaluate(() =>
      Object.keys(localStorage).map((key) => `${key} = ${localStorage.getItem(key) ?? ""}`),
    );
  }

  /** Ends the store's worker from inside it, after `busy` ms in which it reads no message. */
  kill(busy: number): void {
    const [worker] = this.page.workers();
    if (worker === undefined) throw new Error("staged: the device has no worker");
    worker
      .evaluate((ms) => {
        const until = performance.now() + ms;
        while (performance.now() < until);
        globalThis.close();
      }, busy)
      .catch(() => undefined);
  }

  close(): Promise<void> {
    return this.context.close();
  }
}

/** What a run of the row saw of one secret, at each moment it looked. */
interface Seen {
  readonly moment: string;
  readonly secret: boolean;
  readonly identity: boolean;
}

/**
 * The `staged` row: a signed-in device calls a mutation with a sealed argument while the deployment
 * withholds its audience's keys, in Chromium on the browser module. In `untaken` the worker dies
 * before it reads the call; in `laid` it lays the call in the outbox first, and each case holds the
 * outbox to that. Red where the page ever gave `localStorage` the argument's plaintext
 * (docs/spec/fields/sealed.yaml, Laid, Unkeyed), the profile's files hold it once the browser
 * closed, or `localStorage` names the account after its sign-out.
 */
export class StagedCheck {
  private readonly page: string;
  private readonly convex: string;
  private readonly cache: string;
  private readonly application: Application;

  constructor(page: string, convex: string, functions: string, cache: string) {
    this.page = page;
    this.convex = convex;
    this.cache = cache;
    this.application = new Application(convex, functions, cache);
  }

  async run(): Promise<boolean> {
    const backend = await Backend.open(`staged-${process.pid}`, this.convex, this.cache);
    const scratch: string[] = [];
    const withheld = new Withheld(Number(new URL(backend.url).port));
    const origin = await Origin.open(this.page, this.page);
    try {
      scratch.push(await this.application.deploy(backend));
      const deployment = await withheld.listen();
      const session = await Session.open(this.application, backend);
      const vault = await this.application.called(backend, "mutation", "vaults:open", {
        run: "staged",
      });
      if (typeof vault !== "string") throw new Error(`vaults:open answered ${String(vault)}`);
      let held = true;
      for (const [name, busy] of [
        ["untaken", 2_000],
        ["laid", 0],
      ] as const) {
        const profile = mkdtempSync(join(tmpdir(), "staged-"));
        scratch.push(profile);
        withheld.hold(false);
        const device = await Device.open(profile, origin, deployment, session);
        const secret = `SECRET-${name}-${process.pid}`;
        const seen: Seen[] = [];
        const look = async (moment: string): Promise<void> => {
          const lines = (await device.held()).join("\n");
          seen.push({
            moment,
            secret: lines.includes(secret),
            identity: lines.includes(session.subject),
          });
        };
        const { version } = device;
        await device.sign();
        withheld.hold(true);
        if (busy > 0) {
          device.kill(busy);
          // The worker is inside its busy wait before the page makes the call.
          await pause(500);
        }
        const call = device.page.evaluate(([to, owner]) => globalThis.typist.pay(to, owner), [
          vault,
          secret,
        ] as const);
        call.catch(() => undefined);
        await pause(SETTLE);
        await look(
          busy > 0 ? "after the worker died with the call unread" : "with the call waiting",
        );
        if (busy === 0) {
          device.kill(0);
          await pause(1_000);
          await look("after the worker died");
        }
        await device.signOut();
        await pause(1_000);
        await look("after sign-out");
        const written = device.written.some((value) => value.includes(secret));
        await device.close();
        const files = StagedCheck.files(profile, secret);
        const plain = written || files.length > 0 || seen.some((each) => each.secret);
        const named = seen.at(-1)?.identity === true;
        const at = (which: "secret" | "identity"): string =>
          seen
            .filter((each) => each[which])
            .map(({ moment }) => moment)
            .join(", ") || "never";
        held &&= !plain && !named;
        console.log(
          `gate staged ${name} call leaves no sealed plaintext: ${plain ? "FAIL" : "pass"} (chromium ${version}; written to localStorage ${written}; held ${at("secret")}; in the closed profile's files ${files.join(" ") || "none"})`,
        );
        console.log(
          `gate staged ${name} call leaves no account after sign-out: ${named ? "FAIL" : "pass"} (held ${at("identity")})`,
        );
        withheld.hold(false);
        const laid = await this.laid(profile, origin, deployment, session);
        const premised = laid === (name === "laid");
        held &&= premised;
        console.log(
          `gate staged ${name} call was ${name === "laid" ? "" : "not "}in the outbox: ${premised ? "pass" : "FAIL"}`,
        );
      }
      return held;
    } finally {
      origin.close();
      withheld.close();
      await backend.close();
      for (const dir of scratch) rmSync(dir, { recursive: true, force: true });
    }
  }

  /**
   * Whether the closed `profile`'s outbox held the call: with every stage key removed, the device
   * opened again as the same account keeps it as a call revision (docs/spec/mutations/revisions.yaml,
   * Called), which only an outbox that held it can make.
   */
  private async laid(
    profile: string,
    origin: Origin,
    deployment: string,
    session: Session,
  ): Promise<boolean> {
    const context = await chromium.launchPersistentContext(profile, { headless: true });
    const blank = await context.newPage();
    await blank.route("**/page.js", (route) => route.fulfill({ body: "" }));
    await blank.goto(origin.url);
    await blank.evaluate(() => {
      for (const key of Object.keys(localStorage))
        if (key.includes(":stage:")) localStorage.removeItem(key);
    });
    await context.close();
    const device = await Device.open(profile, origin, deployment, session);
    try {
      await device.sign();
      await pause(SETTLE);
      const revised = await device.page.evaluate(() => globalThis.typist.revised());
      // A session that ended meanwhile refuses this, so an empty answer is the account's own.
      await session.token();
      return revised.includes("vaults:seat");
    } finally {
      await device.close();
    }
  }

  /** The files under `profile` whose bytes hold `secret`, as Latin-1 or UTF-16 text. */
  private static files(profile: string, secret: string): string[] {
    const found: string[] = [];
    for (const entry of readdirSync(profile, { recursive: true, withFileTypes: true })) {
      if (!entry.isFile()) continue;
      const bytes = readFileSync(join(entry.parentPath, entry.name));
      if (bytes.includes(secret) || bytes.includes(Buffer.from(secret, "utf16le")))
        found.push(entry.name);
    }
    return found;
  }
}
