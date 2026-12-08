// The Swift side of the binding, `Wire.swift`: every declared type with its encoder and decoder,
// the core's `CoreInput` writer and `CoreEffect` reader, and the receiver table as `Calls` over a
// `Transport`. It is `kotlin.ts` for a host that holds its values as Swift types, each nested in
// the `Wire` namespace so a declared name never shadows one of Foundation's or Combine's.
import type { Exchange, Expression, Fields, Operation, Shape } from "./binding.ts";
import { pascal } from "./rust.ts";

const TYPES: Record<string, string> = {
  bool: "Bool",
  flag: "Bool",
  u32: "UInt32",
  i64: "Int64",
  bigint: "Int64",
  f64: "Double",
  str: "String",
  text: "String",
  name: "String",
  value: "Value",
  encoded: "Value",
  bytes: "[UInt8]",
  records: "[UInt8]",
};
const WRITE: Record<string, string> = {
  bool: "out.bool({0})",
  flag: "out.bool({0})",
  u32: "out.u32({0})",
  i64: "out.i64({0})",
  bigint: "out.i64({0})",
  f64: "out.f64({0})",
  str: "out.str({0})",
  text: "out.str({0})",
  name: "out.str({0})",
  value: "try out.value({0})",
  encoded: "try out.value({0})",
  bytes: "out.bytes({0})",
  records: "out.bytes({0})",
};
const READ: Record<string, string> = {
  bool: "try input.bool()",
  flag: "try input.bool()",
  u32: "try input.u32()",
  i64: "try input.i64()",
  bigint: "try input.i64()",
  f64: "try input.f64()",
  str: "try input.str()",
  text: "try input.str()",
  name: "try input.str()",
  value: "try input.value()",
  encoded: "try input.value()",
  bytes: "try input.bytes()",
  records: "try input.bytes()",
};
const KEYWORDS = new Set([
  "Any",
  "Self",
  "Type",
  "any",
  "as",
  "associatedtype",
  "break",
  "case",
  "catch",
  "class",
  "continue",
  "default",
  "defer",
  "deinit",
  "do",
  "else",
  "enum",
  "extension",
  "fallthrough",
  "false",
  "fileprivate",
  "for",
  "func",
  "guard",
  "if",
  "import",
  "in",
  "init",
  "inout",
  "internal",
  "is",
  "let",
  "nil",
  "operator",
  "private",
  "protocol",
  "public",
  "repeat",
  "rethrows",
  "return",
  "self",
  "some",
  "static",
  "struct",
  "subscript",
  "super",
  "switch",
  "throw",
  "throws",
  "true",
  "try",
  "typealias",
  "var",
  "where",
  "while",
]);

const method = (path: string): string => path.split(".").at(-1) ?? path;
const camel = (name: string): string => name.slice(0, 1).toLowerCase() + name.slice(1);
const identifier = (name: string): string => (KEYWORDS.has(name) ? `\`${name}\`` : name);
const variant = (name: string): string => identifier(camel(pascal(name)));

/** The text with each line indented by the braces open at it, two spaces a level. */
const indented = (text: string): string => {
  let depth = 0;
  return text
    .split("\n")
    .map((line) => {
      const trimmed = line.trim();
      if (trimmed === "") return "";
      const opens = (trimmed.match(/\{/g) ?? []).length;
      const closes = (trimmed.match(/\}/g) ?? []).length;
      const level = trimmed.startsWith("}") ? depth - 1 : depth;
      depth += opens - closes;
      return `${"  ".repeat(Math.max(0, level))}${trimmed}`;
    })
    .join("\n");
};

export class Swift {
  readonly binding: Exchange;
  readonly header: string;

  constructor(binding: Exchange, header: string) {
    this.binding = binding;
    this.header = header;
  }

  type(expression: Expression): string {
    switch (expression.kind) {
      case "scalar":
        return TYPES[expression.name];
      case "named":
        return expression.name;
      case "list":
        return `[${this.type(expression.wrapped)}]`;
      case "map":
        return `[String: ${this.type(expression.wrapped)}]`;
      default:
        return `${this.type(expression.wrapped)}?`;
    }
  }

  /** A parameter: an absent-allowed field defaults to absent, a flag to false. */
  parameter(name: string, expression: Expression): string {
    const field = identifier(name);
    if (expression.name === "flag") return `${field}: Bool = false`;
    if (expression.kind === "option") return `${field}: ${this.type(expression)} = nil`;
    return `${field}: ${this.type(expression)}`;
  }

  /** Whether `shape` reaches itself through the shapes its fields name, which needs `indirect`. */
  recursive(shape: Shape): boolean {
    const byName = new Map(this.binding.shapes.map((each) => [each.name, each]));
    const seen = new Set<string>();
    const pending = [...shape.names];
    while (pending.length > 0) {
      const name = pending.pop() ?? "";
      if (name === shape.name) return true;
      if (seen.has(name)) continue;
      seen.add(name);
      pending.push(...(byName.get(name)?.names ?? []));
    }
    return false;
  }

  declare(shape: Shape): string {
    switch (shape.kind) {
      case "struct": {
        if (this.recursive(shape)) throw new Error(`${shape.name} holds itself by value`);
        const properties = shape.fields
          .map(([name, e]) => `var ${identifier(name)}: ${this.type(e)}`)
          .join("\n");
        const parameters = shape.fields.map(([name, e]) => this.parameter(name, e)).join(", ");
        const assigned = shape.fields
          .map(([name]) => `self.${identifier(name)} = ${identifier(name)}`)
          .join("\n");
        return (
          `struct ${shape.name} {\n${properties}\n\n` +
          `init(${parameters}) {\n${assigned}\n}\n}\n\n`
        );
      }
      case "union": {
        const cases = shape.variants
          .map(([name, fields]) =>
            fields.length === 0
              ? `case ${variant(name)}`
              : `case ${variant(name)}(${fields.map(([field, e]) => this.parameter(field, e)).join(", ")})`,
          )
          .join("\n");
        const indirect = this.recursive(shape) ? "indirect " : "";
        return `${indirect}enum ${shape.name} {\n${cases}\n}\n\n`;
      }
      default: {
        const cases = shape.values
          .map((value) => `case ${variant(value)} = ${JSON.stringify(value)}`)
          .join("\n");
        return `enum ${shape.name}: String {\n${cases}\n}\n\n`;
      }
    }
  }

  /** The statement encoding `value`, an expression of the expression's type. */
  write(expression: Expression, value: string, depth = 0): string {
    const item = `v${depth}`;
    switch (expression.kind) {
      case "scalar":
        return WRITE[expression.name].replace("{0}", value);
      case "named":
        return `try Wire.write${expression.name}(out, ${value})`;
      case "list":
        return `try out.list(${value}) { ${item} in ${this.write(expression.wrapped, item, depth + 1)} }`;
      case "map":
        return `try out.map(${value}) { ${item} in ${this.write(expression.wrapped, item, depth + 1)} }`;
      default: {
        const held = `o${depth}`;
        return `try out.option(${value}) { ${held} in ${this.write(expression.wrapped, held, depth + 1)} }`;
      }
    }
  }

  /** The expression reading one value from `input`. */
  read(expression: Expression): string {
    switch (expression.kind) {
      case "scalar":
        return READ[expression.name];
      case "named":
        return `try Wire.read${expression.name}(input)`;
      case "list":
        return `try input.list { ${this.read(expression.wrapped)} }`;
      case "map":
        return `try input.map { ${this.read(expression.wrapped)} }`;
      default:
        return `try input.option { ${this.read(expression.wrapped)} }`;
    }
  }

  /** The statements reading `fields` in order, then returning `build` over them. */
  build(fields: Fields, build: string): string {
    const lines = fields.map(([name, e]) => `let f_${name} = ${this.read(e)}`);
    const args = fields.map(([name]) => `${name}: f_${name}`).join(", ");
    return `${lines.join("\n")}\nreturn ${build}(${args})`;
  }

  /** `shape`'s writer and reader. */
  codec(shape: Shape): string {
    const name = shape.name;
    let writes: string;
    let reads: string;
    switch (shape.kind) {
      case "struct":
        writes = shape.fields
          .map(([field, e]) => this.write(e, `value.${identifier(field)}`))
          .join("\n");
        reads = this.build(shape.fields, name);
        break;
      case "union": {
        writes =
          "switch value {\n" +
          shape.variants
            .map(([each, fields], index) => {
              const bound =
                fields.length === 0
                  ? ""
                  : `(${fields.map(([field]) => `let f_${field}`).join(", ")})`;
              const lines = [
                `out.u32(${index})`,
                ...fields.map(([field, e]) => this.write(e, `f_${field}`)),
              ];
              return `case .${variant(each)}${bound}:\n${lines.join("\n")}`;
            })
            .join("\n") +
          "\n}";
        const last = shape.variants.length - 1;
        reads =
          `switch try input.tag(${shape.variants.length}) {\n` +
          shape.variants
            .map(([each, fields], index) => {
              const label = index === last ? "default:" : `case ${index}:`;
              const made = `.${variant(each)}`;
              return fields.length === 0
                ? `${label}\nreturn ${made}`
                : `${label}\n${this.build(fields, made)}`;
            })
            .join("\n") +
          "\n}";
        break;
      }
      default: {
        writes =
          "switch value {\n" +
          shape.values
            .map((value, index) => `case .${variant(value)}: out.u32(${index})`)
            .join("\n") +
          "\n}";
        const last = shape.values.length - 1;
        reads =
          `switch try input.tag(${shape.values.length}) {\n` +
          shape.values
            .map(
              (value, index) =>
                `${index === last ? "default:" : `case ${index}:`} return .${variant(value)}`,
            )
            .join("\n") +
          "\n}";
      }
    }
    return (
      `static func write${name}(_ out: Writer, _ value: ${name}) throws {\n${writes}\n}\n\n` +
      `static func read${name}(_ input: Reader) throws -> ${name} {\n${reads}\n}\n\n`
    );
  }

  /** The core's codec as its host loop uses it: an input written, an effect read. */
  core(): string {
    const { input, effect } = this.binding.core;
    const parts: string[] = [];
    if (input !== undefined) {
      parts.push(
        "/// Appends one input to the inputs `Core::exchange` takes in order.\n" +
          `static func writeInput(_ out: Writer, _ value: ${this.type(input)}) throws {\n${this.write(input, "value")}\n}\n\n`,
      );
    }
    if (effect !== undefined) {
      parts.push(
        "/// Reads the next of the effects `Core::exchange` answered.\n" +
          `static func readEffect(_ input: Reader) throws -> ${this.type(effect)} {\nreturn ${this.read(effect)}\n}\n\n`,
      );
    }
    return parts.join("");
  }

  /** One function per operation writing its number and its arguments. */
  requests(): string {
    return this.binding.operations
      .map((op, number) => {
        const params = [
          "_ out: Writer",
          ...op.args.map(([name, e]) => `${identifier(name)}: ${this.type(e)}`),
        ];
        const body = op.args.map(([name, e]) => this.write(e, identifier(name))).join("\n");
        return (
          `static func request${pascal(op.path)}(${params.join(", ")}) throws {\n` +
          `out.u32(${number})\n${body}${body === "" ? "" : "\n"}}\n\n`
        );
      })
      .join("");
  }

  implementation(operation: Operation): string {
    const params = operation.args
      .map(([name, e]) => `${identifier(name)}: ${this.type(e)}`)
      .join(", ");
    const returns = operation.returns === undefined ? "" : ` -> ${this.type(operation.returns)}`;
    const names = ["out", ...operation.args.map(([name]) => `${name}: ${identifier(name)}`)].join(
      ", ",
    );
    const read =
      operation.returns === undefined ? "{ _ in }" : `{ input in ${this.read(operation.returns)} }`;
    return (
      `func ${identifier(method(operation.path))}(${params}) async throws${returns} {\n` +
      `let out = Writer()\ntry Wire.request${pascal(operation.path)}(${names})\n` +
      `return try Reply.read(try await transport.call(out.finish()), ${read})\n}\n`
    );
  }

  receiver(receiver: string, operations: Operation[]): string {
    const bodies = operations.map((op) => this.implementation(op)).join("\n");
    return `struct ${pascal(receiver)}Calls {\nlet transport: Transport\n\n${bodies}}\n\n`;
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
    const members = nouns
      .map(
        (name) =>
          `var ${identifier(camel(name))}: ${pascal(name)}Calls { ${pascal(name)}Calls(transport: transport) }\n`,
      )
      .join("");
    const bodies = root.map((op) => this.implementation(op)).join("\n");
    return (
      receivers +
      "/// The receiver table over any transport: each call encoded, sent, answered.\n" +
      `struct Calls {\nlet transport: Transport\n\n${members}\n${bodies}}\n`
    );
  }

  source(): string {
    const { shapes } = this.binding;
    return indented(
      this.header +
        "extension Wire {\n" +
        shapes.map((shape) => this.declare(shape)).join("") +
        shapes.map((shape) => this.codec(shape)).join("") +
        this.core() +
        this.requests() +
        this.table() +
        "}\n",
    );
  }

  /** The reserved declared constants as Swift constants. */
  static limits(header: string, declared: Record<string, number>): string {
    const constants = Object.entries(declared)
      .map(([name, value]) => `    static let ${name}: Int = ${value}\n`)
      .join("");
    return `${header}extension Wire {\n  enum Limits {\n${constants}  }\n}\n`;
  }

  /** `EmbeddedErrorCode`: the codes a failure of the client carries, one case each. */
  static codes(header: string, declared: Record<string, string>): string {
    const name = (code: string): string => {
      const [first, ...rest] = code
        .replace(/^EMBEDDED_/, "")
        .toLowerCase()
        .split("_");
      return first + rest.map((word) => word[0].toUpperCase() + word.slice(1)).join("");
    };
    const cases = Object.entries(declared)
      .map(([code, about]) => `  /// ${about}.\n  case ${name(code)} = ${JSON.stringify(code)}\n`)
      .join("");
    return (
      `${header}/// A stable machine-readable code of a failure of the client (\`ClientError.EmbeddedError\`), as\n` +
      "/// Convex Embedded's errors reference lists it. Switch on it, never on the message.\n" +
      `public enum EmbeddedErrorCode: String, Sendable, Hashable, CaseIterable {\n${cases}}\n`
    );
  }

  static contract(header: string, ids: { wire: string; storage: string; host: string }): string {
    return (
      `${header}extension Wire {\n` +
      "  enum Contract {\n" +
      `    static let bridge = ${ids.host}\n` +
      `    static let wire = ${ids.wire}\n` +
      `    static let storage = ${ids.storage}\n` +
      "  }\n" +
      "}\n"
    );
  }
}
