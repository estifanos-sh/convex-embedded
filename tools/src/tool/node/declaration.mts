// Evaluates the contract declaration modules (Node strips their types) and prints the value they declare.
import { pathToFileURL } from "node:url";

const declaration = pathToFileURL(process.argv[2]);
const { WIRE_DECLARATION } = await import(declaration.href);
const { BINDING_DECLARATION } = await import(new URL("./binding.ts", declaration).href);
const { PLAN_DECLARATION } = await import(new URL("./plan.ts", declaration).href);
const { PUSH_DECLARATION } = await import(new URL("./push.ts", declaration).href);
const { LIMITS_DECLARATION } = await import(new URL("./limits.ts", declaration).href);
const { DIGEST_DECLARATION } = await import(new URL("./digest.ts", declaration).href);
process.stdout.write(
  JSON.stringify({
    ...WIRE_DECLARATION,
    binding: BINDING_DECLARATION,
    plan: PLAN_DECLARATION,
    push: PUSH_DECLARATION,
    limits: LIMITS_DECLARATION,
    digest: DIGEST_DECLARATION,
  }),
);
