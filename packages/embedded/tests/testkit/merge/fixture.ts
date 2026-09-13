import { readFileSync } from "node:fs";

const protocol = new URL("../../../../../protocol/merge/", import.meta.url);

export function readMergeFixture<T>(path: string): T {
  return JSON.parse(readFileSync(new URL(path, protocol), "utf8")) as T;
}
