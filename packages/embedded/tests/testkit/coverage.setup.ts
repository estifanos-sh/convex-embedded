import { createHash } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import { Session } from "node:inspector/promises";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { decodedMappings, TraceMap } from "@jridgewell/trace-mapping";
import { afterAll, expect } from "vitest";

/**
 * The package source lines one test file executes, for the mutant judges (`tool mutants --ts`):
 * set up only while `EMBEDDED_COVERAGE` names a directory, it takes V8's precise block coverage
 * around the file and writes each executed line of `src/`, mapped back through the module's
 * source map, as `<directory>/<digest of the test path>.json`.
 */
const directory = process.env["EMBEDDED_COVERAGE"];
const sources = resolve(dirname(fileURLToPath(import.meta.url)), "../../src");
const session = new Session();

interface Range {
  startOffset: number;
  endOffset: number;
  count: number;
}

/** The byte offsets of `script` whose innermost block range ran. */
function executed(length: number, functions: ReadonlyArray<{ ranges: Range[] }>): Uint8Array {
  const ran = new Uint8Array(length);
  const ranges = functions
    .flatMap((each) => each.ranges)
    .sort(
      (left, right) =>
        left.startOffset - right.startOffset ||
        right.endOffset - right.startOffset - (left.endOffset - left.startOffset),
    );
  for (const range of ranges)
    ran.fill(range.count > 0 ? 1 : 0, range.startOffset, Math.min(range.endOffset, length));
  return ran;
}

/** Each source line a segment of a ran generated span maps to, by source file. */
function lines(source: string, ran: Uint8Array, url: string): Map<string, Set<number>> {
  const found = new Map<string, Set<number>>();
  const inline =
    /\/\/# sourceMappingURL=data:application\/json;(?:charset=utf-8;)?base64,(\S+)/.exec(source);
  if (inline?.[1] === undefined) return found;
  const map = new TraceMap(Buffer.from(inline[1], "base64").toString(), url);
  const starts = [0];
  for (let at = source.indexOf("\n"); at !== -1; at = source.indexOf("\n", at + 1))
    starts.push(at + 1);
  for (const [line, segments] of decodedMappings(map).entries()) {
    const base = starts[line];
    if (base === undefined) continue;
    const end = starts[line + 1] ?? source.length;
    for (const [index, segment] of segments.entries()) {
      if (segment.length < 4) continue;
      const from = base + segment[0];
      const to = Math.min(end, base + (segments[index + 1]?.[0] ?? end - base));
      if (!ran.subarray(from, to).includes(1)) continue;
      const file = map.resolvedSources[segment[1] ?? 0];
      if (file === undefined || file === null) continue;
      const path = file.startsWith("file:") ? fileURLToPath(file) : resolve(file);
      const held = found.get(path) ?? new Set<number>();
      held.add((segment[2] ?? 0) + 1);
      found.set(path, held);
    }
  }
  return found;
}

// Started as the setup file loads, before the test file imports anything: a module's top-level
// code runs once, as it is imported, and coverage begun in a hook would never see it.
if (directory !== undefined) {
  session.connect();
  await session.post("Debugger.enable");
  await session.post("Profiler.enable");
  await session.post("Profiler.startPreciseCoverage", { callCount: true, detailed: true });
}

afterAll(async () => {
  if (directory === undefined) return;
  const test = expect.getState().testPath ?? "";
  const { result } = await session.post("Profiler.takePreciseCoverage");
  const covered: Record<string, number[]> = {};
  for (const script of result) {
    const path = script.url.startsWith("file:") ? fileURLToPath(script.url) : script.url;
    if (!path.startsWith(sources)) continue;
    const { scriptSource } = await session.post("Debugger.getScriptSource", {
      scriptId: script.scriptId,
    });
    const ran = executed(scriptSource.length, script.functions);
    for (const [file, held] of lines(scriptSource, ran, script.url)) {
      if (!file.startsWith(sources)) continue;
      const name = relative(join(sources, ".."), file);
      covered[name] = [...new Set([...(covered[name] ?? []), ...held])].sort((a, b) => a - b);
    }
  }
  await session.post("Profiler.stopPreciseCoverage");
  session.disconnect();
  mkdirSync(directory, { recursive: true });
  const name = createHash("sha256").update(test).digest("hex").slice(0, 16);
  writeFileSync(
    join(directory, `${name}.json`),
    JSON.stringify({ test: relative(join(sources, ".."), test), covered }),
  );
});
