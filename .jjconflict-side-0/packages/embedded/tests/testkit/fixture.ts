import { readFileSync } from "node:fs";

const protocol = new URL("../../../../protocol/", import.meta.url);

/**
 * A checked-in protocol fixture, read as the shape the test declares. The fixtures are generated
 * against the same contract the tests pin, so the declared shape is the boundary, not a guess.
 */
export function fixture<T>(path: string): T {
  return JSON.parse(readFileSync(new URL(path, protocol), "utf8")) as T;
}
