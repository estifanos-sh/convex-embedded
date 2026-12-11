// docs/spec/runtime/engine.yaml, Gate
import { actionGeneric, mutationGeneric, queryGeneric } from "convex/server";

// docs/spec/runtime/engine.yaml, Gate
export const answer = (value: unknown): string => String(JSON.stringify(value));

// docs/spec/runtime/engine.yaml, Gate
export const caught = (error: unknown): string =>
  error instanceof Error ? `threw ${error.name}: ${error.message}` : `threw ${String(error)}`;

// docs/spec/runtime/engine.yaml, Gate
export const each = async (probes: Array<() => unknown>): Promise<string> => {
  const out: unknown[] = [];
  for (const probe of probes) {
    try {
      out.push(await probe());
    } catch (error) {
      out.push(caught(error));
    }
  }
  return answer(out);
};

// docs/spec/runtime/engine.yaml, Gate
export const query = (run: () => unknown) =>
  queryGeneric({ args: {}, handler: async () => answer(await run()) });

// docs/spec/runtime/engine.yaml, Gate
export const mutation = (run: () => unknown) =>
  mutationGeneric({ args: {}, handler: async () => answer(await run()) });

// docs/spec/runtime/engine.yaml, Gate
export const action = (run: () => unknown) =>
  actionGeneric({ args: {}, handler: async () => answer(await run()) });

// docs/spec/runtime/engine.yaml, Gate
export const ticks = async (setup: (log: string[]) => unknown): Promise<string[]> => {
  const log: string[] = [];
  await setup(log);
  for (let i = 0; i < 12; i += 1) await null;
  return log;
};

// docs/spec/runtime/engine.yaml, Gate
export const portable = (message: string): string =>
  message
    .replace(
      /Class constructor \S+ cannot be invoked without 'new'|constructor requires 'new'/,
      "<class> needs new",
    )
    .replace(/Cannot convert (?:a Symbol value|Symbol\([^)]*\)) to /, "Cannot convert <symbol> to ")
    .replace(/[\w$.]+ is not a function/, "<callee> is not a function")
    .replace(
      /(?:[\w ]+ is not iterable \(cannot read property Symbol\(Symbol\.iterator\)\))|(?:Cannot read properties of (?:undefined|null) \(reading 'Symbol\(Symbol\.iterator\)'\))/,
      "<not iterable>",
    );
