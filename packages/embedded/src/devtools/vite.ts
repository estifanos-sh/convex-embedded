import { appendFileSync, mkdirSync, renameSync, rmSync, statSync, truncateSync } from "node:fs";
import path from "node:path";

import { devtools, type TanStackDevtoolsViteConfig } from "@tanstack/devtools-vite";

import { EMBEDDED_DEVTOOLS_SINK_PATH } from "./sink";

export interface EmbeddedDevtoolsVitePlugin {
  name: string;
  [key: string]: unknown;
}

export type EmbeddedDevtoolsVitePlugins = EmbeddedDevtoolsVitePlugin | EmbeddedDevtoolsVitePlugin[];

const DEFAULT_SINK_FILE = ".convex-embedded/devtools.jsonl";

const SINK_MAX_BYTES = 64 * 1024 * 1024;

export interface EmbeddedDevtoolsSinkFileOptions {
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
