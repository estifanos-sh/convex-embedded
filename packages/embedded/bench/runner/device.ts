import { type BrowserContext, chromium, type Page } from "playwright";

import type { Backend } from "../../../../tools/backend.ts";
import type { Application } from "./application.ts";
import { record } from "./json.ts";

/** A hang guard for the harness, never a product clock. */
const GUARD = 60_000;

export const pause = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));

/** A new account's session, each token of it minted as an application's refresh mints one. */
export class Session {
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

  /** `username`'s account signed up, or where `returning` signed in again: Convex Auth mints each
   * sign-in a session of its own, so its tokens name another subject. */
  static async open(
    application: Application,
    backend: Backend,
    username: string,
    returning = false,
  ): Promise<Session> {
    const answer = await application.called(
      backend,
      "mutation",
      returning ? "accounts:signInWithUsernamePassword" : "accounts:signUpWithUsernamePassword",
      { username, password: "correct horse battery" },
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
export class Device {
  readonly page: Page;
  readonly written: string[] = [];
  private readonly context: BrowserContext;
  private readonly heard = new Set<string>();
  private readonly waiting = new Map<string, () => void>();

  private constructor(context: BrowserContext, page: Page) {
    this.context = context;
    this.page = page;
  }

  /** The first tab of `profile`, its page at `url` open on `deployment`; `token` answers each token
   * its client asks for. */
  static async open(
    profile: string,
    url: string,
    deployment: string,
    token: (forced: boolean) => Promise<string>,
  ): Promise<Device> {
    const context = await chromium.launchPersistentContext(profile, { headless: true });
    return await Device.tab(context, `${url}?open=${encodeURIComponent(deployment)}`, token);
  }

  private static async tab(
    context: BrowserContext,
    url: string,
    token: (forced: boolean) => Promise<string>,
  ): Promise<Device> {
    const device = new Device(context, await context.newPage());
    await device.page.exposeBinding("typistTold", (_source, told: unknown) => device.told(told));
    await device.page.exposeBinding("typistToken", (_source, forced: boolean) => token(forced));
    await device.page.goto(url);
    await device.until("opened");
    return device;
  }

  /** Another tab of the device, at the same page. */
  another(token: (forced: boolean) => Promise<string>): Promise<Device> {
    return Device.tab(this.context, this.page.url(), token);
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
        () => failed(new Error(`a tab never heard ${event}, only ${[...this.heard].join(", ")}`)),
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

  /** Takes the browser off the network, or puts it back: its sockets and requests fail while off. */
  offline(off: boolean): Promise<void> {
    return this.context.setOffline(off);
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

  /** How many stage frames hold `text`. */
  async stages(text: string): Promise<number> {
    return (await this.held()).filter((line) => line.includes(":stage:") && line.includes(text))
      .length;
  }

  /** Ends the store's worker from inside it, after `busy` ms in which it reads no message. */
  kill(busy: number): void {
    const [worker] = this.page.workers();
    if (worker === undefined) throw new Error("the device has no worker");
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
