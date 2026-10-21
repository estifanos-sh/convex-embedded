// The gate's rows: each a Convex function whose answer, value or failure, Convex's runtime and the
// device's must give alike (`packages/embedded/bench/compat/gate.ts`).
import { actionGeneric, mutationGeneric, queryGeneric } from "convex/server";

/** A probe's answer as the gate compares it: JSON, so values Convex does not store compare too. */
export const answer = (value: unknown): string => String(JSON.stringify(value));

/** What a call threw, as its name and message. */
export const caught = (error: unknown): string =>
  error instanceof Error ? `threw ${error.name}: ${error.message}` : `threw ${String(error)}`;

/** Each answer of `probes` in turn: its value, or what it threw. */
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

/** A query row answering `run`'s value as JSON. */
export const query = (run: () => unknown) =>
  queryGeneric({ args: {}, handler: async () => answer(await run()) });

/** A mutation row answering `run`'s value as JSON. */
export const mutation = (run: () => unknown) =>
  mutationGeneric({ args: {}, handler: async () => answer(await run()) });

/** An action row answering `run`'s value as JSON. */
export const action = (run: () => unknown) =>
  actionGeneric({ args: {}, handler: async () => answer(await run()) });

/** The jobs `setup` queues, in the order they run, after twelve turns of the queue. */
export const ticks = async (setup: (log: string[]) => unknown): Promise<string[]> => {
  const log: string[] = [];
  await setup(log);
  for (let i = 0; i < 12; i += 1) await null;
  return log;
};

/**
 * A failure's text with what no device can match removed: the identifiers Convex's minified
 * bundle gives a callee or a class, and V8's and QuickJS's own wording of a class called without
 * `new` and of iterating a value that has no iterator.
 */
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
