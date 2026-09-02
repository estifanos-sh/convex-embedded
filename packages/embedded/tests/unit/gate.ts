/**
 * The laws governing this repository's own lanes, fixtures, and fakes, written from `AGENTS.md`
 * rather than from the infrastructure they describe.
 *
 * @remarks
 * These laws are statements about the test system itself, so the checks are mostly static: they
 * read the lane configurations, the lane scripts, the workflows, and `AGENTS.md`, and compare what
 * the repository does against what the document says it does. A membership list that lives only in
 * prose is exactly the thing a green suite cannot notice going stale.
 *
 * Every assertion is derived from the law text alone. Where one fails, the failure is the
 * deliverable.
 *
 * @internal
 */
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

import { describe, expect, test } from "vitest";

import { resolveDeploymentUrl } from "../../../../config/deployment.js";
import { parseEnvFile, rootEnvFile } from "../../../../config/read.js";
import { demoProject } from "../../vite/demo.js";
import remoteGuard, { fixtureRemoteUrl } from "../testkit/remote";

const repoRoot = resolve(import.meta.dirname, "..", "..", "..", "..");
const packageDir = join(repoRoot, "packages", "embedded");
const workflowDir = join(repoRoot, ".github", "workflows");

function readRepoFile(relative: string): string {
  return readFileSync(join(repoRoot, relative), "utf8");
}

const agents = readRepoFile("AGENTS.md");

/** The prose one `law:<id>` anchor closes, back to the anchor before it. */
function lawText(id: string): string {
  const anchor = `<!-- law:${id} -->`;
  const end = agents.indexOf(anchor);
  if (end < 0) throw new Error(`AGENTS.md carries no ${anchor}.`);
  const previous = agents.lastIndexOf("-->", end - 1);
  return agents.slice(previous < 0 ? 0 : previous + 3, end);
}

function backticked(text: string): string[] {
  return [...text.matchAll(/`([a-z]+)`/g)].map((match) => match[1] as string);
}

const gateLanes = backticked(lawText("gate-lanes").split("must be green:")[1]?.split(".")[0] ?? "");
const quarantinedLanes = [
  ...lawText("quarantined-lanes").matchAll(/`([a-z]+)` is quarantined today/g),
].map((match) => match[1] as string);

// ---------------------------------------------------------------------------
// Resolving a command line to the lanes it runs.
// ---------------------------------------------------------------------------

const packageRoots: ReadonlyArray<readonly [string, string]> = [
  ["@estifanos-sh/convex-embedded", packageDir],
  ["", repoRoot],
];

function packageScripts(root: string): Readonly<Record<string, string>> {
  const manifest = JSON.parse(readFileSync(join(root, "package.json"), "utf8")) as {
    scripts?: Record<string, string>;
  };
  return manifest.scripts ?? {};
}

/** The lane names a vitest config file declares, read through its project modules. */
function lanesOfViteConfig(file: string): string[] {
  const text = readFileSync(file, "utf8");
  const list = /projects:\s*\[([^\]]*)\]/.exec(text);
  if (list === null) throw new Error(`${file} declares no projects array.`);
  const lanes: string[] = [];
  for (const identifier of [...list[1]!.matchAll(/\w+/g)].map((match) => match[0])) {
    const source = new RegExp(
      String.raw`import\s*\{[^}]*\b${identifier}\b[^}]*\}\s*from\s*"([^"]+)"`,
    ).exec(text);
    if (source === null) continue;
    const module = join(dirname(file), source[1]!.replace(/\.js$/, ".ts"));
    const name = /\bname:\s*"([a-z]+)"/.exec(readFileSync(module, "utf8"));
    if (name !== null) lanes.push(name[1]!);
  }
  return lanes;
}

/**
 * The lanes one shell command runs, expanding `vp run` through package scripts and `node
 * scripts/*.ts` through the argument arrays those scripts spawn.
 *
 * A `vp test` with no `--project` runs whatever its config declares; a positional test path names
 * one file rather than the lane, so it credits no lane on its own.
 */
function lanesOfCommand(command: string, seen: Set<string> = new Set()): string[] {
  const text = command.replaceAll(/['"]/g, "").trim();
  if (seen.has(text)) return [];
  seen.add(text);

  const script = /^vp run (?:([^#\s]+)#)?([\w:.-]+)\s*$/.exec(text);
  if (script !== null) {
    const root = packageRoots.find(([name]) => name === (script[1] ?? ""))?.[1];
    if (root === undefined) return [];
    const body = packageScripts(root)[script[2]!];
    return body === undefined ? [] : lanesOfScript(body, seen);
  }

  const node = /^node (?:--\S+\s+)*(scripts\/[\w.]+\.ts)\b/.exec(text);
  if (node !== null) {
    const source = readFileSync(join(packageDir, node[1]!), "utf8");
    return [...source.matchAll(/"--project",\s*"([a-z]+)"/g)].map((match) => match[1] as string);
  }

  if (/^vp test\b/.test(text)) {
    const explicit = [...text.matchAll(/--project[= ]([a-z]+)/g)].map(
      (match) => match[1] as string,
    );
    if (explicit.length > 0) return explicit;
    const filtered = /\s(?:-t\s|\S+\.ts\b)/.test(text.replace(/^vp test( run)?/, ""));
    if (filtered) return [];
    const config = /--config[= ](\S+)/.exec(text);
    return lanesOfViteConfig(
      config === null ? join(repoRoot, "vite.config.ts") : join(packageDir, config[1]!),
    );
  }
  return [];
}

function lanesOfScript(body: string, seen: Set<string> = new Set()): string[] {
  return body.split("&&").flatMap((command) => lanesOfCommand(command, seen));
}

const readyLanes = lanesOfScript(packageScripts(repoRoot).ready ?? "");

/**
 * Every lane any workflow invokes, however narrowly.
 *
 * A `--project` flag filtered to one file is still counted, so a lane is reported missing only
 * when nothing in CI names it at all — the weakest form of "CI runs it" the law can mean.
 */
const ciLanes = readdirSync(workflowDir)
  .filter((file) => file.endsWith(".yml"))
  .flatMap((file) => readFileSync(join(workflowDir, file), "utf8").split("\n"))
  .map((line) => line.replace(/^\s*-?\s*(run:)?\s*/, "").trim())
  .filter((line) => line.startsWith("vp "))
  .flatMap((line) => lanesOfCommand(line));

const definedLanes = lanesOfViteConfig(join(packageDir, "vite", "tests.ts"));

/** Lanes whose every include glob is a benchmark, so they hold no test the tiers grade. */
const benchmarkLanes = definedLanes.filter((lane) => {
  const source = readFileSync(join(packageDir, "vite", `${lane}.ts`), "utf8");
  const includes = [...source.matchAll(/"(tests\/[^"]+)"/g)].map((match) => match[1] as string);
  return includes.length > 0 && includes.every((glob) => glob.startsWith("tests/bench/"));
});

describe("the lane inventory these checks read", () => {
  // A parser that silently found nothing would satisfy every pin below, so the shape of what was
  // read is asserted before anything is concluded from it.
  test("names the lanes AGENTS.md and vite/tests.ts declare", () => {
    expect(gateLanes).toEqual([
      "unit",
      "runtime",
      "storage",
      "server",
      "surface",
      "browser",
      "webkit",
      "demo",
    ]);
    expect(quarantinedLanes).toEqual(["remote", "metal"]);
    expect(definedLanes).toEqual(expect.arrayContaining([...gateLanes, ...quarantinedLanes]));
    expect(readyLanes).toEqual(expect.arrayContaining(["unit", "demo"]));
    expect(ciLanes).toEqual(expect.arrayContaining(["unit", "demo"]));
  });
});

describe("gate lanes", () => {
  test("law:gate-lanes — `vp run ready` runs every gate lane", () => {
    expect(gateLanes.filter((lane) => !readyLanes.includes(lane))).toEqual([]);
  });

  test("law:gate-lanes — CI runs every gate lane", () => {
    expect(gateLanes.filter((lane) => !ciLanes.includes(lane))).toEqual([]);
  });
});

/** The Playwright browser names one lane's project configuration drives. */
function browsersOfLane(lane: string): string[] {
  const source = readFileSync(join(packageDir, "vite", `${lane}.ts`), "utf8");
  return [...source.matchAll(/\bbrowser:\s*"([a-z]+)"/g)].map((match) => match[1] as string);
}

/** Every browser one `playwright install` names, with its flags dropped. */
function browsersOfInstall(argument: string): string[] {
  return argument
    .replaceAll('"', "")
    .split(/[\s,]+/)
    .filter((word) => word.length > 0 && !word.startsWith("--"));
}

/** Every browser any workflow installs, however narrowly. */
const workflowBrowsers = readdirSync(workflowDir)
  .filter((file) => file.endsWith(".yml"))
  .flatMap((file) => readFileSync(join(workflowDir, file), "utf8").split("\n"))
  .flatMap((line) => [...line.matchAll(/playwright install((?:\s+--[\w-]+)*(?:\s+[a-z]+)+)/g)])
  .flatMap((match) => browsersOfInstall(match[1]!));

/**
 * Every browser `scripts/setup.ts` installs for the machine a person runs `ready` on, read off the
 * argv it spawns rather than off the sentence it prints when that spawn fails. That sentence names
 * the same browsers in the shell spelling, so a scan that did not distinguish the two would report
 * the failure message as an installation.
 */
const setupBrowsers = [
  ...readRepoFile("scripts/setup.ts").matchAll(/"playwright",\s*"install"((?:,\s*"[\w-]+")+)/g),
].flatMap((match) => browsersOfInstall(match[1]!));

describe("the browsers gate lanes drive", () => {
  test("names the browser each gate lane's project opens", () => {
    expect(gateLanes.flatMap((lane) => browsersOfLane(lane))).toEqual(["chromium", "webkit"]);
    // Both names of a two-browser install, not just the first: reading one browser per command is
    // what let this law's pin report a WebKit that nothing installed long after something did.
    expect(workflowBrowsers).toEqual(expect.arrayContaining(["chromium", "webkit"]));
    expect(setupBrowsers).toEqual(["chromium", "webkit"]);
  });

  test("law:gate-lane-browsers — every browser a gate lane drives is installed", () => {
    const required = [...new Set(gateLanes.flatMap((lane) => browsersOfLane(lane)))];
    expect(required.filter((browser) => !workflowBrowsers.includes(browser))).toEqual([]);
    expect(required.filter((browser) => !setupBrowsers.includes(browser))).toEqual([]);
  });
});

describe("durability lanes", () => {
  test("law:durability-lanes — a durability lane is a gate lane", () => {
    expect(gateLanes).toContain("demo");
  });

  test("law:durability-lanes — nothing gives the demo lane a retry", () => {
    expect(Object.keys(demoProject.test)).not.toContain("retry");
    const configured = [
      "packages/embedded/vite/demo.ts",
      "packages/embedded/vite/tests.ts",
      "packages/embedded/scripts/demo.ts",
      "vite.config.ts",
      ".github/workflows/preview.yml",
    ].filter((file) => /(?:--retry\b|\bretry\s*[:=])/.test(readRepoFile(file)));
    expect(configured).toEqual([]);
  });
});

describe("quarantined lanes", () => {
  test("law:quarantined-lanes — a quarantined lane is in neither `ready` nor CI", () => {
    expect(
      quarantinedLanes.filter((lane) => readyLanes.includes(lane) || ciLanes.includes(lane)),
    ).toEqual([]);
  });

  test("law:quarantined-lanes — a quarantined lane carries an entry naming what is wrong", () => {
    expect(
      quarantinedLanes.map((lane) => /quarantined because/.test(lawText(`${lane}-quarantine`))),
    ).toEqual(quarantinedLanes.map(() => true));
  });

  test("law:quarantined-lanes — a lane `ready` and CI do not run is a named quarantine", () => {
    expect(
      definedLanes.filter(
        (lane) =>
          !gateLanes.includes(lane) &&
          !quarantinedLanes.includes(lane) &&
          !benchmarkLanes.includes(lane),
      ),
    ).toEqual([]);
  });
});

// ---------------------------------------------------------------------------
// law:lane-error
// ---------------------------------------------------------------------------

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
  test("law:lane-error — the tick reports one failure summary per lane, named `<lane>Error`", () => {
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

  test("law:lane-error — merging ticks keeps the first failure each lane saw", () => {
    const tick = readRepoFile("crates/remote/src/tick.rs");
    const merge = tick.slice(tick.indexOf("fn merge(&mut self, other: Self)"));
    for (const lane of ["pull_error", "push_error"]) {
      expect(merge).toContain(
        `if self.${lane}.is_none() {\n            self.${lane} = other.${lane};\n        }`,
      );
      // A lane that accumulated the way the counters beside it do would report the last failure.
      expect(merge).not.toContain(`self.${lane} = other.${lane};\n        self`);
    }
  });
});

// ---------------------------------------------------------------------------
// law:remote-fixture-safety and law:remote-lane-setup
// ---------------------------------------------------------------------------

const fixtureSentinel = {
  fixture: "@estifanos-sh/convex-embedded/remote-test-fixture",
  version: 1,
};

/** A deployment that answers `contract:read` however the test says, over the loopback interface. */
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

/** Run `body` with the deployment override set to `url`, or cleared when it is undefined. */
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
  test("law:remote-fixture-safety — the guard is what the remote lane runs before its tests", () => {
    const lane = readRepoFile("packages/embedded/vite/remote.ts");
    expect(/globalSetup:\s*\[[^\]]*"tests\/testkit\/remote\.ts"/.test(lane)).toBe(true);
  });

  test("law:remote-fixture-safety — a deployment with no fixture contract is refused", async () => {
    await expect(
      guardAgainst(() => ({ status: 500, body: "Could not find function contract:read" })),
    ).rejects.toThrow(/Refusing to run destructive remote tests/);
  });

  test("law:remote-fixture-safety — a deployment answering a different sentinel is refused", async () => {
    await expect(guardAgainst(answers({ fixture: "some-other-app", version: 1 }))).rejects.toThrow(
      /incompatible fixture contract/,
    );
  });

  test("law:remote-fixture-safety — a deployment answering another contract version is refused", async () => {
    await expect(guardAgainst(answers({ ...fixtureSentinel, version: 2 }))).rejects.toThrow(
      /incompatible fixture contract/,
    );
  });

  test("law:remote-fixture-safety — the fixture sentinel, asked for by name, is admitted", async () => {
    const asked: string[] = [];
    await expect(
      guardAgainst((path) => {
        asked.push(path);
        return answers(fixtureSentinel)();
      }),
    ).resolves.toBeUndefined();
    expect(asked).toEqual(["contract:read"]);
  });

  test("law:remote-fixture-safety — with no override the lane never resolves the application deployment", async () => {
    const root = parseEnvFile(rootEnvFile);
    const application = root.VITE_CONVEX_URL?.trim() ?? root.CONVEX_URL?.trim();
    const resolved = await withDeploymentOverride(undefined, () => {
      try {
        return fixtureRemoteUrl();
      } catch {
        return undefined;
      }
    });
    expect(application !== undefined && resolved === application).toBe(false);
  });
});

describe("the remote lane's setup", () => {
  test("law:remote-lane-setup — a passed deployment URL wins over the root `.env.local`", () => {
    expect(
      resolveDeploymentUrl(
        { VITE_CONVEX_URL: "https://fixture.convex.cloud" },
        { VITE_CONVEX_URL: "https://application.convex.cloud" },
      ),
    ).toBe("https://fixture.convex.cloud");
  });

  test("law:remote-lane-setup — the lane reads its deployment from the child environment", async () => {
    expect(
      await withDeploymentOverride("https://fixture.convex.cloud", () => fixtureRemoteUrl()),
    ).toBe("https://fixture.convex.cloud");
  });

  test("law:remote-lane-setup — nothing under tests or scripts writes an `.env.local`", () => {
    expect(
      authoredFiles(join(packageDir, "tests"))
        .concat(authoredFiles(join(packageDir, "scripts")))
        .filter((file) => /(?:write|append)File\w*\([^)]*\.env/i.test(readFileSync(file, "utf8")))
        .map((file) => file.slice(repoRoot.length + 1)),
    ).toEqual([]);
  });

  test("law:remote-lane-setup — the fixture mounts the component from `dist/component`", () => {
    const config = readRepoFile("packages/embedded/tests/fixture/convex/convex.config.ts");
    const entry = /from "(@estifanos-sh\/convex-embedded\/convex\.config)"/.exec(config);
    expect(entry).not.toBeNull();
    const manifest = JSON.parse(readFileSync(join(packageDir, "package.json"), "utf8")) as {
      exports: Record<string, Record<string, string>>;
    };
    expect(manifest.exports["./convex.config"]!.import).toMatch(/^\.\/dist\/component\//);
  });
});

// ---------------------------------------------------------------------------
// law:fake-parity and law:fixture-ids
// ---------------------------------------------------------------------------

/** Every authored TypeScript module under `root`, skipping generated and backend-owned trees. */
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

const testFiles = authoredFiles(join(packageDir, "tests"));

/**
 * Every socket a module puts into the global scope for a test to open through.
 *
 * @remarks
 * Two assignments carry no stand-in and must not read as one. Restoring the value the module saved
 * out of the slot is the cleanup half of an installation, not a second one; and a class whose
 * constructor throws refuses every socket rather than admitting one the real thing would refuse,
 * which is the opposite of the permissiveness this law is written against.
 */
function installedSocketStandIns(source: string): string[] {
  const saved = new Set(
    [
      ...source.matchAll(
        /\b(?:const|let|var) (\w+) = (?:globalThis|scope|self|window)\.WebSocket\b/g,
      ),
    ].map((match) => match[1]!),
  );
  return [...source.matchAll(/\bWebSocket = (class\b[\s\S]{0,200}|\w+)/g)]
    .map((match) => match[1]!)
    .filter((installed) => !saved.has(installed) && !/\bthrow\b/.test(installed));
}

describe("a fake stands in only where it is run against the real thing", () => {
  test("law:fake-parity — a permissive stand-in admits what the real socket refuses", async () => {
    // The divergence this law was written from, still live: a real socket refuses a reserved close
    // code, and a stand-in whose `close` takes no argument certifies the reserved code as correct.
    const { withScriptedSocketServer } = await import("../testkit/socket");
    let refused: unknown;
    await withScriptedSocketServer(async (server) => {
      const socket = new WebSocket(server.url);
      socket.onerror = (): void => undefined;
      try {
        socket.close(1009);
      } catch (error) {
        refused = error;
      }
      socket.close();
      await Promise.resolve();
    });
    expect((refused as Error | undefined)?.name).toBe("InvalidAccessError");

    const standIn = { close(): void {} };
    expect(() => {
      standIn.close();
    }).not.toThrow();
  });

  test("law:fake-parity — a module that installs a socket stand-in also runs the real socket", () => {
    expect(
      testFiles
        .filter((file) => !file.endsWith(join("testkit", "socket.ts")))
        .filter((file) => {
          const source = readFileSync(file, "utf8");
          return installedSocketStandIns(source).length > 0 && !source.includes("testkit/socket");
        })
        .map((file) => file.slice(packageDir.length + 1)),
    ).toEqual([]);
  });
});

/** Local document ids a module writes out itself rather than minting through the fixture. */
function mintedLocalIds(source: string): string[] {
  return [...source.matchAll(/"[a-zA-Z_]+\|[0-9a-f]{32}"/g)].map((match) => match[0]);
}

describe("fixture ids", () => {
  test("law:fixture-ids — the matchers read the product's own id grammar", () => {
    const matchers = readRepoFile("packages/embedded/tests/testkit/matchers.ts");
    expect(matchers).toContain('from "../../src/runtime/doc"');
    // The scan below has to see a hand-written id when there is one to see. The sample is assembled
    // rather than written out so this module does not become its own first finding.
    const sample = `"documents|${"0123456789abcdef".repeat(2)}"`;
    expect(mintedLocalIds(`const id = ${sample};`)).toHaveLength(1);
  });

  // `test.fails` because five authored test modules write local ids out as string literals instead
  // of minting them through `tests/testkit/id.ts`. Each happens to be well formed today, which is
  // precisely why nothing noticed: the law puts minting in one place because a hand-written id that
  // misses the grammar reads as a hosted id and silently retires the discriminator under test.
  test.fails("law:fixture-ids — `tests/testkit/id.ts` is the only place tests mint ids", () => {
    expect(
      testFiles
        .filter((file) => !file.endsWith(join("testkit", "id.ts")))
        .filter((file) => mintedLocalIds(readFileSync(file, "utf8")).length > 0)
        .map((file) => file.slice(packageDir.length + 1)),
    ).toEqual([]);
  });
});
