import { execFile } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { promisify } from "node:util";

import type { Backend } from "../../../../tools/backend.ts";
import { record } from "./json.ts";

const run = promisify(execFile);

/** The bench's application as a browser row deploys it to a private local backend and calls it. */
export class Application {
  private readonly convex: string;
  private readonly functions: string;
  private readonly cache: string;

  /** `convex` the Convex CLI, `functions` the application's functions directory, `cache` where its
   * deploy project is written. */
  constructor(convex: string, functions: string, cache: string) {
    this.convex = convex;
    this.functions = functions;
    this.cache = cache;
  }

  /** The application deployed to `backend`: the deploy project's directory. */
  async deploy(backend: Backend): Promise<string> {
    mkdirSync(this.cache, { recursive: true });
    const project = mkdtempSync(join(this.cache, "typists-app-"));
    writeFileSync(
      join(project, "package.json"),
      JSON.stringify({ private: true, dependencies: { convex: "*" } }),
    );
    writeFileSync(
      join(project, "convex.json"),
      JSON.stringify({ functions: relative(project, this.functions) }),
    );
    await run(this.convex, ["dev", "--once", "--typecheck", "disable", "--codegen", "disable"], {
      cwd: project,
      env: { ...process.env, ...backend.env },
      maxBuffer: 1 << 26,
    });
    return project;
  }

  /** What the deployment answers `path` called as `kind` with `args`, as plain Convex's HTTP API, signed
   * in by `token` where one is given. */
  async called(
    backend: Backend,
    kind: "query" | "mutation",
    path: string,
    args: Record<string, unknown>,
    token?: string,
  ): Promise<unknown> {
    const response = await fetch(`${backend.url}/api/${kind}`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        ...(token === undefined ? {} : { authorization: `Bearer ${token}` }),
      },
      body: JSON.stringify({ path, args, format: "json" }),
    });
    const body: unknown = await response.json();
    if (!record(body) || body.status !== "success")
      throw new Error(`${path} answered ${JSON.stringify(body).slice(0, 300)}`);
    return body.value;
  }
}
