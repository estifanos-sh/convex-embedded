// node --import ./packages/embedded/bench/scale/hook.ts packages/embedded/bench/scale/device.ts \
//   <application> <url> <passkey> <origin> <name>
//
// One notes device on the Node addon for `bench/scale.ts`, driven by one JSON request a line on
// stdin and answering one JSON line a request on stdout (`{ id, ...answer }`), so the harness
// times each operation in the process that runs it and reads that process's memory. It signs in
// as `<name>` with the run user's software passkey (`bench/scale/passkey.ts`). Never shipped.
import { createRequire } from "node:module";
import { createInterface } from "node:readline";

import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { record, text } from "../../src/lib/record.ts";
import { marked } from "./marked.ts";
import { Passkey, type Tokens } from "./passkey.ts";
import { Plug } from "./plug.ts";
import { Split } from "./split.ts";

type Args = Record<string, Value>;

/** A query the device holds, as a screen holds what it shows: each answer counted. */
interface Held {
  at: number;
  readonly stop: () => void;
  answers: number;
  last: unknown;
  /** While recording, each answer's JSON and the wall time it was handed at. */
  seen?: { at: number; text: string }[];
}

const now = (): number => performance.now();

/**
 * The forced token fetches a wait may see with its answer still missing before it is a stuck
 * writer: the client forces one at each connect and at each refetch before its token expires, which
 * re-authenticates the open socket without a reconnect, so a writer whose push never lands fails by
 * name rather than hanging the run. An unplugged device fetches no token, so its waits have no such
 * round.
 */
const STUCK = 3;

/** The JSON size of an answer, which stands for what a screen is handed. */
const size = (answer: unknown): number => JSON.stringify(answer ?? null).length;

type Traced =
  | { kind: "idle" }
  | { kind: "asked"; spans: Map<string, Record<string, number>>; stop: () => void };

class Device {
  private client: ConvexEmbeddedClient | undefined;
  private readonly held = new Map<string, Held>();
  /**
   * The spans the client published since `trace`, by name: count, summed duration and numeric
   * attributes. The core builds a span only while something observes the trace, so a device counts
   * them from `trace` to `counters` alone and is timed, outside those, as an app that observes none.
   */
  private traced: Traced = { kind: "idle" };
  /** While set, a forced token fetch answers the cached token, as a suspended app misses its refetch. */
  private stalled = false;
  /** The session it signed in to, its refresh token rotated as the client refreshes it. */
  private tokens: Tokens | undefined;
  /** The store this device opened, which names it in a stuck writer's error. */
  private path = "";
  /** The write it called last, which names what a stuck wait was waiting behind. */
  private written = "none";
  /** The forced token fetches the client asked for, each a round a stuck wait counts. */
  private fetched = 0;
  /** The stuck waits to tell of each token fetch. */
  private readonly fetching = new Set<() => void>();

  private readonly application: string;
  private readonly url: string;
  private readonly passkey: Passkey;
  private readonly name: string;

  constructor(application: string, url: string, passkey: Passkey, name: string) {
    this.application = application;
    this.url = url;
    this.passkey = passkey;
    this.name = name;
  }

  /**
   * `wait`, failed by name once the client has forced a token fetch {@link STUCK} times while it is
   * still unanswered: the device, what it waited for, the last write called and what is still in
   * flight.
   */
  private unstuck<T>(what: string, wait: Promise<T>): Promise<T> {
    const client = this.open;
    const from = this.fetched;
    const stuck = Promise.withResolvers<never>();
    const seen = (): void => {
      const rounds = this.fetched - from;
      if (rounds < STUCK) return;
      const { connectionCount, inflightMutations, inflightActions } = client.connectionState();
      stuck.reject(
        new Error(
          `STUCK writer: device ${this.path} still waiting on ${what} after ${rounds} forced token fetches with no answer (connection ${connectionCount}); last write called ${this.written}, ${inflightMutations} mutations and ${inflightActions} actions in flight`,
        ),
      );
    };
    this.fetching.add(seen);
    return Promise.race([wait, stuck.promise]).finally(() => this.fetching.delete(seen));
  }

  /**
   * Resolves once the client has forced {@link STUCK} token fetches from now: the hang guard of a
   * wait the harness makes outside this device, which a stuck wait inside it fails by.
   */
  rounds(): Promise<number> {
    const from = this.fetched;
    const passed = Promise.withResolvers<number>();
    const seen = (): void => {
      if (this.fetched - from < STUCK) return;
      this.fetching.delete(seen);
      passed.resolve(this.fetched - from);
    };
    this.fetching.add(seen);
    return passed.promise;
  }

  private get open(): ConvexEmbeddedClient {
    if (this.client === undefined) throw new Error("the store is closed");
    return this.client;
  }

  async start(path: string, online: boolean): Promise<Record<string, number>> {
    this.path = path;
    // Offline is the network down: the app still names its deployment and keeps its session.
    if (online) {
      plug.replug();
      this.tokens = await this.passkey.signIn(this.url, this.name);
    } else plug.unplug();
    const began = now();
    const client = new ConvexEmbeddedClient(plug.url, {
      application: this.application,
      path,
    });
    if (this.traced.kind === "asked")
      this.traced = { ...this.traced, stop: Device.observe(client, this.traced.spans) };
    if (this.tokens !== undefined) {
      const url = plug.url;
      client.setAuth(async ({ forceRefreshToken }) => {
        if (forceRefreshToken) {
          this.fetched += 1;
          for (const seen of this.fetching) seen();
        }
        const tokens = this.tokens;
        if (tokens === undefined) return null;
        if (!forceRefreshToken || this.stalled) return tokens.access;
        this.tokens =
          (await Passkey.refreshed(url, tokens.refresh).catch(() => tokens)) ?? undefined;
        return this.tokens?.access ?? null;
      });
    }
    await client.open();
    this.client = client;
    return { ms: now() - began };
  }

  /** Holds `name(args)` under `tag` and answers once its first answer `ready` accepts arrives. */
  hold(tag: string, name: string, args: Args, ready: (answer: unknown) => boolean = () => true) {
    const began = now();
    return this.unstuck(
      `the first answer of ${name} held as ${tag}`,
      new Promise<Record<string, number>>((resolve, reject) => {
        let done = false;
        const entry: Held = {
          at: 0,
          answers: 0,
          last: undefined,
          stop: this.open.onUpdate(
            makeFunctionReference<"query">(name),
            args,
            (answer: unknown) => {
              entry.answers += 1;
              entry.last = answer;
              entry.at = now();
              entry.seen?.push({
                at: performance.timeOrigin + entry.at,
                text: JSON.stringify(answer ?? null),
              });
              const waiting = this.waiting.get(tag);
              this.waiting.delete(tag);
              waiting?.();
              if (done || answer === undefined || !ready(answer)) return;
              done = true;
              resolve({ ms: now() - began, bytes: size(answer), rows: rows(answer) });
            },
            (error: Error) => reject(error),
          ),
        };
        this.held.get(tag)?.stop();
        this.held.set(tag, entry);
      }),
    );
  }

  /**
   * Holds `name(args)`'s first page under `tag` as `usePaginatedQuery` does, split in two whenever
   * it outgrows twice `numItems` (`bench/scale/split.ts`); answers on the first page's first answer.
   */
  split(tag: string, name: string, args: Args, numItems: number) {
    const began = now();
    return new Promise<Record<string, number>>((resolve, reject) => {
      let done = false;
      const split: Split = new Split(
        (pageArgs, answered) =>
          this.open.onUpdate(makeFunctionReference<"query">(name), pageArgs, answered, (error) =>
            reject(error),
          ),
        args,
        numItems,
        () => {
          entry.answers = split.answers;
          entry.last = { page: split.page, held: split.held, splits: split.splits };
          entry.at = now();
          const waiting = this.waiting.get(tag);
          this.waiting.delete(tag);
          waiting?.();
          if (done) return;
          done = true;
          resolve({ ms: now() - began, rows: split.page.length });
        },
      );
      const entry: Held = { at: 0, answers: 0, last: undefined, stop: () => split.stop() };
      this.held.get(tag)?.stop();
      this.held.set(tag, entry);
    });
  }

  /**
   * Answers once the query held under `tag` is handed an answer whose JSON holds `needle`: the time
   * from this request, and the answers it was handed meanwhile.
   */
  until(tag: string, needle: string): Promise<{ ms: number; answers: number }> {
    const began = now();
    const entry = this.held.get(tag);
    if (entry === undefined) throw new Error(`nothing held as ${tag}`);
    const from = entry.answers;
    return this.unstuck(
      `${tag} to show ${needle}`,
      new Promise((resolve) => {
        const check = (): void => {
          if (JSON.stringify(entry.last ?? null).includes(needle))
            resolve({ ms: now() - began, answers: entry.answers - from });
          else this.waiting.set(tag, check);
        };
        check();
      }),
    );
  }

  /**
   * Answers once the page held under `tag` lists `rows`, each `key@order`, in a run: the device
   * holds what the deployment committed, which its next answer brings, never a clock.
   */
  agrees(tag: string, rows: readonly string[]): Promise<{ ms: number; answers: number }> {
    const began = now();
    const entry = this.held.get(tag);
    if (entry === undefined) throw new Error(`nothing held as ${tag}`);
    const from = entry.answers;
    const wanted = JSON.stringify(rows).slice(1, -1);
    return new Promise((resolve) => {
      const check = (): void => {
        const page = record(entry.last)?.page;
        const listed = (Array.isArray(page) ? page : []).map(
          (row) => `${text(record(row)?.key)}@${text(record(row)?.order)}`,
        );
        if (JSON.stringify(listed).includes(wanted))
          resolve({ ms: now() - began, answers: entry.answers - from });
        else this.waiting.set(tag, check);
      };
      check();
    });
  }

  /**
   * The account's link code this device shows (docs/spec/sync/keys.yaml, Linked), once it shows
   * one other than `after`: each device it adds spends a code and the next takes its place.
   */
  async code(after: string | undefined): Promise<string> {
    let code = "";
    await this.hold("code", "_embedded/keys:state", {}, (answer) => {
      const link = text(record(answer)?.link);
      if (link === undefined || link === after) return false;
      code = link;
      return true;
    });
    this.drop("code");
    return code;
  }

  /** The `until` waiting on each tag, run on that tag's next answer. */
  private readonly waiting = new Map<string, () => void>();

  /** Drops every held query, as a screen closing. */
  release(): void {
    for (const tag of this.held.keys()) this.drop(tag);
  }

  drop(tag: string): void {
    this.held.get(tag)?.stop();
    this.held.delete(tag);
  }

  /**
   * A paginated query read as `usePaginatedQuery` reads it while a person scrolls to its end: the
   * first page from the start, each next from the cursor the one before answered, every page held.
   * Answers each page's time from its request to its first answer.
   */
  async scroll(
    tag: string,
    name: string,
    args: Args,
    numItems: number,
    limit: number,
    from: string | null = null,
    first = 0,
  ) {
    const pages: number[] = [];
    const bytes: number[] = [];
    let cursor: string | null = from;
    let total = 0;
    for (let at = first; at < first + limit; at++) {
      const answered = await this.hold(`${tag}#${at}`, name, {
        ...args,
        paginationOpts: { numItems, cursor },
      });
      pages.push(answered.ms);
      bytes.push(answered.bytes);
      const page = record(this.held.get(`${tag}#${at}`)?.last);
      total += Array.isArray(page?.page) ? page.page.length : 0;
      if (page?.isDone === true) break;
      cursor = text(page?.continueCursor) ?? null;
      if (cursor === null) break;
    }
    return { pages, bytes, rows: total, cursor };
  }

  /**
   * The counting allocator's process totals (`crates/node/src/counted.rs`), on an addon built with
   * `--features heap` and named by `CONVEX_EMBEDDED_NATIVE`.
   */
  async heap(): Promise<Record<string, number>> {
    const path = process.env.CONVEX_EMBEDDED_NATIVE;
    if (path === undefined) throw new Error("heap needs CONVEX_EMBEDDED_NATIVE");
    const addon: { heapRead(): number[] } = createRequire(import.meta.url)(path);
    const [allocated = 0, blocks = 0, live = 0, peak = 0] = addon.heapRead();
    return { allocated, blocks, live, peak };
  }

  /** Answers per held query since the last `answers`, by tag. */
  /** The latest answer held as `tag`. */
  read(tag: string): unknown {
    return this.held.get(tag)?.last;
  }

  /** Starts recording the answers held as `tag`: each one's JSON and wall time. */
  record(tag: string): void {
    const entry = this.held.get(tag);
    if (entry === undefined) throw new Error(`nothing held as ${tag}`);
    entry.seen = [];
  }

  /** The answers recorded as `tag` since `record`, which ends. */
  recorded(tag: string): { at: number; text: string }[] {
    const entry = this.held.get(tag);
    const seen = entry?.seen ?? [];
    if (entry !== undefined) delete entry.seen;
    return seen;
  }

  answers(): Record<string, number> {
    const counted: Record<string, number> = {};
    for (const [tag, entry] of this.held) {
      counted[tag] = entry.answers;
      entry.answers = 0;
    }
    return counted;
  }

  async mutate(name: string, args: Args): Promise<{ ms: number; value: unknown }> {
    const began = now();
    this.written = name;
    const value = await this.unstuck(
      `the call ${name}`,
      this.open.mutation(makeFunctionReference<"mutation">(name), args),
    );
    const ms = now() - began;
    const answered: Record<string, number> = {};
    for (const [tag, entry] of this.held)
      if (entry.at >= began) answered[tag] = Math.round(entry.at - began);
    if (process.env.ANSWERS === "1")
      console.error(`answered ${name} ${Math.round(ms)} ${JSON.stringify(answered)}`);
    return { ms, value };
  }

  /** Waits until the device has nothing in flight: its writes answered and its watches current. */
  async idle(): Promise<{ ms: number }> {
    const began = now();
    const client = this.open;
    const quiet = Promise.withResolvers<void>();
    const seen = ({ hasInflightRequests }: { hasInflightRequests: boolean }) => {
      if (!hasInflightRequests) quiet.resolve();
    };
    const stop = client.subscribeToConnectionState(seen);
    seen(client.connectionState());
    await this.unstuck("nothing in flight", quiet.promise).finally(stop);
    return { ms: now() - began };
  }

  /**
   * Calls `name` once for each of `list` at once, then waits for the client to have been in flight
   * and to report nothing in flight: the push carrying them answered, timed from the first call.
   * `beside`: the calls run beside others of this client, so they answer once it resolved them:
   * the client goes quiet only once every call around them is answered, which is no one call's
   * time. Such a call that fails answers its error as `refused`, its caller counting it.
   * `at`: this process's wall time at the calls, the clock its recorded answers are stamped on.
   */
  async burst(
    name: string,
    list: readonly Args[],
    beside = false,
  ): Promise<{ ms: number; local: number; at: number; refused?: string }> {
    const client = this.open;
    let flown = false;
    let called = false;
    const quiet = Promise.withResolvers<void>();
    const seen = ({ hasInflightRequests }: { hasInflightRequests: boolean }) => {
      if (hasInflightRequests) flown = true;
      else if (flown && called) quiet.resolve();
    };
    const stop = client.subscribeToConnectionState(seen);
    const began = now();
    const at = performance.timeOrigin + began;
    this.written = name;
    const calls = this.unstuck(
      `the ${list.length} ${name} calls`,
      Promise.all(
        list.map((args) => client.mutation(makeFunctionReference<"mutation">(name), args)),
      ),
    );
    if (beside) {
      const refused = await calls
        .then(
          () => undefined,
          (error: unknown) => (error instanceof Error ? error.message : String(error)),
        )
        .finally(stop);
      const local = now() - began;
      return { ms: local, local, at, ...(refused === undefined ? {} : { refused }) };
    }
    await calls.catch((error: unknown) => {
      stop();
      throw error;
    });
    const local = now() - began;
    called = true;
    seen(client.connectionState());
    await this.unstuck(`the push of ${list.length} ${name} calls`, quiet.promise).finally(stop);
    return { ms: now() - began, local, at };
  }

  /**
   * Types writer `by`'s `at`th mark into the `f0` held as `tag`, in the turn that reads it: an
   * answer handed between a read and its call would make the call one that deletes what the screen
   * showed (docs/spec/fields/base.yaml, Landed).
   */
  async type(tag: string, name: string, args: Args, by: number, at: number, beside = false) {
    const shown = text(record(this.read(tag))?.f0);
    if (shown === undefined) throw new Error(`${tag} shows no text to type into`);
    return await this.burst(name, [{ ...args, f0: marked(shown, by, at) }], beside);
  }

  memory(): Record<string, number> {
    const { rss, heapUsed, external, arrayBuffers } = process.memoryUsage();
    return { rss, heapUsed, external, arrayBuffers };
  }

  stall(stalled: boolean): void {
    this.stalled = stalled;
  }

  /** The client's connection facts, as Convex's `connectionState` reports them. */
  state() {
    return this.open.connectionState();
  }

  private static observe(
    this: void,
    client: ConvexEmbeddedClient,
    spans: Map<string, Record<string, number>>,
  ): () => void {
    return client.trace.subscribe((span) => {
      const total = spans.get(span.name) ?? { count: 0, ms: 0 };
      total.count = (total.count ?? 0) + 1;
      if (span.end !== undefined) total.ms = (total.ms ?? 0) + (span.end - span.start);
      for (const [key, value] of Object.entries(span.attributes))
        if (typeof value === "number") total[key] = (total[key] ?? 0) + value;
      for (const event of span.events) {
        total[`event.${event.name}`] = (total[`event.${event.name}`] ?? 0) + 1;
        total[`event.${event.name}.ms`] =
          (total[`event.${event.name}.ms`] ?? 0) + (event.at - span.start);
      }
      spans.set(span.name, total);
    });
  }

  /** Counts the client's spans from here, a client opened later among them, until `counters`. */
  trace(): void {
    if (this.traced.kind === "asked") this.traced.stop();
    const spans = new Map<string, Record<string, number>>();
    const stop = this.client === undefined ? () => undefined : Device.observe(this.client, spans);
    this.traced = { kind: "asked", spans, stop };
  }

  counters(): Record<string, Record<string, number>> {
    if (this.traced.kind === "idle") throw new Error("no trace was asked before its counters");
    const { spans, stop } = this.traced;
    stop();
    this.traced = { kind: "idle" };
    return Object.fromEntries(spans);
  }

  async close(): Promise<{ ms: number }> {
    const began = now();
    for (const tag of this.held.keys()) this.drop(tag);
    await this.client?.close();
    this.client = undefined;
    return { ms: now() - began };
  }

  /** Closes the store and ends its session, so it no longer counts toward the user's sessions. */
  async signOut(): Promise<null> {
    await this.close();
    const tokens = this.tokens;
    this.tokens = undefined;
    if (tokens !== undefined)
      await new ConvexHttpClient(this.url).mutation(
        makeFunctionReference<"mutation">("auth:signOut"),
        { refreshToken: tokens.refresh },
      );
    return null;
  }
}

const rows = (answer: unknown): number =>
  Array.isArray(answer) ? answer.length : rowsOf(record(answer)?.page);

const rowsOf = (page: unknown): number => (Array.isArray(page) ? page.length : 1);

const [application, url, passkey, origin, name] = process.argv.slice(2);
if (
  application === undefined ||
  url === undefined ||
  passkey === undefined ||
  origin === undefined ||
  name === undefined
)
  throw new Error("usage: device.ts <application> <url> <passkey> <origin> <name>");
const plug = await Plug.open(url);
const device = new Device(application, url, new Passkey(passkey, origin), name);

const handle = async (request: Record<string, unknown>): Promise<unknown> => {
  const args = (record(request.args) ?? {}) as Args;
  switch (request.op) {
    case "start":
      return device.start(String(request.path), request.online !== false);
    case "hold":
      return device.hold(String(request.tag), String(request.name), args);
    case "split":
      return device.split(
        String(request.tag),
        String(request.name),
        args,
        Number(request.numItems),
      );
    case "until":
      return device.until(String(request.tag), String(request.needle));
    case "agrees":
      return device.agrees(
        String(request.tag),
        Array.isArray(request.rows) ? request.rows.map(String) : [],
      );
    case "drop":
      return device.drop(String(request.tag));
    case "code":
      return device.code(text(request.after));
    case "release":
      return device.release();
    case "scroll":
      return device.scroll(
        String(request.tag),
        String(request.name),
        args,
        Number(request.numItems),
        Number(request.limit ?? Infinity),
        text(request.from) ?? null,
        Number(request.first ?? 0),
      );
    case "heap":
      return device.heap();
    case "answers":
      return device.answers();
    case "read":
      return device.read(String(request.tag));
    case "mutate":
      return device.mutate(String(request.name), args);
    case "burst":
      return device.burst(
        String(request.name),
        Array.isArray(request.list) ? request.list : [],
        request.beside === true,
      );
    case "type":
      if (typeof request.mark === "string")
        await plug.reached({ mark: request.mark, turns: Number(request.turns) });
      return device.type(
        String(request.tag),
        String(request.name),
        args,
        Number(request.by),
        Number(request.at),
        request.beside === true,
      );
    case "record":
      return device.record(String(request.tag));
    case "recorded":
      return device.recorded(String(request.tag));
    case "idle":
      return device.idle();
    case "rounds":
      return device.rounds();
    case "memory":
      return device.memory();
    case "trace":
      return device.trace();
    case "counters":
      return device.counters();
    case "state":
      return device.state();
    case "unplug":
      return plug.unplug();
    case "replug":
      return plug.replug();
    case "journals":
      return plug.journals;
    case "stall":
      return device.stall(request.stalled === true);
    case "signOut":
      return device.signOut();
    case "close":
      return device.close();
    case "exit":
      await device.close();
      process.exit(0);
  }
  throw new Error(`unknown op ${String(request.op)}`);
};

let queue: Promise<void> = Promise.resolve();
createInterface({ input: process.stdin }).on("line", (line) => {
  const request = record(JSON.parse(line)) ?? {};
  // `hold` answers on its first answer while later requests run: a watch is no queue's turn.
  const run = (): Promise<void> =>
    handle(request).then(
      (answer) => void process.stdout.write(`${JSON.stringify({ id: request.id, answer })}\n`),
      (error: unknown) =>
        void process.stdout.write(
          `${JSON.stringify({ id: request.id, error: error instanceof Error ? `${String(request.op)}: ${error.stack ?? error.message}` : String(error) })}\n`,
        ),
    );
  if (request.parallel === true) void run();
  else queue = queue.then(run);
});
