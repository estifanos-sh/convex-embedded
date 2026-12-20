/**
 * What a device function's own source names that a device refuses at bundle time
 * (docs/spec/errors/unsupported.yaml, Bundled): each source beside the refusals it must draw.
 * `components.auth` and its `public` alone are the session read's prefixes, never the read.
 */
import { Lexical } from "../../src/bundler/lexical";

const API = `import { components } from "./_generated/api";`;

const CASES: readonly (readonly [string, string, readonly string[]])[] = [
  [
    "handle",
    `import { createFunctionHandle } from "convex/server"; export const f = () => createFunctionHandle(g);`,
    ["createFunctionHandle"],
  ],
  [
    "session",
    `${API} export const f = (ctx) => ctx.runQuery(components.auth.public.getSession, {});`,
    [],
  ],
  ["auth", `${API} export const f = () => components.auth;`, ["components.auth"]],
  ["public", `${API} export const f = () => components.auth.public;`, ["components.auth"]],
  [
    "beyond",
    `${API} export const f = () => components.auth.public.getSession.x;`,
    ["components.auth"],
  ],
  ["embedded", `${API} export const f = () => components.embedded.pages.read;`, []],
  [
    "other",
    `${API} export const f = () => components.workpool.lib.enqueue;`,
    ["components.workpool"],
  ],
  ["vector", `export const f = (ctx) => ctx.vectorSearch("t", "i", {});`, ["vectorSearch"]],
];

export class Bundled {
  /** The cases whose refusals differ from the expected, each named. */
  static get red(): string[] {
    return CASES.flatMap(([name, source, expected]) => {
      const refused = [...(Lexical.decode(source, `/app/convex/${name}.ts`)?.refused ?? [])].sort();
      return refused.join(",") === [...expected].sort().join(",")
        ? []
        : [`${name}: ${refused.join(",") || "nothing"}`];
    });
  }
}
