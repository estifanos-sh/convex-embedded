// The TypeScript side of the binding, `src/storage/call.ts`, and of each declared record codec:
// every declared type with its encoder and decoder; the receiver table as `NativeBinding` and its
// receivers, answered over a `Transport` by `CallBinding`; the host's operations as
// `HostHandler`, answered by `HostCalls`.
import type { Binding, Expression, Fields, Operation, Shape } from "./binding.ts";
import { pascal } from "./rust.ts";

const TYPES: Record<string, string> = {
  bool: "boolean",
  flag: "boolean",
  u32: "number",
  i64: "number",
  bigint: "bigint",
  f64: "number",
  str: "string",
  value: "ConvexValue",
  document: "ConvexValue",
  bytes: "Uint8Array",
  records: "Uint8Array",
};
const WRITE: Record<string, string> = {
  bool: "out.bool({0});",
  flag: "out.bool({0} === true);",
  u32: "out.u32({0});",
  i64: "out.i64({0});",
  bigint: "out.bigint({0});",
  f64: "out.f64({0});",
  str: "out.str({0});",
  value: "out.value({0});",
  document: "out.value({0});",
  bytes: "out.bytes({0});",
  records: "out.bytes({0});",
};
const READ: Record<string, string> = {
  bool: "input.bool()",
  flag: "input.bool()",
  u32: "input.u32()",
  i64: "input.i64()",
  bigint: "input.bigint()",
  f64: "input.f64()",
  str: "input.str()",
  value: "input.value()",
  document: "input.value()",
  bytes: "input.bytes()",
  records: "input.bytes()",
};
const TRANSPORT = `
/**
 * How a call reaches an artifact: its encoded request, answered by its encoded reply. A call
 * whose last argument is bytes ends its request at their length and hands them apart as \`tail\`,
 * which follows the request on the wire: the transport moves them once, into wherever the
 * artifact reads the call, rather than into the request first.
 */
export interface Transport {
  call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array>;
  callSync(request: Uint8Array, tail?: Uint8Array): Uint8Array;
  close(): Promise<void>;
}
`;
const HOST_CALLS = (cases: string): string => `
/** The host's side of the calls the artifact makes to it. */
export class HostCalls {
  constructor(private readonly handler: HostHandler) {}

  /** The reply to one encoded host call; a failure answers as its message. */
  async answer(request: Uint8Array): Promise<Uint8Array> {
    try {
      return await this.dispatch(request);
    } catch (error) {
      return Writer.failure(error);
    }
  }

  private async dispatch(request: Uint8Array): Promise<Uint8Array> {
    const handler = this.handler;
    const input = new Reader(request);
    switch (input.u32()) {
${cases}
      default:
        return input.refuse("a declared host operation");
    }
  }
}
`;
const IMPORTS =
  'import { Reader } from "../lib/reader";\nimport { Writer } from "../lib/writer";\n';
const VALUES = 'import type { Value as ConvexValue } from "convex/values";\n\n';

/** Whether an option holds a Convex value, whose `null` is present, not absent. */
const valued = (expression: Expression): boolean =>
  expression.wrapped.kind === "scalar" && expression.wrapped.name === "value";
const optional = (expression: Expression): boolean =>
  expression.kind === "option" || expression.name === "flag";
const present = (expression: Expression): Expression =>
  expression.kind === "option" ? expression.wrapped : expression;
const method = (path: string): string => path.split(".").at(-1) ?? path;
const quote = (text: string): string => JSON.stringify(text);

export class TypeScript {
  readonly binding: Binding;
  readonly header: string;

  constructor(binding: Binding, header: string) {
    this.binding = binding;
    this.header = header;
  }

  type(expression: Expression, argument = false): string {
    switch (expression.kind) {
      case "scalar":
        return TYPES[expression.name];
      case "named":
        return expression.name;
      case "list": {
        let inner = this.type(expression.wrapped, argument);
        inner = inner.includes(" ") ? `(${inner})` : inner;
        return argument ? `readonly ${inner}[]` : `${inner}[]`;
      }
      case "map":
        return `Record<string, ${this.type(expression.wrapped, argument)}>`;
      default:
        return `${this.type(expression.wrapped, argument)} | ${valued(expression) ? "undefined" : "null"}`;
    }
  }

  member(name: string, expression: Expression): string {
    if (optional(expression)) return `${name}?: ${this.type(present(expression))}`;
    return `${name}: ${this.type(expression)}`;
  }

  object(fields: Fields, head: string[] = []): string {
    return [...head, ...fields.map(([name, e]) => this.member(name, e))].join("; ");
  }

  declare(shape: Shape): string {
    switch (shape.kind) {
      case "struct":
        return `export interface ${shape.name} { ${this.object(shape.fields)} }\n`;
      case "union": {
        const variants = shape.variants
          .map(([name, fields]) => `{ ${this.object(fields, [`${shape.tag}: ${quote(name)}`])} }`)
          .join(" | ");
        return `export type ${shape.name} = ${variants};\n`;
      }
      default:
        return `export type ${shape.name} = ${shape.values.map(quote).join(" | ")};\n`;
    }
  }

  /** The statements encoding `value`, an expression of the expression's type. */
  write(expression: Expression, value: string, depth = 0): string {
    const item = `v${depth}`;
    switch (expression.kind) {
      case "scalar":
        return WRITE[expression.name].replace("{0}", value);
      case "named":
        return `write${expression.name}(out, ${value});`;
      case "list": {
        const inner = this.write(expression.wrapped, item, depth + 1);
        return `out.count(${value}.length);\nfor (const ${item} of ${value}) { ${inner} }`;
      }
      case "map": {
        const inner = this.write(expression.wrapped, item, depth + 1);
        return `out.map(${value}, (${item}) => { ${inner} });`;
      }
      default: {
        const inner = this.write(expression.wrapped, value, depth);
        const absent = valued(expression)
          ? `${value} === undefined`
          : `${value} === undefined || ${value} === null`;
        return `if (${absent}) out.byte(0);\nelse { out.byte(1); ${inner} }`;
      }
    }
  }

  /** The expression reading one value from `input`; an absent option is `absent`. */
  read(expression: Expression, absent = "null"): string {
    switch (expression.kind) {
      case "scalar":
        return READ[expression.name];
      case "named":
        return `read${expression.name}(input)`;
      case "list":
      case "map":
        return `input.${expression.kind}(() => ${this.read(expression.wrapped)})`;
      default:
        return `input.bool() ? ${this.read(expression.wrapped)} : ${valued(expression) ? "undefined" : absent}`;
    }
  }

  /** The statements reading `fields` into `result`, leaving out absent options. */
  build(fields: Fields, typed: string, head = ""): string {
    const lines = fields.map(([name, e]) => `const $${name} = ${this.read(e, "undefined")};`);
    const required = [
      ...(head ? [head] : []),
      ...fields.filter(([, e]) => !optional(e)).map(([name]) => `${name}: $${name}`),
    ];
    lines.push(`const result: ${typed} = { ${required.join(", ")} };`);
    lines.push(
      ...fields
        .filter(([, e]) => e.kind === "option")
        .map(([name]) => `if ($${name} !== undefined) result.${name} = $${name};`),
    );
    lines.push(
      ...fields
        .filter(([, e]) => e.name === "flag")
        .map(([name]) => `if ($${name}) result.${name} = true;`),
    );
    lines.push("return result;");
    return lines.join("\n");
  }

  /** `shape`'s writer and reader, each only when the binding needs it. */
  codec(shape: Shape, writes = true, reads = true): string {
    const name = shape.name;
    const writer = `function write${name}(out: Writer, value: ${name}): void {\n`;
    const reader = `function read${name}(input: Reader): ${name} {\n`;
    let write: string;
    let read: string;
    switch (shape.kind) {
      case "struct": {
        const body = shape.fields.map(([field, e]) => this.write(e, `value.${field}`)).join("\n");
        write = `${writer}${body}\n}\n`;
        read = `${reader}${this.build(shape.fields, name)}\n}\n`;
        break;
      }
      case "union": {
        const cases = shape.variants
          .map(
            ([variant, fields], index) =>
              `case ${quote(variant)}:\nout.u32(${index});\n` +
              fields.map(([field, e]) => this.write(e, `value.${field}`)).join("\n") +
              "\nreturn;",
          )
          .join("\n");
        write = `${writer}switch (value.${shape.tag}) {\n${cases}\n}\n}\n`;
        read =
          `${reader}switch (input.tag(${shape.variants.length})) ` +
          `{\n${this.cases(shape)}\n}\n}\n`;
        break;
      }
      default: {
        const cases = shape.values
          .map((value, index) => `case ${quote(value)}: out.u32(${index}); return;`)
          .join("\n");
        const tags = shape.values
          .slice(0, -1)
          .map((value, index) => `case ${index}: return ${quote(value)};`)
          .join("\n");
        write = `${writer}switch (value) {\n${cases}\n}\n}\n`;
        read =
          `${reader}switch (input.tag(${shape.values.length})) {\n${tags}\n` +
          `default: return ${quote(shape.values[shape.values.length - 1])};\n}\n}\n`;
      }
    }
    return (writes ? write : "") + (reads ? read : "");
  }

  cases(shape: Shape): string {
    const last = shape.variants.length - 1;
    return shape.variants
      .map(([variant, fields], index) => {
        const label = index === last ? "default" : `case ${index}`;
        const tag = quote(variant);
        const typed = `Extract<${shape.name}, { ${shape.tag}: ${tag} }>`;
        return `${label}: {\n${this.build(fields, typed, `${shape.tag}: ${tag}`)}\n}`;
      })
      .join("\n");
  }

  /** The core's codec as its host loop uses it: an input written, an effect read. */
  core(): string {
    const { input, effect } = this.binding.core;
    const parts: string[] = [];
    if (input !== undefined) {
      parts.push(
        "/** Appends one input to the inputs `Core::exchange` takes in order. */\n" +
          `export function writeInput(out: Writer, value: ${this.type(input)}): void {\n` +
          `${this.write(input, "value")}\n}\n`,
      );
    }
    if (effect !== undefined) {
      parts.push(
        "/** Reads the next of the effects `Core::exchange` answered. */\n" +
          `export function readEffect(input: Reader): ${this.type(effect)} {\n` +
          `return ${this.read(effect)};\n}\n`,
      );
    }
    return parts.length === 0 ? "" : `${parts.join("\n")}\n`;
  }

  /** A signature's parameters: trailing absent-allowed ones are optional. */
  parameters(args: Fields): string[] {
    const params: string[] = [];
    let trailing = true;
    for (const [name, expression] of args.toReversed()) {
      const shown = this.type(present(expression), true);
      if (optional(expression) && trailing) {
        params.push(`${name}?: ${shown}`);
        continue;
      }
      trailing = false;
      params.push(
        optional(expression)
          ? `${name}: ${shown} | undefined`
          : `${name}: ${this.type(expression, true)}`,
      );
    }
    return params.toReversed();
  }

  signature(operation: Operation): string {
    return `${method(operation.path)}(${this.parameters(operation.args).join(", ")})`;
  }

  returns(operation: Operation): string {
    const value = operation.returns === undefined ? "void" : this.type(operation.returns);
    return operation.mode === "sync" ? value : `Promise<${value}>`;
  }

  /** The last argument when it is bytes, which the call hands its transport apart. */
  static tail(operation: Operation): string | undefined {
    const last = operation.args.at(-1);
    if (last === undefined) return undefined;
    const [name, expression] = last;
    return expression.kind === "scalar" && expression.name === "bytes" ? name : undefined;
  }

  /** One function per operation writing its number and its arguments; a tail as its length. */
  requests(): string {
    return this.binding.operations
      .map(
        (op, number) =>
          `function request${pascal(op.path)}` +
          `(${["out: Writer", ...this.parameters(op.args)].join(", ")}): void {\n` +
          `out.u32(${number});\n` +
          op.args
            .map(([name, e]) =>
              name === TypeScript.tail(op) ? `out.count(${name}.length);` : this.write(e, name),
            )
            .join("\n") +
          "\n}\n",
      )
      .join("");
  }

  implementation(operation: Operation): string {
    const names = ["out", ...operation.args.map(([name]) => name)].join(", ");
    const read =
      operation.returns === undefined
        ? "() => undefined"
        : `(input) => ${this.read(operation.returns)}`;
    const sync = operation.mode === "sync";
    const reply = sync ? "this.transport.callSync" : "await this.transport.call";
    const tail = TypeScript.tail(operation);
    const request = tail === undefined ? "out.finish()" : `out.finish(), ${tail}`;
    return (
      `${sync ? "" : "async "}${this.signature(operation)}: ${this.returns(operation)} {\n` +
      `const out = new Writer();\nrequest${pascal(operation.path)}(${names});\n` +
      `return Reader.reply(${reply}(${request}), ${read});\n}\n`
    );
  }

  receiver(receiver: string, operations: Operation[]): string {
    const native = `Native${pascal(receiver)}`;
    const methods = operations
      .map((op) => `${this.signature(op)}: ${this.returns(op)};\n`)
      .join("");
    const bodies = operations.map((op) => this.implementation(op)).join("");
    return (
      `export interface ${native} {\n${methods}}\n\n` +
      `class ${pascal(receiver)}Calls implements ${native} {\n` +
      `constructor(private readonly transport: Transport) {}\n${bodies}}\n\n`
    );
  }

  table(): string {
    const grouped = new Map<string, Operation[]>();
    for (const operation of this.binding.operations) {
      const receiver = operation.path.includes(".") ? operation.path.split(".")[0] : "";
      grouped.set(receiver, [...(grouped.get(receiver) ?? []), operation]);
    }
    const root = grouped.get("") ?? [];
    grouped.delete("");
    const nouns = [...grouped.keys()];
    const receivers = [...grouped].map(([name, ops]) => this.receiver(name, ops)).join("");
    const top = root.map((op) => `${this.signature(op)}: ${this.returns(op)};\n`).join("");
    const listed = nouns.map((name) => `${name}(): Native${pascal(name)};\n`).join("");
    const makers = nouns
      .map(
        (name) =>
          `${name}(): Native${pascal(name)} {\n` +
          `return new ${pascal(name)}Calls(this.transport);\n}\n`,
      )
      .join("");
    const bodies = root.map((op) => this.implementation(op)).join("");
    return (
      receivers +
      "/** The receiver table an artifact answers: one receiver per port noun. */\n" +
      `export interface NativeBinding {\n${top}close(): Promise<void>;\n${listed}}\n\n` +
      "/** The receiver table over any transport: each call encoded, sent, answered. */\n" +
      "export class CallBinding implements NativeBinding {\n" +
      `constructor(private readonly transport: Transport) {}\n${bodies}` +
      "close(): Promise<void> {\nreturn this.transport.close();\n}\n" +
      `${makers}}\n`
    );
  }

  dispatch(number: number, operation: Operation): string {
    const reads = operation.args
      .map(([n, e]) => `const $${n} = ${this.read(e, "undefined")};\n`)
      .join("");
    const call = `handler.${operation.path}(${operation.args.map(([name]) => `$${name}`).join(", ")})`;
    const answer =
      operation.returns === undefined
        ? `await ${call};\nreturn Writer.done();`
        : `return Writer.reply(await ${call}, (out, value) => { ${this.write(operation.returns, "value")} });`;
    return `case ${number}: {\n${reads}input.finish();\n${answer}\n}`;
  }

  host(): string {
    const methods = this.binding.host
      .map((op) => `${this.signature(op)}: ${this.returns(op)};\n`)
      .join("");
    const cases = this.binding.host.map((op, number) => this.dispatch(number, op)).join("\n");
    return (
      "/** What answers the artifact's calls to its host. */\n" +
      `export interface HostHandler {\n${methods}}\n` +
      HOST_CALLS(cases)
    );
  }

  source(): string {
    const { shapes } = this.binding;
    const written = this.binding.reached(this.binding.inputs);
    const read = this.binding.reached(this.binding.effects);
    return (
      this.header +
      VALUES +
      IMPORTS +
      `${TRANSPORT}\n` +
      shapes.map((shape) => this.declare(shape)).join("") +
      "\n" +
      shapes
        .map((shape) => this.codec(shape, written.has(shape.name), read.has(shape.name)))
        .join("") +
      "\n" +
      this.core() +
      this.requests() +
      "\n" +
      this.table() +
      "\n" +
      this.host()
    );
  }

  /**
   * A declared record's codec module: its types, and its `root` read. The artifact alone writes
   * a record (a push is authored by the store's run, `crates/storage/src/store/run.rs`).
   */
  record(root: string): string {
    const shapes = this.binding.shapes;
    const holds = this.binding.members.some((fields) =>
      fields.some(([, e]) => e.scalars.has("value")),
    );
    return (
      this.header +
      (holds ? VALUES : "") +
      'import { Reader } from "../lib/reader";\n\n' +
      shapes.map((shape) => this.declare(shape)).join("") +
      "\n" +
      shapes.map((shape) => this.codec(shape, false)).join("") +
      `\nexport function decode${root}(bytes: Uint8Array): ${root} {\n` +
      `const input = new Reader(bytes);\nconst value = read${root}(input);\n` +
      "input.finish();\nreturn value;\n}\n"
    );
  }
}
