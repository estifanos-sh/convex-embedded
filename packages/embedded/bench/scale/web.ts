// The notes web demo (`demos/notes/web`) as `bench/scale.ts` drives it: its production build against
// the run's backend, served by Vite's preview server in this process, in agent-browser's Chromium, signed in by the tokens
// the run's software passkey minted (Convex Auth keeps them in `localStorage`). Every measurement
// runs inside the page, so it times what the page's main thread did. Never shipped.
import { execFile } from "node:child_process";
import { join } from "node:path";
import { promisify } from "node:util";

import { preview, type PreviewServer } from "vite";

const run = promisify(execFile);

/** One agent-browser session over the preview server. */
export class Web {
  readonly origin: string;
  private readonly session: string;
  private readonly server: PreviewServer;

  private constructor(origin: string, session: string, server: PreviewServer) {
    this.origin = origin;
    this.session = session;
    this.server = server;
  }

  /** Builds the web app in `web` (the notes demo's) against `url` and serves it on `port`. */
  static async open(
    root: string,
    url: string,
    key: string,
    port: number,
    web = join(root, "demos/notes/web"),
  ): Promise<Web> {
    const vp = join(root, "node_modules/.bin/vp");
    const deployed = { VITE_CONVEX_URL: url, CONVEX_EMBEDDED_SIGNING_KEY_FILE: key };
    const env = { ...process.env, ...deployed };
    // The build bakes the deployment's URL in; a build for this URL already in `dist` is kept.
    const baked = await run("grep", ["-rl", url, join(web, "dist/assets")]).then(
      () => true,
      () => false,
    );
    if (!baked) await run(vp, ["build"], { cwd: web, env, maxBuffer: 1 << 26 });
    // The app's config reads the deployment and the pack's signing key from the environment.
    Object.assign(process.env, deployed);
    const server = await preview({ root: web, preview: { port, strictPort: true } });
    const page = new Web(`http://localhost:${port}`, `scale-${process.pid}-${port}`, server);
    try {
      await page.cli("set", "viewport", "1280", "800");
    } catch (error) {
      await page.close();
      throw error;
    }
    return page;
  }

  async cli(...args: string[]): Promise<string> {
    const { stdout } = await run("agent-browser", ["--session", this.session, ...args], {
      maxBuffer: 1 << 26,
    });
    return stdout;
  }

  /** Runs `script`, an expression whose value (a promise's, awaited) is JSON-serializable. */
  async eval<T>(script: string): Promise<T> {
    const child = execFile(
      "agent-browser",
      ["--session", this.session, "--json", "eval", "--stdin"],
      {
        maxBuffer: 1 << 26,
      },
    );
    child.stdin?.end(`(async () => JSON.stringify(await (${script})))()`);
    let out = "";
    child.stdout?.on("data", (chunk: Buffer) => (out += chunk.toString()));
    await new Promise((resolve) => child.once("exit", resolve));
    const said = JSON.parse(out) as {
      success: boolean;
      data?: { result?: unknown };
      error?: unknown;
    };
    if (!said.success) throw new Error(`eval failed: ${JSON.stringify(said.error)}`);
    const result = said.data?.result;
    return JSON.parse(typeof result === "string" ? result : "null") as T;
  }

  /**
   * The page's live heap and its workers', each read after a forced collection
   * (`HeapProfiler.collectGarbage`, then `Runtime.getHeapUsage`) over the session's CDP socket:
   * `performance.memory` counts garbage not yet collected, and nothing of a worker's.
   */
  async heap(): Promise<{ page: number; workers: number }> {
    const socket = new WebSocket((await this.cli("get", "cdp-url")).trim());
    await new Promise((resolve) => socket.addEventListener("open", resolve, { once: true }));
    let sent = 0;
    const replies = new Map<number, (result: Record<string, unknown>) => void>();
    const attached: string[] = [];
    socket.addEventListener("message", (event: MessageEvent<string>) => {
      const said = JSON.parse(event.data) as {
        id?: number;
        method?: string;
        result?: Record<string, unknown>;
        params?: { sessionId: string };
      };
      if (said.id !== undefined) replies.get(said.id)?.(said.result ?? {});
      else if (said.method === "Target.attachedToTarget" && said.params)
        attached.push(said.params.sessionId);
    });
    const send = (method: string, params: object, sessionId?: string) =>
      new Promise<Record<string, unknown>>((resolve) => {
        replies.set(++sent, resolve);
        socket.send(JSON.stringify({ id: sent, method, params, sessionId }));
      });
    const used = async (sessionId: string) => {
      await send("HeapProfiler.collectGarbage", {}, sessionId);
      const usage = await send("Runtime.getHeapUsage", {}, sessionId);
      return typeof usage.usedSize === "number" ? usage.usedSize : 0;
    };
    const { targetInfos } = (await send("Target.getTargets", {})) as {
      targetInfos: { targetId: string; type: string; url: string }[];
    };
    const target = targetInfos.find((t) => t.type === "page" && t.url.startsWith(this.origin));
    if (target === undefined) throw new Error(`no page at ${this.origin}`);
    const { sessionId } = (await send("Target.attachToTarget", {
      targetId: target.targetId,
      flatten: true,
    })) as { sessionId: string };
    // Chromium sends an existing worker's attachedToTarget before setAutoAttach's reply.
    await send(
      "Target.setAutoAttach",
      { autoAttach: true, waitForDebuggerOnStart: false, flatten: true },
      sessionId,
    );
    const page = await used(sessionId);
    let workers = 0;
    for (const worker of attached) workers += await used(worker);
    socket.close();
    return { page, workers };
  }

  /** Signs the page in as Convex Auth would after a ceremony, then loads it again. */
  async signIn(url: string, access: string, refresh: string): Promise<void> {
    await this.cli("open", `${this.origin}/`);
    const suffix = url.replace(/[^a-zA-Z0-9]/g, "");
    await this.eval(
      `(localStorage.setItem(${JSON.stringify(`__convexAuthJWT_${suffix}`)}, ${JSON.stringify(access)}), localStorage.setItem(${JSON.stringify(`__convexAuthRefreshToken_${suffix}`)}, ${JSON.stringify(refresh)}), true)`,
    );
    await this.cli("reload");
  }

  /**
   * Waits in the page until `condition` (an expression over the DOM) holds, checked as the DOM
   * changes: the ms since navigation at the frame that shows it.
   */
  until(condition: string): Promise<number> {
    return this.eval<number>(`new Promise((resolve) => {
      const shown = () => requestAnimationFrame(() => resolve(performance.now()));
      if (${condition}) return shown();
      const observer = new MutationObserver(() => {
        if (!(${condition})) return;
        observer.disconnect();
        shown();
      });
      observer.observe(document, { subtree: true, childList: true, characterData: true, attributes: true });
    })`);
  }

  /** Closes the browser session, then the preview server, which frees its port once closed. */
  async close(): Promise<void> {
    await this.cli("close").catch(() => undefined);
    await this.server.close();
  }
}

/** The space view's scroller and its rows: the list a person scrolls (`web/src/page.tsx`, `SpaceView`). */
export const LIST = `document.querySelector("main .overflow-auto, .overflow-auto")`;

/** Where a scroll pass stands between its evals: at its start, moving down or up, or ended. */
export type Pass = "top" | "down" | "up" | "ended";

/**
 * Scrolls the element `scroller` (an expression) to its end and back to the top at `step` pixels a
 * frame, as a fast flick does, timing every frame and counting long tasks while it does, for at
 * most `frames` frames from `pass`: an eval's length is then the same at any list height, and a
 * pass is the evals' joined samples. Each frame's time is from the frame that applied a step to
 * the next one, so the time between evals, in which no step is applied, is never a frame.
 */
export const SCROLL = (
  scroller: string,
  step: number,
  frames: number,
  pass: Pass,
): string => `new Promise((resolve) => {
  const el = ${scroller};
  const frames = [];
  const long = [];
  const observer = new PerformanceObserver((list) => {
    for (const entry of list.getEntries()) long.push(entry.duration);
  });
  try { observer.observe({ type: "longtask", buffered: false }); } catch {}
  let down = ${JSON.stringify(pass)} !== "up";
  let last;
  const end = (next) => {
    observer.disconnect();
    resolve({ frames, long, next, nodes: document.getElementsByTagName("*").length });
  };
  const frame = (now) => {
    if (last !== undefined) frames.push(now - last);
    last = now;
    if (frames.length >= ${frames}) return end(down ? "down" : "up");
    if (down) {
      el.scrollTop += ${step};
      if (el.scrollTop + el.clientHeight >= el.scrollHeight - 1) down = false;
    } else {
      el.scrollTop -= ${step};
      if (el.scrollTop <= 0) return end("ended");
    }
    requestAnimationFrame(frame);
  };
  if (${JSON.stringify(pass)} !== "top") return requestAnimationFrame(frame);
  // The jump to the top renders in a frame of its own, before the first step is timed.
  el.scrollTop = 0;
  requestAnimationFrame(() => requestAnimationFrame(frame));
})`;

/**
 * Counts the DOM mutations from now until `condition` holds (a remote change landing, a keystroke's
 * render): what the page re-rendered for it, and the ms it took.
 */
/**
 * Scrolls the element `scroller` to its end `pages` times, each time waiting until the count
 * `rows` grows, as the list reads its next page once its end scrolls into view
 * (`demos/notes/web/src/ui.tsx`, `More`): each page's time from the end shown to its rows rendered,
 * the rows mounted in `scroller` once it rendered (`demos/notes/web/src/rows.tsx`), and the rows
 * loaded at the last.
 */
export const PAGED = (
  scroller: string,
  rows: string,
  pages: number,
): string => `new Promise((resolve) => {
  const el = ${scroller};
  const ms = [];
  const mounted = [];
  const next = () => {
    const before = ${rows};
    if (ms.length >= ${pages}) return resolve({ ms, mounted, rows: before });
    el.scrollTop = el.scrollHeight;
    const began = performance.now();
    const check = () => {
      if (${rows} > before) {
        ms.push(performance.now() - began);
        mounted.push(el.querySelectorAll("[data-row]").length);
        requestAnimationFrame(next);
      } else requestAnimationFrame(check);
    };
    requestAnimationFrame(check);
  };
  next();
})`;

/**
 * Waits from navigation until the count `rows` reaches `want` and `listed` holds, in one frame loop
 * so each is timed when it first holds: the ms since navigation of each.
 */
export const FIRST = (
  rows: string,
  want: number,
  listed: string,
): string => `new Promise((resolve) => {
  let shown;
  let spaces;
  const check = () => {
    if (shown === undefined && ${rows} >= ${want}) shown = performance.now();
    if (spaces === undefined && ${listed}) spaces = performance.now();
    if (shown !== undefined && spaces !== undefined) resolve({ rows: shown, spaces });
    else requestAnimationFrame(check);
  };
  check();
})`;

export const MUTATIONS = (condition: string): string => `new Promise((resolve) => {
  let records = 0;
  const began = performance.now();
  const observer = new MutationObserver((list) => { records += list.length; });
  observer.observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
  const check = () => {
    if (${condition}) {
      requestAnimationFrame(() => { observer.disconnect(); resolve({ ms: performance.now() - began, records }); });
    } else requestAnimationFrame(check);
  };
  check();
})`;
