import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { cpSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import { tmpdir } from "node:os";
import { basename, extname, join, normalize } from "node:path";

import { chromium } from "playwright";

import { ColdList } from "../../../tools/cold.ts";
import { source } from "../../../tools/sources.ts";
import type {} from "./tabs/page";

const TYPES: Record<string, string> = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".json": "application/json",
  ".wasm": "application/wasm",
};
const INDEX = '<!doctype html><meta charset="utf-8"><script type="module" src="/page.js"></script>';
const ROWS = 1_000;
const WATCHES = 50;
/** The cards the `intl` stage formats and collates, and the locale it writes them in. */
const COLLATED = 100;
const LOCALE = "de-DE";
const MIB = 1_048_576;
const PATHS = ["keystroke", "land", "read", "scan", "write"];

/** A CDP message's fields, read without trusting their shape. */
class Fields {
  private readonly value: unknown;

  constructor(value: unknown) {
    this.value = value;
  }

  static decode(value: unknown): Fields | undefined {
    return typeof value === "object" && value !== null ? new Fields(value) : undefined;
  }

  field(name: string): Fields | undefined {
    return Fields.decode(this.read(name));
  }

  number(name: string): number {
    const found = this.read(name);
    return typeof found === "number" ? found : 0;
  }

  string(name: string): string {
    const found = this.read(name);
    return typeof found === "string" ? found : "";
  }

  list(name: string): Fields[] {
    const found = this.read(name);
    return Array.isArray(found) ? found.flatMap((item) => Fields.decode(item) ?? []) : [];
  }

  get raw(): unknown {
    return this.value;
  }

  read(name: string): unknown {
    return Object.getOwnPropertyDescriptor(this.value, name)?.value;
  }
}

/** The browser's DevTools protocol over its own socket, flat sessions addressed by id. */
class Devtools {
  private next = 0;
  private readonly waiting = new Map<number, (answer: Fields) => void>();
  private readonly heard = new Map<string, () => void>();
  private readonly socket: WebSocket;
  /** The trace events the browser collected, as `Tracing.dataCollected` hands them over. */
  readonly traced: Fields[] = [];

  constructor(socket: WebSocket) {
    this.socket = socket;
    socket.addEventListener("message", (event) => {
      const message = Fields.decode(JSON.parse(String(event.data)));
      if (message === undefined) return;
      const method = message.string("method");
      if (method === "Tracing.dataCollected")
        this.traced.push(...(message.field("params")?.list("value") ?? []));
      if (method !== "") {
        const key = `${message.string("sessionId")} ${method}`;
        this.heard.get(key)?.();
        this.heard.delete(key);
      }
      const id = message.number("id");
      this.waiting.get(id)?.(message);
      this.waiting.delete(id);
    });
  }

  /** Settles once `method` next arrives on `session` (the browser's own when empty). */
  event(method: string, session = ""): Promise<void> {
    return new Promise((heard) => this.heard.set(`${session} ${method}`, heard));
  }

  /** Ends the trace once every event it collected has arrived. */
  async end(): Promise<void> {
    const complete = this.event("Tracing.tracingComplete");
    await this.send("Tracing.end");
    await complete;
  }

  static async open(url: string): Promise<Devtools> {
    const socket = new WebSocket(url);
    await new Promise((opened) => socket.addEventListener("open", opened, { once: true }));
    return new Devtools(socket);
  }

  async send(method: string, params: object = {}, sessionId?: string): Promise<Fields> {
    this.next += 1;
    const id = this.next;
    const answered = new Promise<Fields>((answer) => this.waiting.set(id, answer));
    this.socket.send(JSON.stringify({ id, method, params, sessionId }));
    const answer = await answered;
    const error = answer.field("error");
    if (error !== undefined) throw new Error(`${method}: ${error.string("message")}`);
    return answer.field("result") ?? new Fields({});
  }

  /** Evaluates `expression` in `session`'s page, awaiting the promise it answers. */
  async evaluate(session: string, expression: string): Promise<unknown> {
    const answer = await this.send(
      "Runtime.evaluate",
      { expression, awaitPromise: true, returnByValue: true },
      session,
    );
    const thrown = answer.field("exceptionDetails");
    if (thrown !== undefined)
      throw new Error(
        `${expression.slice(0, 60)}: ${thrown.field("exception")?.string("description") ?? thrown.string("text")}`,
      );
    return answer.field("result")?.read("value");
  }

  close(): void {
    this.socket.close();
  }
}

/** One realm's heap as V8 reports it, and the WebAssembly memories it holds. */
interface Realm {
  readonly used: number;
  readonly total: number;
  readonly backing: number;
  readonly memories: number[];
  /** The cold modules instantiated: one once a cold function has run (docs/spec/runtime/code.yaml, Cold). */
  readonly cold: number;
}

/** What one stage of the floor charged. */
interface Stage {
  readonly name: string;
  readonly footprint: number;
  readonly peak: number;
  readonly categories: Map<string, number>;
  readonly page: Realm | undefined;
  /** The worker holding the store's memory, or the first worker when none does. */
  readonly worker: Realm | undefined;
  /** Every page's and worker's heap, in the order the browser lists their targets. */
  readonly realms: string;
  readonly renderers: number[];
  /** Each renderer's own footprint, in the order of `renderers`. */
  readonly each: number[];
  /** Each renderer's dirty memory by category, a MiB or more, in the order of `renderers`. */
  readonly kinds: string[];
  /** How many targets of each type the browser held: pages, workers, shared workers. */
  readonly targets: string;
}

/** The headless shell, launched here and driven over its own DevTools socket. */
class Chromium {
  readonly devtools: Devtools;
  private readonly browser: ChildProcess;
  private readonly profile: string;
  private blank: string | undefined;

  // Plain fields, not parameter properties: Node runs this file with its type stripping.
  constructor(devtools: Devtools, browser: ChildProcess, profile: string, blank?: string) {
    this.devtools = devtools;
    this.browser = browser;
    this.profile = profile;
    this.blank = blank;
  }

  static async open(flags: string[]): Promise<Chromium> {
    const profile = mkdtempSync(join(tmpdir(), "floor-profile-"));
    // The headless shell, as Playwright's headless launch runs it: one renderer a site, none of
    // the full browser's own pages.
    const shell = chromium
      .executablePath()
      .replace(
        /chromium-(\d+)\/.*$/,
        "chromium_headless_shell-$1/chrome-headless-shell-mac-arm64/chrome-headless-shell",
      );
    const browser = spawn(
      shell,
      [
        "--remote-debugging-port=0",
        `--user-data-dir=${profile}`,
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-extensions",
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-sync",
        ...flags,
        "about:blank",
      ],
      { stdio: ["ignore", "pipe", "pipe"] },
    );
    const ended = () => {
      browser.kill();
      process.exit(1);
    };
    process.once("SIGINT", ended);
    process.once("SIGTERM", ended);
    const endpoint = await new Promise<string>((listening, failed) => {
      let text = "";
      // A `--js-flags` trace writes to both streams from every renderer: once the endpoint is
      // heard they pass through, so neither pipe fills and stalls the renderer writing to it.
      const heard = (chunk: Buffer) => {
        text += String(chunk);
        const found = /DevTools listening on (ws:\/\/\S+)/.exec(text);
        if (found?.[1] === undefined) return;
        browser.stderr?.off("data", heard);
        browser.stderr?.pipe(process.stderr);
        listening(found[1]);
      };
      browser.stdout?.pipe(process.stdout);
      browser.stderr?.on("data", heard);
      browser.once("exit", () => failed(new Error(`the browser exited: ${text.slice(-400)}`)));
    });
    const devtools = await Devtools.open(endpoint);
    const blank = (await devtools.send("Target.getTargets"))
      .list("targetInfos")
      .find((info) => info.string("type") === "page");
    return new Chromium(devtools, browser, profile, blank?.string("targetId"));
  }

  /**
   * A tab of `origin` once its page has set `tab`, by its session: the browser's first blank page,
   * then new ones. A watch's answers go to the function `heard` holds under its id.
   */
  async tab(origin: string): Promise<string> {
    const devtools = this.devtools;
    const targetId =
      this.blank ??
      (await devtools.send("Target.createTarget", { url: "about:blank" })).string("targetId");
    this.blank = undefined;
    const attached = await devtools.send("Target.attachToTarget", { targetId, flatten: true });
    const session = attached.string("sessionId");
    await devtools.send("Page.enable", {}, session);
    await devtools.send("Emulation.setFocusEmulationEnabled", { enabled: true }, session);
    // As Playwright does: a dedicated worker the page starts with no session attached to it
    // never ran its open in this browser.
    await devtools.send(
      "Target.setAutoAttach",
      { autoAttach: true, waitForDebuggerOnStart: false, flatten: true },
      session,
    );
    const loaded = devtools.event("Page.loadEventFired", session);
    await devtools.send("Page.navigate", { url: origin }, session);
    await loaded;
    if ((await devtools.evaluate(session, "globalThis.tab !== undefined")) !== true)
      throw new Error("the page loaded without its tab");
    await devtools.evaluate(
      session,
      `{
        const heard = async () => {};
        globalThis.heard = new Map();
        Object.assign(globalThis, {
          tabState: heard,
          tabConvex: heard,
          tabAnswered: async (watch, value) => globalThis.heard.get(watch)?.(value),
          tabRefused: heard,
          tabShared: heard,
        });
        undefined;
      }`,
    );
    return session;
  }

  async close(): Promise<void> {
    this.devtools.close();
    const exited = new Promise((done) => this.browser.once("exit", done));
    this.browser.kill();
    await exited;
    rmSync(this.profile, { recursive: true, force: true });
  }
}

/** A build of the tabs page served on its own origin, so each build holds its own store. */
class Site {
  readonly built: string;
  private readonly shell: boolean;
  private server: Server | undefined;

  constructor(built: string, shell: boolean) {
    this.built = built;
    this.shell = shell;
  }

  get name(): string {
    return basename(normalize(this.built));
  }

  /** The packaged modules as the build serves them. */
  get wasm(): string[] {
    const listed = execFileSync("find", [this.built, "-name", "*.wasm", "-o", "-name", "*.dat"], {
      encoding: "utf8",
    });
    return listed
      .split("\n")
      .filter((file) => file !== "")
      .sort((a, b) => (a.includes("icu") ? 1 : 0) - (b.includes("icu") ? 1 : 0))
      .map((file) => file.slice(normalize(this.built).length));
  }

  async open(): Promise<string> {
    const root = normalize(this.built);
    const server = createServer((request, response) => {
      const path = (request.url ?? "/").split("?")[0] ?? "/";
      response.setHeader("Cross-Origin-Embedder-Policy", "require-corp");
      response.setHeader("Cross-Origin-Opener-Policy", "same-origin");
      response.setHeader("Cross-Origin-Resource-Policy", "same-origin");
      if (!this.shell && path.endsWith("/convex-embedded-sw.js")) {
        response.statusCode = 404;
        response.end();
        return;
      }
      if (path === "/") {
        response.setHeader("Content-Type", "text/html");
        response.end(INDEX);
        return;
      }
      const file = normalize(join(root, path));
      if (!file.startsWith(root)) {
        response.statusCode = 404;
        response.end();
        return;
      }
      readFile(file).then(
        (body) => {
          response.setHeader("Content-Type", TYPES[extname(file)] ?? "application/octet-stream");
          response.end(body);
        },
        () => {
          response.statusCode = 404;
          response.end();
        },
      );
    });
    this.server = server;
    await new Promise<void>((listening) => server.listen(0, "127.0.0.1", listening));
    const address = server.address();
    if (typeof address !== "object" || address === null) throw new Error("no port");
    return `http://127.0.0.1:${address.port}/`;
  }

  close(): void {
    this.server?.close();
  }
}

/**
 * `node bench/floor.ts <built> [--js-flags=...] [compile[:how[:which]]] [shell] [tabs=N] [infra] [cold]`:
 * what a Chromium tab of the bench application is charged for its store, stage by stage, as
 * `bench/tabs/page.ts` holds it from the production build `bench/tabs.config.ts` writes into
 * `<built>`: the page loaded, the client opened with no deployment (the worker started, the module
 * compiled and instantiated, the store opened, the pack installed), a first query, 1,000 rows
 * written, 50 watches answering, a first and a second `Intl` call (`cards:collated`, which reads
 * the ICU module from its placed file once), and one watch of a 1,000-row page held (`answer`,
 * the page's copy of it). Each stage reads every renderer process's `phys_footprint` and its
 * dirty memory by category (`/usr/bin/footprint`), and, through the DevTools protocol, the page's
 * and every worker's V8 heap, their ArrayBuffer backing stores and every `WebAssembly.Memory` the
 * store's worker holds. `infra` adds a memory-infra dump by allocator after each stage's
 * footprint, which biases every later stage: its trace maps tracing's 4 MiB shared memory buffer
 * into every process, which each later footprint carries once written, and the dump's own
 * allocations leave allocator slack behind (about +7 MiB a renderer from the first query on). The
 * browser is launched here and driven over its own DevTools socket with no domain enabled but
 * `Page` on each tab, so no network agent keeps the response bodies it fetched. `compile` loads only the page, then compiles the packaged
 * modules and instantiates neither, as the client's owner page does before its worker starts:
 * what the compiled modules alone charge: `how` streams each (the default, as the client does),
 * compiles its fetched bytes (`bytes`), or only downloads it, held (`fetch`) or dropped as read
 * (`drain`, `byob` through one 64 KiB buffer); `which` keeps the modules whose name holds it.
 * `tabs=N` loads N tabs of one origin and opens their
 * clients one after another, a stage each, so the first holds storage and the others follow. The
 * app shell's service worker, which precaches every file of the build once the store has opened,
 * is answered 404 unless `shell` lets it run. Each stage counts the cold modules the worker has
 * instantiated; `cold` adds a last stage, after the store worker loads its cold module as its first
 * cold call does, timing that load. Reported, never gated.
 */
class Floor {
  private devtools: Devtools | undefined;
  private readonly stages: Stage[] = [];
  private readonly site: Site;
  private readonly flags: string[];
  private readonly compile: string | undefined;
  private readonly tabs: number;
  private readonly infra: boolean;
  private readonly cold: boolean;

  // Plain fields, not parameter properties: Node runs this file with its type stripping, which
  // erases types but transforms nothing.
  constructor(
    site: Site,
    flags: string[],
    compile: string | undefined,
    tabs: number,
    infra: boolean,
    cold: boolean,
  ) {
    this.site = site;
    this.flags = flags;
    this.compile = compile;
    this.tabs = tabs;
    this.infra = infra;
    this.cold = cold;
  }

  async run(): Promise<Stage[]> {
    const origin = await this.site.open();
    const browser = await Chromium.open(this.flags);
    try {
      const devtools = browser.devtools;
      this.devtools = devtools;
      const sessions: string[] = [];
      for (let at = 0; at < Math.max(1, this.tabs); at += 1)
        sessions.push(await browser.tab(origin));
      const [first] = sessions;
      if (first === undefined) throw new Error("no tab");
      const evaluate = (expression: string) => devtools.evaluate(first, expression);
      await this.mark("page");
      if (this.compile !== undefined) {
        const [how, which = ""] = this.compile.split(":");
        const names = this.site.wasm.filter((name) => which === "" || name.includes(which));
        await evaluate(`(async () => {
          const held = [];
          for (const name of ${JSON.stringify(names)}) {
            if (${JSON.stringify(how)} === "drain") {
              const reader = (await fetch(name, { cache: "no-store" })).body.getReader();
              while (!(await reader.read()).done);
            } else if (${JSON.stringify(how)} === "byob") {
              const reader = (await fetch(name, { cache: "no-store" })).body.getReader({ mode: "byob" });
              let buffer = new ArrayBuffer(65536);
              for (let read = await reader.read(new Uint8Array(buffer)); !read.done; read = await reader.read(new Uint8Array(buffer)))
                buffer = read.value.buffer;
            } else if (${JSON.stringify(how)} === "fetch") held.push(await (await fetch(name)).arrayBuffer());
            else if (${JSON.stringify(how)} === "bytes")
              held.push(await WebAssembly.compile(await (await fetch(name)).arrayBuffer()));
            else held.push(await WebAssembly.compileStreaming(fetch(name)));
          }
          globalThis.held = held;
        })()`);
        await this.mark("compiled");
        return this.stages;
      }
      for (const [at, session] of sessions.entries()) {
        await devtools.evaluate(session, "tab.open(null)");
        await this.mark(at === 0 ? "open" : `open${at + 1}`);
      }
      if (sessions.length > 1) return this.stages;
      await evaluate(`tab.query("cards:page", ${JSON.stringify(JSON.stringify({ limit: 10 }))})`);
      await this.mark("query");
      await evaluate(`(async () => {
        for (let n = 0; n < ${ROWS}; n += 1)
          await tab.mutation("cards:seed", JSON.stringify({ n }));
      })()`);
      await this.mark("rows");
      await evaluate(`(async () => {
        const waiting = new Map();
        const answered = [];
        globalThis.tabAnswered = async (watch) => {
          waiting.get(watch)?.();
          waiting.delete(watch);
        };
        for (let at = 0; at < ${WATCHES}; at += 1) {
          answered.push(new Promise((done) => waiting.set(at, done)));
          tab.watch(at, "cards:one", JSON.stringify({ n: at * 7 }));
        }
        await Promise.all(answered);
      })()`);
      await this.mark("watches");
      const intl = await evaluate(`(async () => {
        const args = ${JSON.stringify(JSON.stringify({ limit: COLLATED, locale: LOCALE }))};
        const started = performance.now();
        const first = await tab.query("cards:collated", args);
        const between = performance.now();
        const second = await tab.query("cards:collated", args);
        const ended = performance.now();
        return { first: between - started, second: ended - between, written: first.length, same: JSON.stringify(first) === JSON.stringify(second), sample: first.slice(0, 3) };
      })()`);
      console.log(`floor intl ${JSON.stringify(intl)}`);
      await this.mark("intl");
      const answer = await evaluate(`(async () => {
        const answered = new Promise((done) => {
          globalThis.tabAnswered = async (watch, value) => {
            if (watch !== ${WATCHES}) return;
            globalThis.held = value;
            done(value);
          };
        });
        tab.watch(${WATCHES}, "cards:page", JSON.stringify({ limit: ${ROWS} }));
        const value = await answered;
        return { rows: value.length, json: JSON.stringify(value).length };
      })()`);
      console.log(`floor answer ${JSON.stringify(answer)}`);
      await this.mark("answer");
      if (this.cold) {
        console.log(`cold: the first cold call's load took ${await this.load()} ms`);
        await this.mark("cold");
      }
      return this.stages;
    } finally {
      await browser.close();
      this.site.close();
    }
  }

  /**
   * What the store worker's first cold call does (docs/spec/runtime/code.yaml, Cold), timed: the
   * cold module read whole from its placed file, compiled and instantiated over the engine. A
   * second instance, when a cold call already loaded one, fills the same slots with the same code.
   */
  private async load(): Promise<string> {
    const devtools = this.devtools;
    if (devtools === undefined) throw new Error("no devtools");
    const targets = (await devtools.send("Target.getTargets")).list("targetInfos");
    const worker = targets.find((info) => info.string("type") === "worker");
    const attached = await devtools.send("Target.attachToTarget", {
      targetId: worker?.string("targetId"),
      flatten: true,
    });
    const session = attached.string("sessionId");
    try {
      const objects = async (prototype: string): Promise<string> => {
        const found = await devtools.send(
          "Runtime.evaluate",
          { expression: `${prototype}.prototype` },
          session,
        );
        const queried = await devtools.send(
          "Runtime.queryObjects",
          { prototypeObjectId: found.field("result")?.string("objectId") },
          session,
        );
        return queried.field("objects")?.string("objectId") ?? "";
      };
      await devtools.send(
        "Runtime.callFunctionOn",
        {
          objectId: await objects("WebAssembly.Module"),
          functionDeclaration: `function () {
            const [section] = this.flatMap((each) => WebAssembly.Module.customSections(each, "convex-embedded.cold"));
            globalThis.floorCold = [...new Uint8Array(section, 0, 32)].map((byte) => byte.toString(16).padStart(2, "0")).join("") + ".sec";
          }`,
        },
        session,
      );
      const took = await devtools.send(
        "Runtime.callFunctionOn",
        {
          objectId: await objects("WebAssembly.Instance"),
          functionDeclaration: `async function () {
            const engine = this.find((each) => typeof each.exports.core_open === "function");
            const root = await navigator.storage.getDirectory();
            const sync = await (await root.getFileHandle(globalThis.floorCold)).createSyncAccessHandle({ mode: "read-only" });
            const start = performance.now();
            const bytes = new Uint8Array(sync.getSize());
            sync.read(bytes, { at: 0 });
            new WebAssembly.Instance(new WebAssembly.Module(bytes), { primary: engine.exports });
            const took = performance.now() - start;
            sync.close();
            return took;
          }`,
          awaitPromise: true,
          returnByValue: true,
        },
        session,
      );
      return Number(took.field("result")?.read("value")).toFixed(1);
    } finally {
      await devtools.send("Target.detachFromTarget", { sessionId: session });
    }
  }

  private async mark(name: string): Promise<void> {
    const devtools = this.devtools;
    if (devtools === undefined) throw new Error("no devtools");
    // Every realm collected first, so a stage holds what is live and its allocators' free pages,
    // never the garbage its last turn left.
    const targets = (await devtools.send("Target.getTargets")).list("targetInfos");
    for (const target of targets) {
      if (target.string("type") !== "page" && target.string("type") !== "worker") continue;
      const attached = await devtools.send("Target.attachToTarget", {
        targetId: target.string("targetId"),
        flatten: true,
      });
      const session = attached.string("sessionId");
      await devtools.send("HeapProfiler.collectGarbage", {}, session);
      await devtools.send("Target.detachFromTarget", { sessionId: session });
    }
    const processes = (await devtools.send("SystemInfo.getProcessInfo")).list("processInfo");
    const renderers = processes.filter((info) => info.string("type") === "renderer");
    let footprint = 0;
    let peak = 0;
    const each: number[] = [];
    const kinds: string[] = [];
    const categories = new Map<string, number>();
    const json = join(tmpdir(), `floor-${process.pid}.json`);
    for (const renderer of renderers) {
      const pid = String(renderer.number("id"));
      const text = execFileSync("/usr/bin/footprint", ["-f", "bytes", "-j", json, pid], {
        encoding: "utf8",
      });
      footprint += Floor.bytes(text, "phys_footprint:");
      each.push(Floor.bytes(text, "phys_footprint:"));
      peak += Floor.bytes(text, "phys_footprint_peak:");
      const summary = Fields.decode(JSON.parse(readFileSync(json, "utf8")))?.field("summary");
      const own: [string, number][] = [];
      for (const [category, value] of Object.entries(summary?.raw ?? {})) {
        const entry = Fields.decode(value);
        if (entry === undefined || category === "total") continue;
        const dirty = entry.number("dirty") + entry.number("swapped");
        categories.set(category, (categories.get(category) ?? 0) + dirty);
        if (dirty >= MIB) own.push([category, dirty]);
      }
      kinds.push(
        own
          .sort((a, b) => b[1] - a[1])
          .map(([category, dirty]) => `${category} ${(dirty / MIB).toFixed(2)}`)
          .join(", "),
      );
    }
    rmSync(json, { force: true });
    const realm = async (target: Fields): Promise<Realm> => {
      const attached = await devtools.send("Target.attachToTarget", {
        targetId: target.string("targetId"),
        flatten: true,
      });
      const session = attached.string("sessionId");
      try {
        await devtools.send("HeapProfiler.collectGarbage", {}, session);
        const heap = await devtools.send("Runtime.getHeapUsage", {}, session);
        const prototype = await devtools.send(
          "Runtime.evaluate",
          { expression: "WebAssembly.Memory.prototype" },
          session,
        );
        const prototypeObjectId = prototype.field("result")?.string("objectId");
        const found = await devtools.send("Runtime.queryObjects", { prototypeObjectId }, session);
        const lengths = await devtools.send(
          "Runtime.callFunctionOn",
          {
            objectId: found.field("objects")?.string("objectId"),
            functionDeclaration: "function () { return this.map((m) => m.buffer.byteLength); }",
            returnByValue: true,
          },
          session,
        );
        const value = lengths.field("result")?.field("value")?.raw;
        const module = await devtools.send(
          "Runtime.evaluate",
          { expression: "WebAssembly.Module.prototype" },
          session,
        );
        const modules = await devtools.send(
          "Runtime.queryObjects",
          { prototypeObjectId: module.field("result")?.string("objectId") },
          session,
        );
        // The cold module alone imports the engine's exports, from `primary`; an instance keeps its
        // module alive.
        const cold = await devtools.send(
          "Runtime.callFunctionOn",
          {
            objectId: modules.field("objects")?.string("objectId"),
            functionDeclaration:
              'function () { return this.filter((each) => WebAssembly.Module.imports(each).some(({ module }) => module === "primary")).length; }',
            returnByValue: true,
          },
          session,
        );
        return {
          used: heap.number("usedSize"),
          total: heap.number("totalSize"),
          backing: heap.number("backingStorageSize"),
          memories: Array.isArray(value)
            ? value.filter((item): item is number => typeof item === "number")
            : [],
          cold: cold.field("result")?.number("value") ?? 0,
        };
      } finally {
        await devtools.send("Target.detachFromTarget", { sessionId: session });
      }
    };
    if (this.infra) {
      await devtools.send("Tracing.start", {
        transferMode: "ReportEvents",
        traceConfig: {
          includedCategories: ["disabled-by-default-memory-infra"],
          excludedCategories: ["*"],
          memoryDumpConfig: { triggers: [] },
        },
      });
      await devtools.send("Tracing.requestMemoryDump", {
        deterministic: true,
        levelOfDetail: "detailed",
      });
      await devtools.end();
    }
    const realms: [string, Realm][] = [];
    for (const target of targets) {
      const type = target.string("type");
      if (type === "page" || type === "worker") realms.push([type, await realm(target)]);
    }
    const workers = realms.filter(([type]) => type === "worker").map(([, found]) => found);
    const mib = (bytes: number) => (bytes / MIB).toFixed(2);
    const stage = {
      name,
      realms: realms
        .map(
          ([type, found]) =>
            `${type} ${mib(found.used)}/${mib(found.total)} backing ${mib(found.backing)}`,
        )
        .join(", "),
      renderers: renderers.map((renderer) => renderer.number("id")),
      each,
      kinds,
      targets: [...Map.groupBy(targets, (info) => info.string("type")).entries()]
        .map(([type, found]) => `${type} ${found.length}`)
        .join(", "),
      footprint,
      peak,
      categories,
      page: realms.find(([type]) => type === "page")?.[1],
      worker: workers.find((found) => found.memories.length > 0) ?? workers[0],
    };
    this.stages.push(stage);
    console.log(Floor.line(stage, this.stages.at(-2)));
    if (this.infra) console.log(Floor.allocators(stage, devtools.traced.splice(0)));
  }

  /**
   * A stage's renderer memory by allocator, as the last memory-infra dump of its trace attributes it
   * (`partition_alloc/partitions/*`, `malloc`, `v8/*`, `blink_gc`, ...): every dump at most four
   * levels deep holding a quarter MiB or more.
   */
  private static allocators(stage: Stage, traced: Fields[]): string {
    const last = new Map<number, unknown>();
    for (const event of traced) {
      const pid = event.number("pid");
      const allocators = event.field("args")?.field("dumps")?.field("allocators")?.raw;
      if (event.string("ph") === "v" && stage.renderers.includes(pid) && allocators !== undefined)
        last.set(pid, allocators);
    }
    const sizes = new Map<string, number>();
    const each: string[] = [];
    for (const [pid, allocators] of last) {
      const own: string[] = [];
      for (const [name, dump] of Object.entries(allocators ?? {})) {
        if (name.split("/").length > 4) continue;
        const size = Fields.decode(dump)?.field("attrs")?.field("size")?.string("value");
        if (size === undefined || size === "") continue;
        const bytes = Number.parseInt(size, 16);
        sizes.set(name, (sizes.get(name) ?? 0) + bytes);
        if (name.split("/").length <= 3 && bytes >= MIB / 4)
          own.push(`${name} ${(bytes / MIB).toFixed(2)}`);
      }
      if (last.size > 1) each.push(`  renderer ${pid}: ${own.sort().join(", ")}`);
    }
    return [
      ...each,
      ...[...sizes]
        .filter(([, bytes]) => bytes >= MIB / 4)
        .sort((a, b) => (a[0] < b[0] ? -1 : 1))
        .map(([name, bytes]) => `    ${name} ${(bytes / MIB).toFixed(2)}`),
    ].join("\n");
  }

  private static bytes(text: string, name: string): number {
    for (const line of text.split("\n")) {
      const rest = line.trim();
      if (rest.startsWith(name)) return Number.parseInt(rest.slice(name.length).trim(), 10) || 0;
    }
    return 0;
  }

  private static line(stage: Stage, before: Stage | undefined): string {
    const mib = (bytes: number) => (bytes / MIB).toFixed(2);
    const realm = (label: string, realm: Realm | undefined) =>
      realm === undefined
        ? ""
        : `  ${label} heap ${mib(realm.used)}/${mib(realm.total)} backing ${mib(realm.backing)} wasm [${realm.memories.map(mib).join(", ")}] cold ${realm.cold}`;
    const moved = [...stage.categories]
      .map(([category, bytes]): [string, number] => [
        category,
        bytes - (before?.categories.get(category) ?? 0),
      ])
      .filter(([, delta]) => Math.abs(delta) >= MIB / 20)
      .sort((a, b) => b[1] - a[1])
      .map(([category, delta]) => `${category} ${delta > 0 ? "+" : ""}${mib(delta)}`)
      .join(", ");
    const total = [...stage.categories]
      .filter(([, bytes]) => bytes >= MIB / 4)
      .sort((a, b) => b[1] - a[1])
      .map(([category, bytes]) => `${category} ${mib(bytes)}`)
      .join(", ");
    return [
      `floor ${stage.name.padEnd(9)} renderer footprint ${mib(stage.footprint)} MiB (+${mib(stage.footprint - (before?.footprint ?? 0))}) peak ${mib(stage.peak)}${realm("page", stage.page)}${realm("worker", stage.worker)}`,
      `  renderers [${stage.each.map(mib).join(", ")}] targets ${stage.targets}`,
      `  realms: ${stage.realms}`,
      ...(stage.kinds.length > 1
        ? stage.kinds.map((kind, at) => `  renderer ${stage.renderers[at]}: ${kind}`)
        : []),
      `  moved: ${moved}`,
      `  held: ${total}`,
    ].join("\n");
  }
}

/**
 * The in-page work of one round: keystrokes into a note a watch holds (each the call until the
 * watch answers the new text), page landings (a watch of a page of cards until its first answer,
 * each with its own limit so no held answer serves it), reads of 100 cards and of all 1,000, and
 * rows written.
 */
const ROUND = `(async (keystrokes, lands, reads, scans, writes) => {
  const times = { keystroke: [], land: [], read: [], scan: [], write: [] };
  const state = globalThis.speed;
  for (let at = 0; at < keystrokes; at += 1) {
    state.text += "a";
    const want = state.text.length;
    const start = performance.now();
    const answered = new Promise((done) =>
      heard.set(0, (value) => { if (typeof value === "string" && value.length === want) done(); }));
    await tab.mutation("notes:type", JSON.stringify({ id: state.note, text: "a" }));
    await answered;
    times.keystroke.push(performance.now() - start);
  }
  for (let at = 0; at < lands; at += 1) {
    state.watch += 1;
    const watch = state.watch;
    const start = performance.now();
    await new Promise((done) => {
      heard.set(watch, () => { heard.delete(watch); done(); });
      tab.watch(watch, "cards:page", JSON.stringify({ limit: 20 + (watch % 200) }));
    });
    times.land.push(performance.now() - start);
    tab.unwatch(watch);
  }
  for (let at = 0; at < reads; at += 1) {
    const start = performance.now();
    await tab.query("cards:page", JSON.stringify({ limit: 100 }));
    times.read.push(performance.now() - start);
  }
  for (let at = 0; at < scans; at += 1) {
    const start = performance.now();
    await tab.query("cards:page", JSON.stringify({ limit: ${ROWS} }));
    times.scan.push(performance.now() - start);
  }
  for (let at = 0; at < writes; at += 1) {
    state.n += 1;
    const start = performance.now();
    await tab.mutation("cards:seed", JSON.stringify({ n: state.n }));
    times.write.push(performance.now() - start);
  }
  return times;
})`;

/**
 * `node bench/floor.ts speed <rounds> <built>... [--js-flags=...]`: the hot paths' wall time in an
 * interleaved A/B of several builds of the tabs page in one Chromium, each served on its own
 * origin and so holding its own store. First each store's creation and then its reopen (the
 * worker started, the module compiled and instantiated, the store opened, the pack installed),
 * each in a fresh tab; then, on one tab per build holding 1,000 rows and a watched note, a warm-up
 * round and `rounds` rounds of 50 keystrokes, 10 page landings, 20 reads of 100 cards, 5 of all
 * 1,000 and 20 writes, the builds' order rotated each round. Each path's median over the rounds of
 * each round's median, its spread, and its ratio to the first build. Run it under
 * `lockf /tmp/heavy.lock`: wall time is its number.
 */
class Speed {
  private readonly sites: Site[];
  private readonly rounds: number;
  private readonly flags: string[];
  private readonly times = new Map<string, Map<string, number[]>>();

  constructor(sites: Site[], rounds: number, flags: string[]) {
    this.sites = sites;
    this.rounds = rounds;
    this.flags = flags;
  }

  async run(): Promise<void> {
    const origins = await Promise.all(this.sites.map((site) => site.open()));
    const browser = await Chromium.open(this.flags);
    const devtools = browser.devtools;
    try {
      for (let round = 0; round <= this.rounds; round += 1) {
        for (const at of this.order(round)) {
          const session = await browser.tab(origins[at] ?? "");
          const took = await devtools.evaluate(
            session,
            `(async () => {
              const start = performance.now();
              await tab.open(null);
              const took = performance.now() - start;
              await tab.close();
              return took;
            })()`,
          );
          const target = (await devtools.send("Target.getTargetInfo", {}, session))
            .field("targetInfo")
            ?.string("targetId");
          await devtools.send("Target.closeTarget", { targetId: target });
          this.record(at, round === 0 ? "create" : "reopen", Number(took));
        }
      }
      const sessions: string[] = [];
      for (const origin of origins) {
        const session = await browser.tab(origin);
        await devtools.evaluate(
          session,
          `(async () => {
            await tab.open(null);
            for (let n = 0; n < ${ROWS}; n += 1) await tab.mutation("cards:seed", JSON.stringify({ n }));
            const note = await tab.mutation("notes:create", "{}");
            globalThis.speed = { note, text: "", watch: 0, n: ${ROWS} };
            await new Promise((done) => {
              heard.set(0, () => done());
              tab.watch(0, "notes:text", JSON.stringify({ id: note }));
            });
          })()`,
        );
        sessions.push(session);
      }
      // Round -1 is unrecorded: V8 tiers the module's hot functions up as they first run.
      for (let round = -1; round < this.rounds; round += 1) {
        for (const at of this.order(round + 1)) {
          const times = Fields.decode(
            await devtools.evaluate(sessions[at] ?? "", `${ROUND}(50, 10, 20, 5, 20)`),
          );
          if (round < 0) continue;
          for (const path of PATHS) {
            const found = times?.read(path);
            const values = Array.isArray(found)
              ? found.filter((value): value is number => typeof value === "number")
              : [];
            this.record(at, path, Speed.median(values));
          }
        }
        if (round >= 0) console.log(`round ${round + 1}/${this.rounds}`);
      }
      this.report();
    } finally {
      await browser.close();
      for (const site of this.sites) site.close();
    }
  }

  private order(round: number): number[] {
    const count = this.sites.length;
    return Array.from({ length: count }, (_, at) => (at + round) % count);
  }

  private record(at: number, path: string, value: number): void {
    const name = this.sites[at]?.name ?? String(at);
    const paths = this.times.get(name) ?? new Map<string, number[]>();
    this.times.set(name, paths);
    paths.set(path, [...(paths.get(path) ?? []), value]);
  }

  private report(): void {
    const base = this.sites[0]?.name ?? "";
    console.log(
      `speed: ${this.rounds} rounds; per path the median over rounds of each round's median (ms), [min, max], ratio to ${base}`,
    );
    for (const site of this.sites) {
      const cells = ["create", "reopen", ...PATHS].map((path) => {
        const values = this.times.get(site.name)?.get(path) ?? [];
        const median = Speed.median(values);
        const reference = Speed.median(this.times.get(base)?.get(path) ?? []);
        return `${path} ${median.toFixed(3)} [${Math.min(...values).toFixed(3)}, ${Math.max(...values).toFixed(3)}] x${(median / reference).toFixed(3)}`;
      });
      console.log(`${site.name.padEnd(6)} ${cells.join("  ")}`);
    }
    const raw = [...this.times].map(([name, paths]) => [name, Object.fromEntries(paths)]);
    console.log(JSON.stringify(Object.fromEntries(raw)));
  }

  private static median(values: number[]): number {
    const sorted = [...values].sort((a, b) => a - b);
    const middle = Math.floor(sorted.length / 2);
    if (sorted.length === 0) return Number.NaN;
    if (sorted.length % 2 === 1) return sorted[middle] ?? Number.NaN;
    return ((sorted[middle - 1] ?? 0) + (sorted[middle] ?? 0)) / 2;
  }
}

/**
 * `node bench/floor.ts train <built> <trained> [online=<url>]`: which of the browser module's
 * functions an application's sessions reach, written to `tools/cold.txt` as the functions none
 * reached, which `tools/build.ts wasm` moves to the cold module (docs/spec/runtime/code.yaml,
 * Cold). `<trained>` is what `tools/build.ts wasm --train` wrote: the engine instrumented to record
 * each function's first run, the module as it was before, and an empty cold module; the first and
 * the last replace the engine and the cold module of a copy of `<built>`, a build of the tabs page.
 * The sessions, each on its own tab and store worker, whose record is read from the worker before
 * its tab closes: a store created, a first query, 1,000 rows written, 50 watches answered, a round
 * of keystrokes into a watched note, page landings, reads, scans and writes, and `Intl`; the store
 * reopened, a query, a shorter round and `Intl`; with `online`, a store opened against that
 * deployment, which holds the bench application, a query and a short round.
 */
class Train {
  private readonly site: Site;
  private readonly trained: string;
  private readonly online: string | undefined;
  private readonly ran = new Set<string>();
  private readonly all = new Set<string>();

  // Plain fields, not parameter properties: Node runs this file with its type stripping.
  constructor(site: Site, trained: string, online: string | undefined) {
    this.site = site;
    this.trained = trained;
    this.online = online;
  }

  /** A copy of `built` serving the instrumented engine and its empty cold module. */
  static swap(built: string, trained: string): string {
    const copy = mkdtempSync(join(tmpdir(), "floor-train-"));
    cpSync(built, copy, { recursive: true });
    const assets = join(copy, "assets");
    const swapped = { index: 0, cold: 0 };
    for (const name of readdirSync(assets)) {
      for (const module of ["index", "cold"] as const) {
        if (!name.startsWith(`${module}-`) || !name.endsWith(".wasm")) continue;
        cpSync(join(trained, `${module}.wasm`), join(assets, name));
        swapped[module] += 1;
      }
    }
    if (swapped.index !== 1 || swapped.cold !== 1)
      throw new Error(`${built} serves ${swapped.index} engines and ${swapped.cold} cold modules`);
    return copy;
  }

  async run(): Promise<void> {
    const origin = await this.site.open();
    const browser = await Chromium.open([]);
    const devtools = browser.devtools;
    const limit = (n: number) => JSON.stringify(JSON.stringify({ limit: n }));
    try {
      const created = await browser.tab(origin);
      await devtools.evaluate(created, "tab.open(null)");
      await devtools.evaluate(created, `tab.query("cards:page", ${limit(10)})`);
      await devtools.evaluate(
        created,
        `(async () => {
          for (let n = 0; n < ${ROWS}; n += 1) await tab.mutation("cards:seed", JSON.stringify({ n }));
          await Promise.all(Array.from({ length: ${WATCHES} }, (_, at) => new Promise((done) => {
            heard.set(1000 + at, () => { heard.delete(1000 + at); done(); });
            tab.watch(1000 + at, "cards:one", JSON.stringify({ n: at * 7 }));
          })));
        })()`,
      );
      await this.session(browser, created, ROWS, "(50, 10, 20, 5, 20)");
      const reopened = await browser.tab(origin);
      await devtools.evaluate(reopened, "tab.open(null)");
      await devtools.evaluate(reopened, `tab.query("cards:page", ${limit(100)})`);
      await this.session(browser, reopened, ROWS + 20, "(10, 3, 3, 1, 3)");
      if (this.online !== undefined) {
        // Its own origin, so its own store.
        const online = await browser.tab(origin.replace("127.0.0.1", "localhost"));
        await devtools.evaluate(online, `tab.open(${JSON.stringify(this.online)})`);
        await devtools.evaluate(online, `tab.query("cards:page", ${limit(10)})`);
        await this.session(browser, online, 0, "(10, 3, 3, 1, 3)");
      }
    } finally {
      await browser.close();
      this.site.close();
    }
    const ran = new Set([...this.ran].map((name) => ColdList.key(name)));
    const cold = new Set(
      [...this.all].map((name) => ColdList.key(name)).filter((key) => !ran.has(key)),
    );
    writeFileSync(new URL("../../../tools/cold.txt", import.meta.url), new ColdList(cold).encode());
    console.log(
      `train: ${this.ran.size} of ${this.all.size} functions ran; tools/cold.txt names ${cold.size}`,
    );
  }

  /**
   * A note watched and a round on the tab at `session`, whose store holds `rows` cards, then
   * `Intl` and the floor's collated query and page watch; then the functions its worker ran are
   * recorded and the tab closed.
   */
  private async session(
    browser: Chromium,
    session: string,
    rows: number,
    round: string,
  ): Promise<void> {
    const devtools = browser.devtools;
    await devtools.evaluate(
      session,
      `(async () => {
        const note = await tab.mutation("notes:create", "{}");
        globalThis.speed = { note, text: "", watch: 0, n: ${rows} };
        await new Promise((done) => {
          heard.set(0, () => done());
          tab.watch(0, "notes:text", JSON.stringify({ id: note }));
        });
      })()`,
    );
    await devtools.evaluate(session, `${ROUND}${round}`);
    const intl = await devtools.evaluate(
      session,
      `tab.query("local/linear:formatted", JSON.stringify({ at: 1764547200000 })).then(
        (answer) => JSON.stringify(answer), (error) => String(error))`,
    );
    console.log(`intl: ${String(intl).slice(0, 200)}`);
    await devtools.evaluate(
      session,
      `(async () => {
        await tab.query("cards:collated", ${JSON.stringify(JSON.stringify({ limit: COLLATED, locale: LOCALE }))});
        await new Promise((done) => {
          heard.set(2000, () => { heard.delete(2000); done(); });
          tab.watch(2000, "cards:page", JSON.stringify({ limit: ${ROWS} }));
        });
      })()`,
    );
    await this.record(devtools);
    await devtools.evaluate(session, "tab.close()");
    const target = (await devtools.send("Target.getTargetInfo", {}, session))
      .field("targetInfo")
      ?.string("targetId");
    await devtools.send("Target.closeTarget", { targetId: target });
  }

  /** The functions each store worker's instrumented engine has run, read through its profile. */
  private async record(devtools: Devtools): Promise<void> {
    const targets = (await devtools.send("Target.getTargets")).list("targetInfos");
    let read = 0;
    for (const target of targets.filter((info) => info.string("type") === "worker")) {
      const attached = await devtools.send("Target.attachToTarget", {
        targetId: target.string("targetId"),
        flatten: true,
      });
      const session = attached.string("sessionId");
      try {
        const objects = async (prototype: string): Promise<string> => {
          const found = await devtools.send(
            "Runtime.evaluate",
            { expression: `${prototype}.prototype` },
            session,
          );
          const queried = await devtools.send(
            "Runtime.queryObjects",
            { prototypeObjectId: found.field("result")?.string("objectId") },
            session,
          );
          return queried.field("objects")?.string("objectId") ?? "";
        };
        await devtools.send(
          "Runtime.callFunctionOn",
          {
            objectId: await objects("WebAssembly.Memory"),
            functionDeclaration: "function () { globalThis.trainMemories = this; }",
          },
          session,
        );
        // The profile, written past every page the engine and ICU have taken.
        const profile = await devtools.send(
          "Runtime.callFunctionOn",
          {
            objectId: await objects("WebAssembly.Instance"),
            functionDeclaration: `function () {
              const engine = this.find((each) => typeof each.exports.__write_profile === "function");
              if (engine === undefined) return null;
              const memory = globalThis.trainMemories.reduce((a, b) => a.buffer.byteLength >= b.buffer.byteLength ? a : b);
              const size = 1 << 20;
              const at = memory.grow(size / 65536) * 65536;
              const written = engine.exports.__write_profile(at, size);
              let text = "";
              for (const byte of new Uint8Array(memory.buffer, at, written)) text += String.fromCharCode(byte);
              return btoa(text);
            }`,
            returnByValue: true,
          },
          session,
        );
        const encoded = profile.field("result")?.read("value");
        if (typeof encoded !== "string") continue;
        const file = join(tmpdir(), `floor-train-${process.pid}.profile`);
        writeFileSync(file, Buffer.from(encoded, "base64"));
        const printed = execFileSync(
          join(await source("binaryen"), "bin/wasm-split"),
          [
            `--print-profile=${file}`,
            join(this.trained, "original.wasm"),
            "--enable-bulk-memory",
            "--enable-bulk-memory-opt",
            "--enable-nontrapping-float-to-int",
            "--enable-simd",
          ],
          { encoding: "utf8", maxBuffer: 1 << 28 },
        );
        rmSync(file, { force: true });
        for (const line of printed.split("\n")) {
          if (line.startsWith("+ ")) this.ran.add(line.slice(2));
          if (line.startsWith("+ ") || line.startsWith("- ")) this.all.add(line.slice(2));
        }
        read += 1;
      } finally {
        await devtools.send("Target.detachFromTarget", { sessionId: session });
      }
    }
    if (read !== 1) throw new Error(`${read} store workers recorded a profile`);
    console.log(`train: ${this.ran.size} functions ran so far`);
  }
}

const [first, ...rest] = process.argv.slice(2);
const flags = rest.filter((arg) => arg.startsWith("--"));
if (first === "train") {
  const [built, trained] = rest.filter((arg) => !arg.startsWith("--") && !arg.includes("="));
  if (built === undefined || trained === undefined)
    throw new Error("usage: node bench/floor.ts train <built> <trained> [online=<url>]");
  const copy = Train.swap(built, trained);
  try {
    await new Train(
      new Site(copy, false),
      trained,
      rest.find((arg) => arg.startsWith("online="))?.slice("online=".length),
    ).run();
  } finally {
    rmSync(copy, { recursive: true, force: true });
  }
} else if (first === "speed") {
  const [rounds = "10", ...builts] = rest.filter((arg) => !arg.startsWith("--"));
  await new Speed(
    builts.map((built) => new Site(built, false)),
    Number(rounds),
    flags,
  ).run();
} else if (first === undefined) {
  console.error(
    "usage: node bench/floor.ts <built> [--js-flags=...] [compile[:how[:which]]] [shell] [tabs=N] [infra] [cold]\n" +
      "       node bench/floor.ts speed <rounds> <built>... [--js-flags=...]\n" +
      "       node bench/floor.ts train <built> <trained> [online=<url>]",
  );
  process.exitCode = 1;
} else {
  await new Floor(
    new Site(first, rest.includes("shell")),
    flags,
    rest.find((arg) => arg.startsWith("compile"))?.slice("compile".length + 1),
    Number(rest.find((arg) => arg.startsWith("tabs="))?.slice("tabs=".length) ?? 1),
    rest.includes("infra"),
    rest.includes("cold"),
  ).run();
}
