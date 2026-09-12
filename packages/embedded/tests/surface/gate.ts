import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";

import { describe, expect, test } from "vitest";

import { deploymentUrl } from "../../../../config/deployment.js";
import { remoteProject } from "../config/projects.js";
import remoteGuard, { fixtureRemoteUrl } from "../testkit/remote";

const repoRoot = resolve(import.meta.dirname, "..", "..", "..", "..");
const packageDir = join(repoRoot, "packages", "embedded");

function readRepoFile(relative: string): string {
  return readFileSync(join(repoRoot, relative), "utf8");
}

function distDeclaration(pattern: RegExp): string {
  const dist = join(packageDir, "dist");
  for (const file of readdirSync(dist).filter((name) => name.endsWith(".d.mts"))) {
    const text = readFileSync(join(dist, file), "utf8");
    const start = pattern.exec(text);
    if (start === null) continue;
    const end = text.indexOf("\n}", start.index);
    return text.slice(start.index, end);
  }
  throw new Error(`No published declaration matches ${String(pattern)}.`);
}

describe("per-tick lane failures", () => {
  test("the tick reports one failure summary per lane, named `<lane>Error`", () => {
    const tick = distDeclaration(/interface RemoteTick \{/);
    const summaries = [...tick.matchAll(/^\s*(\w*Error)\??:\s*([^;]+);/gm)].map((match) => [
      match[1],
      match[2],
    ]);
    expect(summaries).toEqual([
      ["pullError", "string"],
      ["pushError", "string"],
    ]);
  });

  test("merging ticks keeps the first failure each lane saw", () => {
    const tick = readRepoFile("crates/remote/src/tick.rs");
    const merge = tick.slice(tick.indexOf("fn merge(&mut self, other: Self)"));
    for (const lane of ["pull_error", "push_error"]) {
      expect(merge).toContain(
        `if self.${lane}.is_none() {\n            self.${lane} = other.${lane};\n        }`,
      );
      expect(merge).not.toContain(`self.${lane} = other.${lane};\n        self`);
    }
  });
});

const fixtureSentinel = {
  fixture: "@estifanos-sh/convex-embedded/remote-test-fixture",
};

async function withDeployment(
  answer: (path: string) => { status: number; body: string },
  run: (url: string) => Promise<void>,
): Promise<void> {
  const server = createServer((request, response) => {
    let body = "";
    request.on("data", (chunk: Buffer) => {
      body += chunk.toString("utf8");
    });
    request.on("end", () => {
      const path = (JSON.parse(body || "{}") as { path?: string }).path ?? "";
      const reply = answer(path);
      response.writeHead(reply.status, { "content-type": "application/json" });
      response.end(reply.body);
    });
  });
  await new Promise<void>((done) => {
    server.listen(0, "127.0.0.1", done);
  });
  const { port } = server.address() as AddressInfo;
  try {
    await run(`http://127.0.0.1:${port}`);
  } finally {
    await new Promise<void>((done) => {
      server.close(() => {
        done();
      });
    });
  }
}

async function withDeploymentOverride<T>(url: string | undefined, body: () => T): Promise<T> {
  const previous = { vite: process.env.VITE_CONVEX_URL, convex: process.env.CONVEX_URL };
  if (url === undefined) {
    delete process.env.VITE_CONVEX_URL;
    delete process.env.CONVEX_URL;
  } else {
    process.env.VITE_CONVEX_URL = url;
    delete process.env.CONVEX_URL;
  }
  try {
    return await body();
  } finally {
    if (previous.vite === undefined) delete process.env.VITE_CONVEX_URL;
    else process.env.VITE_CONVEX_URL = previous.vite;
    if (previous.convex === undefined) delete process.env.CONVEX_URL;
    else process.env.CONVEX_URL = previous.convex;
  }
}

function guardAgainst(answer: (path: string) => { status: number; body: string }): Promise<void> {
  return withDeployment(answer, async (url) => {
    await withDeploymentOverride(url, () => remoteGuard());
  });
}

const answers = (value: unknown) => () => ({
  status: 200,
  body: JSON.stringify({ status: "success", value }),
});

describe("the remote lane's fixture guard", () => {
  test("the guard is what the remote lane runs before its tests", () => {
    expect(remoteProject.test.globalSetup).toEqual(["tests/testkit/remote.ts"]);
  });

  test("a deployment with no fixture contract is refused", async () => {
    await expect(
      guardAgainst(() => ({ status: 500, body: "Could not find function contract:read" })),
    ).rejects.toThrow(/Refusing to run destructive remote tests/);
  });

  test("a deployment answering a different sentinel is refused", async () => {
    await expect(guardAgainst(answers({ fixture: "some-other-app" }))).rejects.toThrow(
      /incompatible fixture contract/,
    );
  });

  test("a deployment answering a missing fixture sentinel is refused", async () => {
    await expect(guardAgainst(answers({}))).rejects.toThrow(/incompatible fixture contract/);
  });

  test("the fixture sentinel, asked for by name, is admitted", async () => {
    const asked: string[] = [];
    await expect(
      guardAgainst((path) => {
        asked.push(path);
        return answers(fixtureSentinel)();
      }),
    ).resolves.toBeUndefined();
    expect(asked).toEqual(["contract:read"]);
  });

  test("with no override the lane never resolves the application deployment", async () => {
    const resolved = await withDeploymentOverride(undefined, () => {
      try {
        return fixtureRemoteUrl();
      } catch {
        return undefined;
      }
    });
    const application = await withDeploymentOverride(undefined, () => deploymentUrl() || undefined);
    expect(application !== undefined && resolved === application).toBe(false);
  });
});

describe("the remote lane's setup", () => {
  test("the lane reads its deployment from the child environment", async () => {
    expect(
      await withDeploymentOverride("https://fixture.convex.cloud", () => fixtureRemoteUrl()),
    ).toBe("https://fixture.convex.cloud");
  });

  test("nothing under tests or scripts writes an `.env.local`", () => {
    expect(
      authoredFiles(join(packageDir, "tests"))
        .concat(authoredFiles(join(packageDir, "scripts")))
        .filter((file) => /(?:write|append)File\w*\([^)]*\.env/i.test(readFileSync(file, "utf8")))
        .map((file) => file.slice(repoRoot.length + 1)),
    ).toEqual([]);
  });

  test("the fixture mounts the component from `dist/component`", () => {
    const config = readRepoFile("packages/embedded/tests/fixture/convex/convex.config.ts");
    const entry = /from "(@estifanos-sh\/convex-embedded\/convex\.config)"/.exec(config);
    expect(entry).not.toBeNull();
    const manifest = JSON.parse(readFileSync(join(packageDir, "package.json"), "utf8")) as {
      exports: Record<string, Record<string, string>>;
    };
    expect(manifest.exports["./convex.config"]!.import).toMatch(/^\.\/dist\/component\//);
  });
});

function authoredFiles(root: string): string[] {
  const found: string[] = [];
  const walk = (directory: string): void => {
    for (const entry of readdirSync(directory, { withFileTypes: true })) {
      const path = join(directory, entry.name);
      if (entry.isDirectory()) {
        if (
          entry.name.startsWith(".") ||
          entry.name === "_generated" ||
          entry.name === "node_modules"
        )
          continue;
        walk(path);
      } else if (entry.name.endsWith(".ts")) found.push(path);
    }
  };
  walk(root);
  return found;
}
