/**
 * `node node_modules/.cache/oracle-build/declared.mjs`: the in-process deployment refuses, in
 * convex-backend's words, a literal of `Infinity`, `-Infinity` or `NaN` in a table's validator, a
 * function's arguments or its returns, and takes `-0`, as the pinned backend answers a push.
 */
import { defineSchema, defineTable, mutationGeneric } from "convex/server";
import { v, type Validator as Declared } from "convex/values";

import { Registry } from "./registry";
import { Versions } from "./store";
import { Validator } from "./validator";

const REFUSED = "Infinite or NaN values are not supported in literal validators.";

/** `literal` itself, or in a function handle's `args` or `returns`. */
const HELD = {
  value: (literal: number) => v.literal(literal),
  "handle args": (literal: number) => v.function({ args: { h: v.literal(literal) } }),
  "handle returns": (literal: number) => v.function({ returns: v.literal(literal) }),
};

const holding = (held: Declared<unknown, "required", string>) =>
  v.array(v.record(v.string(), v.union(v.null(), held)));

type Held = ReturnType<(typeof HELD)[keyof typeof HELD]>;

/** Each site's declaration of `literal` as the deployment reads it. */
const SITES = {
  schema: (held: Held): void => {
    const schema = defineSchema({ rows: defineTable({ x: v.optional(holding(held)) }) });
    // convex-js keeps `export` out of its types, for the CLI alone.
    const pushed: unknown = Reflect.apply(Reflect.get(schema, "export"), schema, []);
    const { tables }: { tables: readonly { documentType: unknown }[] } = JSON.parse(String(pushed));
    for (const { documentType } of tables) new Validator(JSON.stringify(documentType));
  },
  args: (held: Held): void => {
    new Registry(new Versions()).add(
      "declared:run",
      mutationGeneric({ args: { x: holding(held) }, handler: () => null }),
    );
  },
  returns: (held: Held): void => {
    new Registry(new Versions()).add(
      "declared:run",
      mutationGeneric({ args: {}, returns: holding(held), handler: () => [] }),
    );
  },
};

const answered: Record<string, string> = {};
let pass = true;
for (const [site, declare] of Object.entries(SITES))
  for (const [held, within] of Object.entries(HELD))
    for (const literal of [Infinity, -Infinity, NaN, -0]) {
      let answer = "taken";
      try {
        declare(within(literal));
      } catch (error) {
        const said = error instanceof Error ? error.message : String(error);
        answer = said === REFUSED ? "refused" : said;
      }
      answered[`${site} ${held} ${Object.is(literal, -0) ? "-0" : literal}`] = answer;
      pass &&= answer === (Number.isFinite(literal) ? "taken" : "refused");
    }

process.stdout.write(
  `gate ${JSON.stringify({
    gate: "declared literals, deployment: the in-process deployment refuses a non-finite literal in a table, arguments or returns in Convex's words and takes -0",
    pass,
    answered,
  })}\n`,
);
process.exitCode = pass ? 0 : 1;
