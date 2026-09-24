import { globSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const protocol = new URL("../../../../../protocol/merge/", import.meta.url);

export function readMergeFixture<T>(path: string): T {
  return JSON.parse(readFileSync(new URL(path, protocol), "utf8")) as T;
}

/** Every `.json` fixture under `protocol/merge/{directory}`, in UTF-8 byte order. */
export function mergeFixtures(directory: string): string[] {
  const encoder = new TextEncoder();
  const paths = globSync(`${directory}/**/*.json`, { cwd: fileURLToPath(protocol) });
  if (paths.length === 0) throw new Error(`protocol/merge/${directory} has no fixtures`);
  return paths.toSorted((left, right) =>
    Buffer.compare(encoder.encode(left), encoder.encode(right)),
  );
}
