/**
 * Vite plugin helper for embedded devtools.
 *
 * @packageDocumentation
 */
import { appendFileSync, mkdirSync, renameSync, rmSync, statSync, truncateSync } from "node:fs";
import path from "node:path";

import { devtools, type TanStackDevtoolsViteConfig } from "@tanstack/devtools-vite";

import { EMBEDDED_DEVTOOLS_SINK_PATH } from "./sink";

export interface EmbeddedDevtoolsVitePlugin {
  name: string;
  [key: string]: unknown;
}

export type EmbeddedDevtoolsVitePlugins = EmbeddedDevtoolsVitePlugin | EmbeddedDevtoolsVitePlugin[];

/**
 * Default log path.
 *
 * @remarks
 * Deliberately outside `node_modules`. A diagnostic log is evidence of a session that cannot be
 * re-run, and `node_modules` is the one directory routine dependency work deletes without asking —
 * a lockfile regeneration during this project destroyed sixteen captured sessions that had
 * reproduced three open defects.
 */
const DEFAULT_SINK_FILE = ".convex-embedded/devtools.jsonl";

/** Truncation threshold. A pinned lane can emit for hours; the log must not fill the disk. */
const SINK_MAX_BYTES = 64 * 1024 * 1024;

/** Options for the devtools event log. @public */
export interface EmbeddedDevtoolsSinkFileOptions {
  /** Log path, absolute or relative to the Vite root. Defaults to `.convex-embedded/devtools.jsonl`. */
  file?: string;
}

interface DevServerLike {
  config?: { root?: string };
  middlewares: {
    use: (
      path: string,
      handler: (
        req: {
          method?: string;
          on: (event: string, listener: (chunk: unknown) => void) => void;
        },
        res: { end: (body?: string) => void; statusCode: number },
      ) => void,
    ) => void;
  };
}

/**
 * Creates the TanStack Devtools Vite plugin configured for embedded devtools.
 *
 * @remarks
 * This helper is a thin pass-through over `@tanstack/devtools-vite`. Use TanStack's config
 * for shell-level features such as source injection, console piping, enhanced logs, the
 * server event bus, editor integration, plugin logging, and removing devtools from
 * production builds.
 *
 * It adds one thing TanStack does not provide: a durable log of the diagnostic stream. The
 * panel renders that stream in-page, and TanStack's bus forwards only server-dispatched
 * events to its SSE clients, so a browser-side stream cannot be read from a terminal, a
 * headless run, or another machine. This plugin appends it to a local JSONL file during
 * `vite dev` and serves the same events at {@link EMBEDDED_DEVTOOLS_SINK_PATH}.
 *
 * @param config - Optional TanStack devtools Vite config, plus the log path.
 * @returns Vite plugins that log the event stream and remove devtools from production builds.
 * @public
 */
export function embeddedDevtools(
  config: EmbeddedDevtoolsSinkFileOptions & TanStackDevtoolsViteConfig = {},
): EmbeddedDevtoolsVitePlugins {
  const { file, ...shellConfig } = config;
  const shell = devtools({
    removeDevtoolsOnBuild: true,
    ...shellConfig,
  }) as unknown as EmbeddedDevtoolsVitePlugins;
  return [...(Array.isArray(shell) ? shell : [shell]), embeddedDevtoolsSink(file)];
}

function embeddedDevtoolsSink(file?: string): EmbeddedDevtoolsVitePlugin {
  let target = "";
  let seq = 0;

  const write = (line: string): void => {
    try {
      if ((statSync(target, { throwIfNoEntry: false })?.size ?? 0) > SINK_MAX_BYTES) {
        truncateSync(target, 0);
      }
      appendFileSync(target, line);
    } catch {
      // A devtools log must never take the dev server down with it.
    }
  };

  return {
    apply: "serve",
    configureServer(server: DevServerLike) {
      const root = server.config?.root ?? process.cwd();
      target = path.resolve(root, file ?? DEFAULT_SINK_FILE);
      const previous = target.replace(/\.jsonl$/, ".prev.jsonl");
      try {
        mkdirSync(path.dirname(target), { recursive: true });
        // Each dev-server run starts a fresh log; mixing runs into one file makes the stream
        // unreadable. The prior run is kept once so a restart can still be compared against.
        if (statSync(target, { throwIfNoEntry: false })) {
          rmSync(previous, { force: true });
          renameSync(target, previous);
        }
      } catch {
        // Reported on the first write instead.
      }
      console.info(`  convex-embedded  devtools log ${path.relative(root, target)}`);

      server.middlewares.use(EMBEDDED_DEVTOOLS_SINK_PATH, (req, res) => {
        if (req.method !== "POST") {
          res.statusCode = 405;
          res.end();
          return;
        }
        const chunks: string[] = [];
        req.on("data", (chunk) => chunks.push(String(chunk)));
        req.on("end", () => {
          let batch: unknown;
          try {
            batch = JSON.parse(chunks.join(""));
          } catch {
            res.statusCode = 400;
            res.end();
            return;
          }
          const envelope = (batch ?? {}) as { events?: unknown; session?: unknown };
          const events = Array.isArray(envelope.events) ? envelope.events : [];
          const session = typeof envelope.session === "string" ? envelope.session : "unknown";
          if (events.length > 0) {
            write(
              `${events
                .map((event) => {
                  seq += 1;
                  return JSON.stringify({ event, seq, session });
                })
                .join("\n")}\n`,
            );
          }
          res.statusCode = 204;
          res.end();
        });
      });
    },
    name: "convex-embedded:devtools-sink",
  };
}
