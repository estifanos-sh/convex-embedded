import { appendFileSync, mkdirSync, renameSync, rmSync, statSync, truncateSync } from "node:fs";
import path from "node:path";

import { devtools, type TanStackDevtoolsViteConfig } from "@tanstack/devtools-vite";

import { record } from "../lib/record";
import { EMBEDDED_DEVTOOLS_SINK_PATH } from "./sink";

/**
 * The diagnostic sink's Vite plugin.
 *
 * @remarks Structural, so a caller composes a config without Vite's own type package.
 */
export interface EmbeddedDevtoolsVitePlugin {
  apply: "serve";
  name: string;
  configureServer(server: DevServerLike): void;
}

/** The TanStack panel's plugins and the sink; Vite flattens the nested list. */
export type EmbeddedDevtoolsVitePlugins = readonly [
  panel: ReturnType<typeof devtools>,
  sink: EmbeddedDevtoolsVitePlugin,
];

const DEFAULT_SINK_FILE = ".convex-embedded/devtools.jsonl";

const SINK_MAX_BYTES = 64 * 1024 * 1024;

/**
 * File-backed development-server sink configuration.
 *
 * @remarks The sink exists only while Vite serves the application and is removed from production
 * builds.
 */
export interface EmbeddedDevtoolsSinkFileOptions {
  /**
   * JSONL output path relative to the Vite root unless absolute.
   * @defaultValue `".convex-embedded/devtools.jsonl"`
   */
  file?: string;
}

export interface DevServerLike {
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
 * Installs the TanStack panel and the development-only endpoint that records embedded diagnostics.
 *
 * @param config TanStack panel settings plus an optional path for JSONL diagnostic batches.
 * @returns Vite plugins for the panel and diagnostic sink.
 * @remarks The diagnostic file is rotated once it grows beyond 64 MiB and is never installed in
 * production builds.
 */
export function embeddedDevtools(
  config: EmbeddedDevtoolsSinkFileOptions & TanStackDevtoolsViteConfig = {},
): EmbeddedDevtoolsVitePlugins {
  const { file, ...shellConfig } = config;
  return [devtools({ removeDevtoolsOnBuild: true, ...shellConfig }), embeddedDevtoolsSink(file)];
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
    } catch {}
  };

  return {
    apply: "serve",
    configureServer(server: DevServerLike) {
      const root = server.config?.root ?? process.cwd();
      target = path.resolve(root, file ?? DEFAULT_SINK_FILE);
      const previous = target.replace(/\.jsonl$/, ".prev.jsonl");
      try {
        mkdirSync(path.dirname(target), { recursive: true });
        if (statSync(target, { throwIfNoEntry: false })) {
          rmSync(previous, { force: true });
          renameSync(target, previous);
        }
      } catch {}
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
          const envelope = record(batch);
          const events = Array.isArray(envelope?.events) ? envelope.events : [];
          const session = typeof envelope?.session === "string" ? envelope.session : "unknown";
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
