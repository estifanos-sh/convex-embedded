import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";

import { chromium } from "playwright";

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
const MIB = 1_048_576;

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
}

/** What one stage of the floor charged. */
interface Stage {
  readonly name: string;
  readonly footprint: number;
  readonly peak: number;
  readonly categories: Map<string, number>;
  readonly page: Realm | undefined;
  readonly worker: Realm | undefined;
  readonly renderers: number[];
  /** Each renderer's own footprint, in the order of `renderers`. */
  readonly each: number[];
  /** How many targets of each type the browser held: pages, workers, shared workers. */
  readonly targets: string;
}

/**
 * `node bench/floor.ts <built> [--js-flags=...] [compile[:how[:which]]] [shell] [tabs=N]`:
 * what a Chromium tab of the bench application is charged for its store, stage by stage, as
 * `bench/tabs/page.ts` holds it from the production build `bench/tabs.config.ts` writes into
 * `<built>`: the page loaded, the client opened with no deployment (the worker started, the module
 * compiled and instantiated, the store opened, the pack installed), a first query, 1,000 rows
 * written, 50 watches answering. Each stage reads every renderer process's `phys_footprint` and its
 * dirty memory by category (`/usr/bin/footprint`), and, through the DevTools protocol, the page's
 * and the store worker's V8 heap, their ArrayBuffer backing stores and every `WebAssembly.Memory`
 * the worker holds, and a memory-infra dump by allocator. The browser is launched here and driven
 * over its own DevTools socket with no domain enabled but `Page` on each tab, so no network agent
 * keeps the response bodies it fetched. `compile` loads only the page, then compiles the packaged
 * modules and instantiates neither, as the client's owner page does before its worker starts:
 * what the compiled modules alone charge: `how` streams each (the default, as the client does),
 * compiles its fetched bytes (`bytes`), or only downloads it, held (`fetch`) or dropped as read
 * (`drain`, `byob` through one 64 KiB buffer); `which` keeps the modules whose name holds it.
 * `tabs=N` loads N tabs of one origin and opens their
 * clients one after another, a stage each, so the first holds storage and the others follow. The
 * app shell's service worker, which precaches every file of the build once the store has opened,
 * is answered 404 unless `shell` lets it run. Reported, never gated.
 */
class Floor {
  private server: Server | undefined;
  private devtools: Devtools | undefined;
  private readonly stages: Stage[] = [];
  private readonly built: string;
  private readonly flags: string[];
  private readonly compile: string | undefined;
  private readonly shell: boolean;
  private readonly tabs: number;

  // Plain fields, not parameter properties: Node runs this file with its type stripping, which
  // erases types but transforms nothing.
  constructor(
    built: string,
    flags: string[],
    compile: string | undefined,
    shell: boolean,
    tabs: number,
  ) {
    this.built = built;
    this.flags = flags;
    this.compile = compile;
    this.shell = shell;
    this.tabs = tabs;
  }

  async run(): Promise<Stage[]> {
    const origin = await this.serve();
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
        ...this.flags,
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
      browser.stderr.on("data", (chunk: Buffer) => {
        text += String(chunk);
        const found = /DevTools listening on (ws:\/\/\S+)/.exec(text);
        if (found?.[1] !== undefined) listening(found[1]);
      });
      browser.once("exit", () => failed(new Error(`the browser exited: ${text.slice(-400)}`)));
    });
    try {
      const devtools = await Devtools.open(endpoint);
      this.devtools = devtools;
      const sessions: string[] = [];
      const blank = (await devtools.send("Target.getTargets"))
        .list("targetInfos")
        .find((info) => info.string("type") === "page");
      for (let at = 0; at < Math.max(1, this.tabs); at += 1) {
        const targetId =
          at === 0 && blank !== undefined
            ? blank.string("targetId")
            : (await devtools.send("Target.createTarget", { url: "about:blank" })).string(
                "targetId",
              );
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
            Object.assign(globalThis, {
              tabState: heard,
              tabConvex: heard,
              tabAnswered: heard,
              tabRefused: heard,
              tabShared: heard,
            });
            undefined;
          }`,
        );
        sessions.push(session);
      }
      const [first] = sessions;
      if (first === undefined) throw new Error("no tab");
      const evaluate = (expression: string) => devtools.evaluate(first, expression);
      await this.mark("page");
      if (this.compile !== undefined) {
        const [how, which = ""] = this.compile.split(":");
        const names = this.wasm().filter((name) => which === "" || name.includes(which));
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
      return this.stages;
    } finally {
      this.devtools?.close();
      const exited = new Promise((done) => browser.once("exit", done));
      browser.kill();
      await exited;
      rmSync(profile, { recursive: true, force: true });
      this.server?.close();
    }
  }

  /** The packaged modules as the build serves them. */
  private wasm(): string[] {
    const listed = execFileSync("find", [this.built, "-name", "*.wasm", "-o", "-name", "*.dat"], {
      encoding: "utf8",
    });
    return listed
      .split("\n")
      .filter((file) => file !== "")
      .sort((a, b) => (a.includes("icu") ? 1 : 0) - (b.includes("icu") ? 1 : 0))
      .map((file) => file.slice(normalize(this.built).length));
  }

  private async serve(): Promise<string> {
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
      for (const [category, value] of Object.entries(summary?.raw ?? {})) {
        const entry = Fields.decode(value);
        if (entry === undefined || category === "total") continue;
        const dirty = entry.number("dirty") + entry.number("swapped");
        categories.set(category, (categories.get(category) ?? 0) + dirty);
      }
    }
    rmSync(json, { force: true });
    const realm = async (type: string): Promise<Realm | undefined> => {
      const target = targets.find((info) => info.string("type") === type);
      if (target === undefined) return undefined;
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
        return {
          used: heap.number("usedSize"),
          total: heap.number("totalSize"),
          backing: heap.number("backingStorageSize"),
          memories: Array.isArray(value)
            ? value.filter((item): item is number => typeof item === "number")
            : [],
        };
      } finally {
        await devtools.send("Target.detachFromTarget", { sessionId: session });
      }
    };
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
    const stage = {
      name,
      renderers: renderers.map((renderer) => renderer.number("id")),
      each,
      targets: [...Map.groupBy(targets, (info) => info.string("type")).entries()]
        .map(([type, found]) => `${type} ${found.length}`)
        .join(", "),
      footprint,
      peak,
      categories,
      page: await realm("page"),
      worker: await realm("worker"),
    };
    this.stages.push(stage);
    console.log(Floor.line(stage, this.stages.at(-2)));
    console.log(Floor.allocators(stage, devtools.traced.splice(0)));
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
    for (const allocators of last.values()) {
      for (const [name, dump] of Object.entries(allocators ?? {})) {
        if (name.split("/").length > 4) continue;
        const size = Fields.decode(dump)?.field("attrs")?.field("size")?.string("value");
        if (size === undefined || size === "") continue;
        sizes.set(name, (sizes.get(name) ?? 0) + Number.parseInt(size, 16));
      }
    }
    return [...sizes]
      .filter(([, bytes]) => bytes >= MIB / 4)
      .sort((a, b) => (a[0] < b[0] ? -1 : 1))
      .map(([name, bytes]) => `    ${name} ${(bytes / MIB).toFixed(2)}`)
      .join("\n");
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
        : `  ${label} heap ${mib(realm.used)}/${mib(realm.total)} backing ${mib(realm.backing)} wasm [${realm.memories.map(mib).join(", ")}]`;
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
      `  moved: ${moved}`,
      `  held: ${total}`,
    ].join("\n");
  }
}

const [built, ...rest] = process.argv.slice(2);
if (built === undefined) {
  console.error(
    "usage: node bench/floor.ts <built> [--js-flags=...] [compile[:how[:which]]] [shell] [tabs=N]",
  );
  process.exitCode = 1;
} else {
  await new Floor(
    built,
    rest.filter((arg) => arg.startsWith("--")),
    rest.find((arg) => arg.startsWith("compile"))?.slice("compile".length + 1),
    rest.includes("shell"),
    Number(rest.find((arg) => arg.startsWith("tabs="))?.slice("tabs=".length) ?? 1),
  ).run();
}
