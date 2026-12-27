// The TypeScript side of the binding, `src/storage/call.ts`, and of each declared record codec:
// every declared type with its encoder and decoder; the receiver table as `NativePort` and its
// receivers, answered over a `Transport` by `CallPort`.
import type { Exchange, Expression, Fields, Operation, Shape } from "./model.ts";
import { camel, pascal } from "./rust.ts";

const TYPES: Record<string, string> = {
  bool: "boolean",
  flag: "boolean",
  u32: "number",
  i64: "number",
  bigint: "bigint",
  f64: "number",
  str: "string",
  text: "string",
  name: "string",
  value: "ConvexValue",
  encoded: "ConvexValue",
  bytes: "Uint8Array",
  b16: "Uint8Array",
  b8: "Uint8Array",
  b12: "Uint8Array",
  b32: "Uint8Array",
  b48: "Uint8Array",
  b64: "Uint8Array",
  b112: "Uint8Array",
};
const WRITE: Record<string, string> = {
  bool: "out.bool({0});",
  flag: "out.bool({0} === true);",
  u32: "out.u32({0});",
  i64: "out.i64({0});",
  bigint: "out.bigint({0});",
  f64: "out.f64({0});",
  str: "out.str({0});",
  text: "out.str({0});",
  name: "out.str({0});",
  value: "out.value({0});",
  encoded: "out.value({0});",
  bytes: "out.bytes({0});",
  b16: "out.raw({0});",
  b8: "out.raw({0});",
  b12: "out.raw({0});",
  b32: "out.raw({0});",
  b48: "out.raw({0});",
  b64: "out.raw({0});",
  b112: "out.raw({0});",
};
const READ: Record<string, string> = {
  bool: "input.bool()",
  flag: "input.bool()",
  u32: "input.u32()",
  i64: "input.i64()",
  bigint: "input.bigint()",
  f64: "input.f64()",
  str: "input.str()",
  text: "input.str()",
  name: "input.name()",
  value: "input.value()",
  encoded: "input.value()",
  bytes: "input.bytes()",
  b16: "input.take(16)",
  b8: "input.take(8)",
  b12: "input.take(12)",
  b32: "input.take(32)",
  b48: "input.take(48)",
  b64: "input.take(64)",
  b112: "input.take(112)",
};
const VALIDATORS: Record<string, string> = {
  str: "v.string()",
  id: "v.string()",
  u32: "v.number()",
  bytes: "v.bytes()",
  bool: "v.boolean()",
  true: "v.literal(true)",
  strOrFalse: "v.union(v.literal(false), v.string())",
  u64: "v.number()",
  f64: "v.number()",
  i64: "v.int64()",
  value: "v.any()",
};
/** The writers the bundler calls itself: the schema a native host installs, written as the core reads it. */
const PUBLISHED = new Set(["Schema"]);

const TRANSPORT = `
/**
 * How a call reaches an artifact: its encoded request, answered by its encoded reply. A call
 * whose last argument is bytes ends its request at their length and hands them apart as \`tail\`,
 * which follows the request on the wire: the transport moves them once, into wherever the
 * artifact reads the call, rather than into the request first.
 */
export interface Transport {
  call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array>;
  close(): Promise<void>;
}
`;
const IMPORTS =
  'import { embeddedFailure } from "../lib/error";\nimport { Reader } from "../lib/reader";\nimport { Writer } from "../lib/writer";\n';
const REPLY = `
/** The answer a reply carries, read by \`read\`, or the failure it reports thrown. */
export function reply<T>(bytes: Uint8Array, read: (input: Reader) => T): T {
  const input = new Reader(bytes);
  if (input.tag(2) === 1) throw embeddedFailure(readFailure(input));
  const value = read(input);
  input.finish();
  return value;
}
`;
const VALUES = 'import type { Value as ConvexValue } from "convex/values";\n\n';

/** Whether an option holds a Convex value, whose `null` is present, not absent. */
const valued = (expression: Expression): boolean =>
  expression.wrapped.kind === "scalar" &&
  (expression.wrapped.name === "value" || expression.wrapped.name === "encoded");
const optional = (expression: Expression): boolean =>
  expression.kind === "option" || expression.name === "flag";
const present = (expression: Expression): Expression =>
  expression.kind === "option" ? expression.wrapped : expression;
const method = (path: string): string => path.split(".").at(-1) ?? path;
const quote = (text: string): string => JSON.stringify(text);

export class TypeScript {
  readonly binding: Exchange;
  readonly header: string;

  constructor(binding: Exchange, header: string) {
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

  validator(expression: Expression): string {
    switch (expression.kind) {
      case "scalar":
        return VALIDATORS[expression.name];
      case "named":
        return `${camel(expression.name)}Validator()`;
      case "list":
        return `v.array(${this.validator(expression.wrapped)})`;
      case "nullable":
        return `v.union(${this.validator(expression.wrapped)}, v.null())`;
      default:
        return `v.optional(${this.validator(expression.wrapped)})`;
    }
  }

  /** Each declared type's Convex validator, and the type of each of `roots`. */
  validators(roots: readonly string[]): string {
    const object = (fields: Fields, head = ""): string =>
      `v.object({${head}${fields.map(([name, e]) => `${name}: ${this.validator(e)},`).join("")}})`;
    const spelled = (shape: Shape): string => {
      switch (shape.kind) {
        case "struct":
          return object(shape.fields);
        case "union":
          return `v.union(${shape.variants
            .map(([name, fields]) =>
              object(fields, shape.tag === "" ? "" : `${shape.tag}: v.literal(${quote(name)}),`),
            )
            .join(",")})`;
        default:
          return `v.union(${shape.values.map((value) => `v.literal(${quote(value)})`).join(",")})`;
      }
    };
    const declared = this.binding.shapes.map(({ name }, at) => {
      const validator = `${camel(name)}Validator`;
      const type = roots.includes(name)
        ? `export type ${name} = Infer<ReturnType<typeof ${validator}>>;\n`
        : "";
      return `export const ${validator} = () => ${spelled(this.binding.shapes[at])};\n${type}`;
    });
    return `${this.header}import { type Infer, v } from "convex/values";\n\n${declared.join("\n")}`;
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

  /**
   * The statements answering `fields` read in wire order, leaving out absent options. A field is
   * held in a local only where an option comes before a required field.
   */
  build(fields: Fields, typed: string, head: string[] = []): string {
    const end = fields.findLastIndex(([, e]) => !optional(e)) + 1;
    const leading = fields.slice(0, end);
    const held = leading.some(([, e]) => optional(e));
    const literal = [
      ...head,
      ...leading
        .filter(([, e]) => !optional(e))
        .map(([name, e]) => `${name}: ${held ? `$${name}` : this.read(e, "undefined")}`),
    ];
    const object = `{ ${literal.join(", ")} }`;
    if (!fields.some(([, e]) => optional(e))) return `return ${object};`;
    const lines = held
      ? leading.map(([name, e]) => {
          const read = e.name === "flag" ? "input.bool() || undefined" : this.read(e, "undefined");
          return `const $${name} = ${read};`;
        })
      : [];
    lines.push(`const result: ${typed} = ${object};`);
    fields.forEach(([name, e], at) => {
      if (!optional(e)) return;
      if (at < end) lines.push(`if ($${name} !== undefined) result.${name} = $${name};`);
      else {
        const value = e.name === "flag" ? "true" : this.read(e.wrapped);
        lines.push(`if (input.bool()) result.${name} = ${value};`);
      }
    });
    lines.push("return result;");
    return lines.join("\n");
  }

  /** `shape`'s writer and reader, each only when the binding needs it. */
  codec(shape: Shape, writes = true, reads = true): string {
    const name = shape.name;
    const writer = `${PUBLISHED.has(name) ? "export " : ""}function write${name}(out: Writer, value: ${name}): void {\n`;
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
        return `${label}: {\n${this.build(fields, typed, [`${shape.tag}: ${tag}`])}\n}`;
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
    return `Promise<${value}>`;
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
    const tail = TypeScript.tail(operation);
    const request = tail === undefined ? "out.finish()" : `out.finish(), ${tail}`;
    return (
      `async ${this.signature(operation)}: ${this.returns(operation)} {\n` +
      `const out = new Writer();\nrequest${pascal(operation.path)}(${names});\n` +
      `return reply(await this.transport.call(${request}), ${read});\n}\n`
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
    const { root, receivers } = this.binding;
    const nouns = [...receivers.keys()];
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
      [...receivers].map(([name, ops]) => this.receiver(name, ops)).join("") +
      "/** The receiver table an artifact answers: one receiver per port noun. */\n" +
      `export interface NativePort {\n${top}close(): Promise<void>;\n${listed}}\n\n` +
      "/** The receiver table over any transport: each call encoded, sent, answered. */\n" +
      "export class CallPort implements NativePort {\n" +
      `constructor(private readonly transport: Transport) {}\n${bodies}` +
      "close(): Promise<void> {\nreturn this.transport.close();\n}\n" +
      `${makers}}\n`
    );
  }

  /**
   * A declared record's codec module: its types, and each shape's writer and reader exported, a
   * fixed-width field a view of the bytes it was read from.
   */
  record(): string {
    const { shapes } = this.binding;
    const exported = (source: string): string => source.replace(/^function /gm, "export function ");
    return (
      this.header +
      'import { Reader } from "./reader";\nimport { Writer } from "./writer";\n\n' +
      shapes.map((shape) => this.declare(shape)).join("") +
      "\n" +
      shapes.map((shape) => exported(this.codec(shape))).join("")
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
      REPLY +
      "\n" +
      this.table()
    );
  }
}
