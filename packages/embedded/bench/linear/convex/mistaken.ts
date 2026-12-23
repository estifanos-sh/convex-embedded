import { makeFunctionReference } from "convex/server";
import { ConvexError, v } from "convex/values";

/** The rows a mistake names: one held, one deleted, and one of a table with collaborative fields,
 * held and deleted. */
export interface Given {
  readonly run: string;
  readonly id: string;
  readonly gone: string;
  readonly note: string;
  readonly lost: string;
}

/** What `on`'s method at `path` answers `args`, which its types would refuse. */
export const call = (on: unknown, path: string, ...args: unknown[]): unknown => {
  const names = path.split(".");
  const name = names.pop() ?? "";
  const owner = names.reduce<unknown>((held, each) => Reflect.get(Object(held), each), on);
  const method: unknown = Reflect.get(Object(owner), name);
  if (typeof method !== "function") throw new ConvexError(`no ${path}`);
  return Reflect.apply(method, owner, args);
};

const ref = (name: string) => makeFunctionReference<"mutation">(name);
const row = ({ run }: Given) => ({ run, n: -1, body: "" });
export const noted = { body: { text: "", marks: [] }, plain: "", doc: {} };
const ranged = (ctx: unknown, bounds?: (q: unknown) => unknown): unknown =>
  call(call(ctx, "db.query", "reads"), "withIndex", "by_run", ...(bounds ? [bounds] : []));
const paged = (ctx: unknown, options: object): unknown =>
  call(call(ctx, "db.query", "reads"), "paginate", options);

type Mistake = (ctx: unknown, given: Given) => unknown;

/** Calls a handler gets wrong that Convex answers too, by what is wrong with each. */
export const CONVEX: Readonly<Record<string, Mistake>> = {
  "get of an empty id": (ctx) => call(ctx, "db.get", ""),
  "get of no id": (ctx) => call(ctx, "db.get", "nonsense"),
  "get of another table's id": (ctx, { id }) => call(ctx, "db.get", "notes", id),
  "patch of a deleted row": (ctx, { gone }) => call(ctx, "db.patch", gone, { body: "" }),
  "patch of no id": (ctx) => call(ctx, "db.patch", "nonsense", { body: "" }),
  "patch without a value": (ctx, { id }) => call(ctx, "db.patch", id),
  "patch naming its table without a value": (ctx, { id }) => call(ctx, "db.patch", "reads", id),
  "patch of _id": (ctx, { id, gone }) => call(ctx, "db.patch", id, { _id: gone }),
  "patch of _creationTime": (ctx, { id }) => call(ctx, "db.patch", id, { _creationTime: "x" }),
  "patch of a field's type": (ctx, { id }) => call(ctx, "db.patch", id, { n: "x" }),
  "patch of an undeclared field": (ctx, { id }) => call(ctx, "db.patch", id, { other: 1 }),
  "patch by no object": (ctx, { id }) => call(ctx, "db.patch", id, 1),
  "replace of a deleted row": (ctx, given) => call(ctx, "db.replace", given.gone, row(given)),
  "replace lacking a field": (ctx, { id, run }) => call(ctx, "db.replace", id, { run }),
  "delete of a deleted row": (ctx, { gone }) => call(ctx, "db.delete", gone),
  "delete of no id": (ctx) => call(ctx, "db.delete", "nonsense"),
  "insert of _id": (ctx, given) =>
    call(ctx, "db.insert", "reads", { ...row(given), _id: given.gone }),
  "insert of _creationTime": (ctx, given) =>
    call(ctx, "db.insert", "reads", { ...row(given), _creationTime: 1 }),
  "insert lacking a field": (ctx, { run }) => call(ctx, "db.insert", "reads", { run }),
  "insert of a $ field": (ctx, given) => call(ctx, "db.insert", "reads", { ...row(given), $x: 1 }),
  "insert of a long field name": (ctx, given) =>
    call(ctx, "db.insert", "reads", { ...row(given), ["x".repeat(1_100)]: 1 }),
  "insert of a Set": (ctx, given) =>
    call(ctx, "db.insert", "reads", { ...row(given), body: new Set([1]) }),
  "insert without a value": (ctx) => call(ctx, "db.insert", "reads"),
  "insert past 1 MiB": (ctx, given) =>
    call(ctx, "db.insert", "reads", { ...row(given), body: "x".repeat(1_100_000) }),
  "insert into a system table": (ctx) => call(ctx, "db.insert", "_storage", {}),
  "query of a system table": (ctx) => call(call(ctx, "db.query", "_storage"), "first"),
  "system query of a table": (ctx) => call(call(ctx, "db.system.query", "reads"), "first"),
  "system get of a table's id": (ctx, { id }) => call(ctx, "db.system.get", id),
  "unique of two rows": (ctx, { run }) =>
    call(
      ranged(ctx, (q) => call(q, "eq", "run", run)),
      "unique",
    ),
  "order given twice": (ctx) => call(call(ranged(ctx), "order", "asc"), "order", "asc"),
  "query chained twice": (ctx) => {
    const query = ranged(ctx);
    call(query, "order", "asc");
    return call(call(query, "order", "desc"), "first");
  },
  "take of a negative count": (ctx) => call(call(ctx, "db.query", "reads"), "take", -1),
  "take of half a row": (ctx) => call(call(ctx, "db.query", "reads"), "take", 1.5),
  "range over an unknown index": (ctx) =>
    call(call(call(ctx, "db.query", "reads"), "withIndex", "by_none"), "first"),
  "range past an index's first field": (ctx) =>
    call(
      ranged(ctx, (q) => call(q, "eq", "n", 1)),
      "first",
    ),
  "range over a field its index lacks": (ctx) =>
    call(
      ranged(ctx, (q) => call(q, "eq", "body", "")),
      "first",
    ),
  "range equal on fields out of order": (ctx, { run }) =>
    call(
      ranged(ctx, (q) => call(call(q, "eq", "n", 1), "eq", "run", run)),
      "first",
    ),
  "range bounded below twice": (ctx, { run }) =>
    call(
      ranged(ctx, (q) => call(call(call(q, "eq", "run", run), "gt", "n", 1), "gt", "n", 2)),
      "first",
    ),
  "range bounded on two fields": (ctx) =>
    call(
      ranged(ctx, (q) => call(call(q, "gt", "run", ""), "lt", "n", 2)),
      "first",
    ),
  "filter negating a string": (ctx) =>
    call(
      call(call(ctx, "db.query", "reads"), "filter", (q: unknown) =>
        call(q, "neg", call(q, "field", "body")),
      ),
      "first",
    ),
  "filter by a Set": (ctx) =>
    call(
      call(call(ctx, "db.query", "reads"), "filter", () => new Set()),
      "first",
    ),
  "page of no rows": (ctx) => paged(ctx, { numItems: 0, cursor: null }),
  "page of negative rows": (ctx) => paged(ctx, { numItems: -1, cursor: null }),
  "page from no cursor": (ctx) => paged(ctx, { numItems: 1, cursor: "nonsense" }),
  "schedule in the past": (ctx) => call(ctx, "scheduler.runAfter", -1, ref("reads:insert"), {}),
  "schedule after no number": (ctx) =>
    call(ctx, "scheduler.runAfter", "x", ref("reads:insert"), {}),
  "schedule at no time": (ctx) => call(ctx, "scheduler.runAt", "x", ref("reads:insert"), {}),
  "schedule of no function": (ctx) => call(ctx, "scheduler.runAfter", 0, {}, {}),
  "schedule with no object": (ctx) => call(ctx, "scheduler.runAfter", 0, ref("reads:insert"), 1),
  "cancel of no id": (ctx) => call(ctx, "scheduler.cancel", "nonsense"),
  "url without an id": (ctx) => call(ctx, "storage.getUrl"),
  "file delete of no id": (ctx) => call(ctx, "storage.delete", "nonsense"),
  "nested call of no function": (ctx) => call(ctx, "runMutation", {}, {}),
  "nested call with no object": (ctx) => call(ctx, "runMutation", ref("mistakes:taken"), "x"),
  "nested call lacking an argument": (ctx) => call(ctx, "runMutation", ref("mistakes:taken"), {}),
  "nested call of an argument's type": (ctx) =>
    call(ctx, "runMutation", ref("mistakes:taken"), { n: "x" }),
  "nested call of 0 for a literal -0": (ctx) =>
    call(ctx, "runMutation", ref("mistakes:literal"), { zero: 0 }),
  "nested call with a Set": (ctx) =>
    call(ctx, "runMutation", ref("mistakes:taken"), { n: new Set() }),
  "nested call past 16 MiB": (ctx) =>
    call(ctx, "runMutation", ref("mistakes:taken"), { n: 1, body: "x".repeat(17 * 1024 * 1024) }),
  "nested query past 16 MiB": (ctx) =>
    call(ctx, "runQuery", ref("mistakes:asked"), { body: "x".repeat(17 * 1024 * 1024) }),
  "nested return past 16 MiB": (ctx, { run }) =>
    call(
      ctx,
      "runQuery",
      ref(run.startsWith("plain ") ? "mistakesPlain:large" : "mistakes:large"),
      {},
    ),
  "nested mutation of a query": (ctx) => call(ctx, "runMutation", ref("reads:any"), { run: "" }),
  "nested query of a mutation": (ctx) => call(ctx, "runQuery", ref("mistakes:taken"), { n: 1 }),
  "throw of an Error": () => {
    // oxlint-disable-next-line shape/no-untyped-error -- an application's own throw
    throw new Error("mine");
  },
  "throw of a TypeError": () => {
    // oxlint-disable-next-line shape/no-untyped-error -- an application's own throw
    throw new TypeError("mine");
  },
  "throw of a ConvexError": () => {
    throw new ConvexError({ own: 1 });
  },
};

/** Calls only Embedded refuses: its own API's, its fields' and those its placement decides. */
const EMBEDDED: Readonly<Record<string, Mistake>> = {
  "patch of a deleted row's text": (ctx, { lost }) => call(ctx, "db.patch", lost, { plain: "x" }),
  "insert of a null text": (ctx) => call(ctx, "db.insert", "notes", { ...noted, plain: null }),
  "insert lacking a text": (ctx) =>
    call(ctx, "db.insert", "notes", { body: noted.body, doc: noted.doc }),
  "insert of a text's type": (ctx) => call(ctx, "db.insert", "notes", { ...noted, plain: 1 }),
  "patch of a null text": (ctx, { note }) => call(ctx, "db.patch", note, { plain: null }),
  "patch removing a text": (ctx, { note }) => call(ctx, "db.patch", note, { plain: undefined }),
  "patch of a text's type": (ctx, { note }) => call(ctx, "db.patch", note, { plain: 1 }),
  "patch of an object's member": (ctx, { note }) =>
    call(ctx, "db.patch", note, { doc: { items: [{ n: "x" }] } }),
  "replace lacking a text": (ctx, { note }) =>
    call(ctx, "db.replace", note, { body: noted.body, doc: noted.doc }),
  "nested call of a missing function": (ctx) =>
    call(ctx, "runMutation", ref("mistakes:nowhere"), {}),
  "nested mutation of a device's": (ctx) =>
    call(ctx, "runMutation", ref("local/linear:strayWrite"), {}),
  "nested query of a device's": (ctx) => call(ctx, "runQuery", ref("local/linear:rows"), {}),
  "nested query past its limits": (ctx, { run }) =>
    call(ctx, "runQuery", ref("reads:any"), { run }, { transactionLimits: { documentsRead: 0 } }),
  "nested call of a negative limit": (ctx, { run }) =>
    call(ctx, "runQuery", ref("reads:any"), { run }, { transactionLimits: { documentsRead: -1 } }),
  "open over no array": (ctx) => call(ctx, "open", 1, () => 1),
};

export const MISTAKES = Object.entries({ ...CONVEX, ...EMBEDDED });

/** What a caught refusal is to its handler, but its stack. */
const told = (error: unknown): unknown => {
  const thrown = Object(error);
  const [message = ""] = String(thrown.message).split("\n    at ");
  return error instanceof ConvexError
    ? { convex: error.data, message }
    : error instanceof Error
      ? { plain: error.name, message, ...("data" in error ? { data: error.data } : {}) }
      : { thrown: String(error) };
};

/** `text` without each `embedded: ...` it lists: the column Embedded keeps on the deployment's rows,
 * which a schema's refusal prints with the rest of the row. */
const unmarked = (text: string): string => {
  const at = text.indexOf("embedded: ");
  if (at < 0) return text;
  let depth = 0;
  for (let end = at; end < text.length; end += 1) {
    const char = text.charAt(end);
    if (depth === 0 && char === ",") return unmarked(text.slice(0, at) + text.slice(end + 2));
    if ("({".includes(char)) depth += 1;
    if (")}".includes(char)) depth -= 1;
  }
  return text;
};

/** `told` with what differs by who writes it left out: each id by what it names, as the device and
 * the deployment name a row apart; the clock; and the deployment's own column. */
const named = (caught: unknown, given: Given): string =>
  Object.entries(given)
    .reduce((text, [key, id]) => text.replaceAll(id, `<${key}>`), unmarked(JSON.stringify(caught)))
    .replaceAll("mistakesPlain.js", "mistakes.js")
    .replaceAll(/\b[a-z]+\|[0-9a-f]+/g, "<new>")
    .replaceAll(/\b[0-9a-z]{31,37}\b/g, "<new>")
    .replaceAll(/(creation time|_creationTime:) [0-9.]+/g, "$1 <at>");

const caught = async (work: () => unknown): Promise<unknown> => {
  try {
    await work();
    return "returned";
  } catch (error) {
    return told(error);
  }
};

export const given = {
  run: v.string(),
  id: v.string(),
  gone: v.string(),
  note: v.string(),
  lost: v.string(),
};

/** A value past what Convex lets a function return. */
export const large = (): string => "x".repeat(17 * 1024 * 1024);

/** What the handler of mistake `at` caught, of its own call and of a nested one's by `nested`. */
export const both = async (
  ctx: object,
  at: number,
  nested: string,
  given: Given,
): Promise<string[]> => {
  const [, mistake] = MISTAKES[at] ?? [];
  if (mistake === undefined) throw new ConvexError(`no mistake ${at}`);
  const own = await caught(() => mistake(ctx, given));
  const called = await caught(() => call(ctx, "runMutation", ref(nested), { at, ...given }));
  return [named(own, given), named(called, given)];
};

export const make = async (ctx: object, at: number, given: Given): Promise<null> => {
  await MISTAKES[at]?.[1](ctx, given);
  return null;
};
