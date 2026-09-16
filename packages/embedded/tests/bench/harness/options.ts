import { spawnSync } from "node:child_process";
import { closeSync, mkdirSync, mkdtempSync, openSync, rmSync, writeSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

import {
  benchDefaults,
  readList,
  readDefaultNumber,
  readTabs,
} from "../../config/bench-options.js";
import { browserBenchOutPath } from "./paths.js";
import { hostedDeployment, hostedFixtureDir, packageRoot } from "../../config/paths.js";
import type {
  BrowserLatencyBenchOptions,
  BrowserLatencyBenchScenario,
  BrowserScaleBenchOptions,
  BrowserStartupBenchOptions,
  HostedReconnectVolumeBenchOptions,
  HostedScaleBenchOptions,
} from "./types.js";

export function browserLatencyScenarios(
  options: BrowserLatencyBenchOptions,
): BrowserLatencyBenchScenario[] {
  const scenarios: BrowserLatencyBenchScenario[] = [];
  for (const tabs of options.tabs) {
    for (const rowCount of options.rowCounts) {
      for (const devtoolsOpen of [false, true]) {
        for (const watchActive of [false, true]) {
          if (
            options.profile === "smoke" &&
            tabs === "two" &&
            (rowCount !== 100 || devtoolsOpen || !watchActive)
          ) {
            continue;
          }
          scenarios.push({ devtoolsOpen, rowCount, tabs, watchActive });
        }
      }
    }
  }
  return scenarios;
}

export function readBrowserLatencyBenchOptions(
  fallback: BrowserLatencyBenchOptions,
): BrowserLatencyBenchOptions {
  return {
    iterations: readDefaultNumber(
      "EMBEDDED_BROWSER_BENCH_ITERATIONS",
      fallback.iterations || benchDefaults.browser.iterations,
    ),
    latencyP99BudgetMs: readDefaultNumber(
      "EMBEDDED_BROWSER_BENCH_LATENCY_P90_BUDGET_MS",
      fallback.latencyP99BudgetMs || benchDefaults.browser.latencyP99BudgetMs,
    ),
    out: process.env.EMBEDDED_BROWSER_BENCH_OUT ?? fallback.out,
    profile:
      process.env.EMBEDDED_BROWSER_BENCH_PROFILE === "full"
        ? "full"
        : process.env.EMBEDDED_BROWSER_BENCH_PROFILE === "smoke"
          ? "smoke"
          : fallback.profile,
    rowCounts: readList("EMBEDDED_BROWSER_BENCH_ROWS", fallback.rowCounts),
    tabs: readTabs("EMBEDDED_BROWSER_BENCH_TABS", fallback.tabs),
    warmups: readDefaultNumber(
      "EMBEDDED_BROWSER_BENCH_WARMUPS",
      fallback.warmups ?? benchDefaults.browser.warmups,
    ),
  };
}

export function readBrowserStartupBenchOptions(
  fallback: BrowserStartupBenchOptions,
): BrowserStartupBenchOptions {
  return {
    iterations: readDefaultNumber(
      "EMBEDDED_BROWSER_BENCH_ITERATIONS",
      fallback.iterations || benchDefaults.browser.iterations,
    ),
    out: process.env.EMBEDDED_BROWSER_BENCH_OUT ?? fallback.out,
    warmups: readDefaultNumber(
      "EMBEDDED_BROWSER_BENCH_WARMUPS",
      fallback.warmups ?? benchDefaults.browser.warmups,
    ),
  };
}

export function readBrowserScaleBenchOptions(
  fallback: BrowserScaleBenchOptions,
): BrowserScaleBenchOptions {
  return {
    clients: readDefaultNumber(
      "EMBEDDED_BROWSER_BENCH_CLIENTS",
      fallback.clients || benchDefaults.browser.scaleClients,
    ),
    durationMs: readDefaultNumber(
      "EMBEDDED_BROWSER_BENCH_DURATION_MS",
      fallback.durationMs || benchDefaults.browser.scaleDurationMs,
    ),
    out: process.env.EMBEDDED_BROWSER_BENCH_OUT ?? fallback.out,
    rows: readDefaultNumber(
      "EMBEDDED_BROWSER_BENCH_SCALE_ROWS",
      fallback.rows || benchDefaults.browser.scaleRows,
    ),
  };
}

export function readHostedScaleBenchOptions(
  fallback: HostedScaleBenchOptions,
): HostedScaleBenchOptions {
  return {
    clients: readDefaultNumber(
      "EMBEDDED_HOSTED_BENCH_CLIENTS",
      fallback.clients || benchDefaults.hosted.clients,
    ),
    out: process.env.EMBEDDED_HOSTED_BENCH_OUT ?? fallback.out,
    remoteUrl: fallback.remoteUrl,
    revs: readDefaultNumber(
      "EMBEDDED_HOSTED_BENCH_REVS",
      fallback.revs || benchDefaults.hosted.scaleRevs,
    ),
    skipRevList:
      process.env.EMBEDDED_HOSTED_BENCH_SKIP_REV_LIST === "1" || fallback.skipRevList === true,
    timeoutMs: Math.min(
      300_000,
      readDefaultNumber(
        "EMBEDDED_HOSTED_BENCH_TIMEOUT_MS",
        fallback.timeoutMs ?? benchDefaults.hosted.timeoutMs,
      ),
    ),
    writes: readDefaultNumber(
      "EMBEDDED_HOSTED_BENCH_WRITES",
      fallback.writes || benchDefaults.hosted.writes,
    ),
  };
}

export function readHostedReconnectVolumeBenchOptions(
  fallback: HostedReconnectVolumeBenchOptions,
): HostedReconnectVolumeBenchOptions {
  return {
    clients: readDefaultNumber(
      "EMBEDDED_HOSTED_BENCH_CLIENTS",
      fallback.clients || benchDefaults.hosted.clients,
    ),
    deployment:
      process.env.EMBEDDED_HOSTED_BENCH_DEPLOYMENT ??
      process.env.CONVEX_DEPLOYMENT ??
      hostedDeployment ??
      fallback.deployment,
    out: process.env.EMBEDDED_HOSTED_BENCH_OUT ?? fallback.out,
    remoteUrl: fallback.remoteUrl,
    revs: readDefaultNumber(
      "EMBEDDED_HOSTED_BENCH_REVS",
      fallback.revs || benchDefaults.hosted.reconnectRevs,
    ),
    skipRevList:
      process.env.EMBEDDED_HOSTED_BENCH_SKIP_REV_LIST === "1" || fallback.skipRevList === true,
    timeoutMs: readDefaultNumber(
      "EMBEDDED_HOSTED_BENCH_TIMEOUT_MS",
      fallback.timeoutMs || benchDefaults.hosted.timeoutMs,
    ),
  };
}

export function replaceHostedRevisionVolume(options: {
  deployment: string;
  remoteUrl: string;
  revs: number;
  rowId: string;
}): void {
  const deployment = options.deployment.trim();
  if (!deployment) {
    throw new Error(
      "Hosted volume seeding requires EMBEDDED_HOSTED_BENCH_DEPLOYMENT or CONVEX_DEPLOYMENT.",
    );
  }
  if (deployment === "prod" || deployment.startsWith("prod:")) {
    throw new Error("Hosted volume seeding cannot replace revision history in production.");
  }
  const hostname = new URL(options.remoteUrl).hostname;
  const deploymentName = deployment.includes(":")
    ? deployment.slice(deployment.indexOf(":") + 1)
    : deployment;
  if (!hostname.startsWith(`${deploymentName}.`)) {
    throw new Error(
      `Hosted volume deployment ${deployment} does not match remote URL ${options.remoteUrl}.`,
    );
  }

  const scratch = mkdtempSync(`${tmpdir()}/embedded-volume-`);
  try {
    const documents = path.join(scratch, "revisions", "documents.jsonl");
    const input = path.join(scratch, "revisions.zip");
    writeRevisionVolume({ out: documents, rowId: options.rowId, rows: options.revs });
    const zipped = spawnSync("zip", ["-q", "-r", input, "revisions"], {
      cwd: scratch,
      encoding: "utf8",
    });
    if (zipped.status !== 0) {
      throw new Error(
        `Hosted revision snapshot compression failed (${zipped.status ?? "signal"}): ${zipped.stderr || zipped.stdout}`,
      );
    }
    const imported = spawnSync(
      "vp",
      ["exec", "convex", "import", "--component", "embedded", "--replace", "--yes", input],
      { cwd: hostedFixtureDir, encoding: "utf8" },
    );
    if (imported.status !== 0) {
      throw new Error(
        `Hosted revision import failed (${imported.status ?? "signal"}): ${imported.stderr || imported.stdout}`,
      );
    }
  } finally {
    rmSync(scratch, { force: true, recursive: true });
  }
}

export function resolveBenchOutPath(
  out: string | undefined,
  fallback = browserBenchOutPath,
): string {
  if (!out) return fallback;
  return path.isAbsolute(out) ? out : path.resolve(packageRoot, out);
}

function writeRevisionVolume(options: { out: string; rowId: string; rows: number }): void {
  mkdirSync(path.dirname(options.out), { recursive: true });
  const file = openSync(options.out, "w");
  try {
    const chunkSize = 10_000;
    for (let start = 0; start < options.rows; start += chunkSize) {
      const end = Math.min(options.rows, start + chunkSize);
      let chunk = "";
      for (let sequence = start; sequence < end; sequence += 1) {
        const createdAt = sequence + 1;
        const revId = revisionVolumeId(sequence);
        chunk += `${JSON.stringify({
          createdAt,
          deleted: true,
          groupId: volumeId(sequence, 0x67),
          key: `${String(createdAt).padStart(16, "0")}:${revId}`,
          origin: "delete",
          revId,
          rowId: options.rowId,
          status: "retained",
          table: "documents",
        })}\n`;
      }
      writeSync(file, chunk);
    }
  } finally {
    closeSync(file);
  }
}

export function revisionVolumeId(sequence: number): string {
  return volumeId(sequence, 0x51);
}

function volumeId(sequence: number, marker: number): string {
  const hex = `${marker.toString(16).padStart(2, "0")}${sequence.toString(16).padStart(30, "0")}`;
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-4${hex.slice(13, 16)}-8${hex.slice(17, 20)}-${hex.slice(20)}`;
}
