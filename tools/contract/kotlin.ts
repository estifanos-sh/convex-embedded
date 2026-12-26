// The Kotlin side of the binding, `Wire.kt`: every declared type with its encoder and decoder, the
// core's `CoreInput` writer and `CoreEffect` reader, and the receiver table as `Calls` over a
// `Transport`. It is `typescript.ts` for a host that holds its values as Kotlin classes.
import type { Exchange, Expression, Fields, Operation, Shape } from "./model.ts";
import { camel, indented, pascal } from "./rust.ts";

/** Types are named in full: a variant that shares a type's name would otherwise shadow it. */
const WIRE = "sh.estifanos.convex.embedded.wire";
const TYPES: Record<string, string> = {
  bool: "Boolean",
  flag: "Boolean",
  u32: "Long",
  i64: "Long",
  bigint: "Long",
  f64: "Double",
  str: "String",
  text: "String",
  name: "String",
  value: `${WIRE}.Value`,
  encoded: `${WIRE}.Value`,
  bytes: "ByteArray",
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
  value: "out.value({0})",
  encoded: "out.value({0})",
  bytes: "out.bytes({0})",
};
const READ: Record<string, string> = {
  bool: "input.bool()",
  flag: "input.bool()",
  u32: "input.u32()",
  i64: "input.i64()",
  bigint: "input.i64()",
  f64: "input.f64()",
  str: "input.str()",
  text: "input.str()",
  name: "input.str()",
  value: "input.value()",
  encoded: "input.value()",
  bytes: "input.bytes()",
};
const KEYWORDS = new Set([
  "as",
  "break",
  "class",
  "continue",
  "do",
  "else",
  "false",
  "for",
  "fun",
  "if",
  "in",
  "interface",
  "is",
  "null",
  "object",
  "package",
  "return",
  "super",
  "this",
  "throw",
  "true",
  "try",
  "typealias",
  "typeof",
  "val",
  "var",
  "when",
  "while",
]);

const optional = (expression: Expression): boolean =>
  expression.kind === "option" || expression.name === "flag";
const method = (path: string): string => path.split(".").at(-1) ?? path;
const quote = (text: string): string => JSON.stringify(text).replaceAll("$", "\\$");
const identifier = (name: string): string => (KEYWORDS.has(name) ? `\`${name}\`` : name);

/** The wire types the Android library's own API answers, which it and what they hold stay public. */
const PUBLIC = ["Paused", "KeysReport", "CallKind"];

export class Kotlin {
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
        return `${WIRE}.${expression.name}`;
      case "list":
        return `List<${this.type(expression.wrapped)}>`;
      case "map":
        return `Map<String, ${this.type(expression.wrapped)}>`;
      default:
        return `${this.type(expression.wrapped)}?`;
    }
  }

  /** A constructor parameter: an absent-allowed field defaults to absent, a flag to false. */
  parameter(name: string, expression: Expression): string {
    const field = identifier(name);
    if (expression.name === "flag") return `val ${field}: Boolean = false`;
    if (expression.kind === "option") return `val ${field}: ${this.type(expression)} = null`;
    return `val ${field}: ${this.type(expression)}`;
  }

  parameters(fields: Fields): string {
    return [...fields]
      .toSorted(([, left], [, right]) => Number(optional(left)) - Number(optional(right)))
      .map(([name, e]) => this.parameter(name, e))
      .join(", ");
  }

  /** The names of {@link PUBLIC} and of every type one of them holds. */
  private reached(): Set<string> {
    const shapes = new Map(this.binding.shapes.map((shape) => [shape.name, shape]));
    const found = new Set(PUBLIC);
    const reach = (expression: Expression): void => {
      if (expression.kind === "named") found.add(expression.name);
      else if (expression.kind !== "scalar") reach(expression.wrapped);
    };
    for (const name of found) {
      const shape = shapes.get(name);
      if (shape?.kind === "struct") for (const [, held] of shape.fields) reach(held);
      if (shape?.kind === "union")
        for (const [, fields] of shape.variants) for (const [, held] of fields) reach(held);
    }
    return found;
  }

  declare(shape: Shape, open: boolean): string {
    const access = open ? "" : "internal ";
    switch (shape.kind) {
      case "struct":
        return `${access}data class ${shape.name}(${this.parameters(shape.fields)})\n\n`;
      case "union": {
        const variants = shape.variants
          .map(([name, fields]) =>
            fields.length === 0
              ? `  data object ${pascal(name)} : ${shape.name}`
              : `  data class ${pascal(name)}(${this.parameters(fields)}) : ${shape.name}`,
          )
          .join("\n");
        return `${access}sealed interface ${shape.name} {\n${variants}\n}\n\n`;
      }
      default: {
        const entries = shape.values
          .map((value) => `  ${pascal(value)}(${quote(value)})`)
          .join(",\n");
        return (
          `${access}enum class ${shape.name}(val text: String) {\n${entries};\n\n` +
          `  companion object {\n    fun decode(text: String): ${shape.name}? = entries.firstOrNull { it.text == text }\n  }\n}\n\n`
        );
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
        return `write${expression.name}(out, ${value})`;
      case "list":
        return `out.list(${value}) { ${item} -> ${this.write(expression.wrapped, item, depth + 1)} }`;
      case "map":
        return `out.map(${value}) { ${item} -> ${this.write(expression.wrapped, item, depth + 1)} }`;
      default: {
        const held = `o${depth}`;
        return `out.option(${value}) { ${held} -> ${this.write(expression.wrapped, held, depth + 1)} }`;
      }
    }
  }

  /** The expression reading one value from `input`. */
  read(expression: Expression): string {
    switch (expression.kind) {
      case "scalar":
        return READ[expression.name];
      case "named":
        return `read${expression.name}(input)`;
      case "list":
        return `input.list { ${this.read(expression.wrapped)} }`;
      case "map":
        return `input.map { ${this.read(expression.wrapped)} }`;
      default:
        return `input.option { ${this.read(expression.wrapped)} }`;
    }
  }

  /** The statements reading `fields` in order, then `build` over them. */
  build(fields: Fields, build: string): string {
    const lines = fields.map(([name, e]) => `val f_${name} = ${this.read(e)}`);
    const args = fields.map(([name]) => `${identifier(name)} = f_${name}`).join(", ");
    return `${lines.join("\n")}\nreturn ${build}(${args})`;
  }

  /** `shape`'s writer and reader, each only when the binding needs it. */
  codec(shape: Shape, writes: boolean, reads: boolean): string {
    const name = shape.name;
    const out: string[] = [];
    if (writes) {
      let body: string;
      switch (shape.kind) {
        case "struct":
          body = shape.fields
            .map(([field, e]) => this.write(e, `value.${identifier(field)}`))
            .join("\n");
          break;
        case "union": {
          const cases = shape.variants
            .map(([variant, fields], index) => {
              const label = `is ${name}.${pascal(variant)}`;
              const lines = [
                `out.u32(${index}L)`,
                ...fields.map(([field, e]) => this.write(e, `value.${identifier(field)}`)),
              ];
              return `${label} -> {\n${lines.join("\n")}\n}`;
            })
            .join("\n");
          body = `when (value) {\n${cases}\n}`;
          break;
        }
        default:
          body = `out.u32(value.ordinal.toLong())`;
      }
      out.push(`internal fun write${name}(out: Writer, value: ${name}) {\n${body}\n}\n\n`);
    }
    if (reads) {
      let body: string;
      switch (shape.kind) {
        case "struct":
          body = this.build(shape.fields, name);
          break;
        case "union": {
          const last = shape.variants.length - 1;
          const cases = shape.variants
            .map(([variant, fields], index) => {
              const label = index === last ? "else" : String(index);
              const made = `${name}.${pascal(variant)}`;
              const inner =
                fields.length === 0
                  ? `${made}`
                  : `${this.build(fields, made).replace("\nreturn ", "\n")}`;
              return `${label} -> {\n${inner}\n}`;
            })
            .join("\n");
          body = `return when (input.tag(${shape.variants.length})) {\n${cases}\n}`;
          break;
        }
        default: {
          const last = shape.values.length - 1;
          const cases = shape.values
            .map(
              (value, index) =>
                `${index === last ? "else" : String(index)} -> ${name}.${pascal(value)}`,
            )
            .join("\n");
          body = `return when (input.tag(${shape.values.length})) {\n${cases}\n}`;
        }
      }
      out.push(`internal fun read${name}(input: Reader): ${name} {\n${body}\n}\n\n`);
    }
    return out.join("");
  }

  /** The core's codec as its host loop uses it: an input written, an effect read. */
  core(): string {
    const { input, effect } = this.binding.core;
    const parts: string[] = [];
    if (input !== undefined) {
      parts.push(
        "/** Appends one input to the inputs `Core::exchange` takes in order. */\n" +
          `internal fun writeInput(out: Writer, value: ${this.type(input)}) {\n${this.write(input, "value")}\n}\n\n`,
      );
    }
    if (effect !== undefined) {
      parts.push(
        "/** Reads the next of the effects `Core::exchange` answered. */\n" +
          `internal fun readEffect(input: Reader): ${this.type(effect)} {\nreturn ${this.read(effect)}\n}\n\n`,
      );
    }
    return parts.join("");
  }

  private params(args: Fields): string {
    return args.map(([name, e]) => `${identifier(name)}: ${this.type(e)}`).join(", ");
  }

  signature(operation: Operation): string {
    const returns = operation.returns === undefined ? "" : `: ${this.type(operation.returns)}`;
    return `suspend fun ${method(operation.path)}(${this.params(operation.args)})${returns}`;
  }

  /** One function per operation writing its number and its arguments. */
  requests(): string {
    return this.binding.operations
      .map((op, number) => {
        const params = [
          "out: Writer",
          ...op.args.map(([name, e]) => `${identifier(name)}: ${this.type(e)}`),
        ];
        const body = op.args.map(([name, e]) => this.write(e, identifier(name))).join("\n");
        return (
          `internal fun request${pascal(op.path)}(${params.join(", ")}) {\n` +
          `out.u32(${number}L)\n${body}${body === "" ? "" : "\n"}}\n\n`
        );
      })
      .join("");
  }

  implementation(operation: Operation): string {
    const names = ["out", ...operation.args.map(([name]) => identifier(name))].join(", ");
    const read =
      operation.returns === undefined ? "{ }" : `{ input -> ${this.read(operation.returns)} }`;
    return (
      `${this.signature(operation)} {\n` +
      `val out = Writer()\nrequest${pascal(operation.path)}(${names})\n` +
      `return Reply.read(transport.call(out.finish()), ${read})\n}\n`
    );
  }

  receiver(receiver: string, operations: Operation[]): string {
    const bodies = operations.map((op) => this.implementation(op)).join("\n");
    return `internal class ${pascal(receiver)}Calls internal constructor(private val transport: Transport) {\n${bodies}}\n\n`;
  }

  table(): string {
    const { root, receivers } = this.binding;
    const nouns = [...receivers.keys()];
    const members = nouns
      .map((name) => `val ${camel(name)} = ${pascal(name)}Calls(transport)\n`)
      .join("");
    const bodies = root.map((op) => this.implementation(op)).join("\n");
    return (
      [...receivers].map(([name, ops]) => this.receiver(name, ops)).join("") +
      "/** The receiver table over any transport: each call encoded, sent, answered. */\n" +
      `internal class Calls(private val transport: Transport) {\n${members}\n${bodies}}\n`
    );
  }

  source(): string {
    const { shapes } = this.binding;
    const open = this.reached();
    return indented(
      this.header +
        '@file:Suppress("ArrayInDataClass", "unused", "RedundantVisibilityModifier")\n\n' +
        "package sh.estifanos.convex.embedded.wire\n\n" +
        shapes.map((shape) => this.declare(shape, open.has(shape.name))).join("") +
        shapes.map((shape) => this.codec(shape, true, true)).join("") +
        this.core() +
        this.requests() +
        this.table(),
    );
  }

  /** The reserved declared constants as Kotlin objects. */
  static limits(header: string, declared: Record<string, number>): string {
    const constants = (values: Record<string, number>): string =>
      Object.entries(values)
        .map(([name, value]) => `  const val ${name}: Long = ${value}L\n`)
        .join("");
    return (
      `${header}package sh.estifanos.convex.embedded.wire\n\n` +
      `internal object Limits {\n${constants(declared)}}\n`
    );
  }

  /** `EmbeddedErrorCode`: the codes a failure of the client carries, one constant each. */
  static codes(declared: Record<string, string>): string {
    const constants = Object.entries(declared)
      .map(
        ([code, about]) =>
          `    /** ${about}. */\n    ${code.replace(/^EMBEDDED_/, "")}(${JSON.stringify(code)}),\n`,
      )
      .join("");
    return (
      "// Generated by tools/generate.ts. Do not edit.\n" +
      "package sh.estifanos.convex.embedded\n\n" +
      "/**\n" +
      " * A stable machine-readable code of a failure of the client, as a [ConvexError]'s data names it\n" +
      " * ([EmbeddedErrorCode.Companion.decode]) and Convex Embedded's errors reference lists it. Branch\n" +
      " * on it, never on the message.\n" +
      " */\n" +
      `enum class EmbeddedErrorCode(val code: String) {\n${constants.replace(/,\n$/, ";\n")}\n` +
      "    companion object {\n" +
      "        /** The constant whose [code] is `code`, or [INVARIANT]: the core answers no other. */\n" +
      "        fun of(code: String): EmbeddedErrorCode = entries.firstOrNull { it.code == code } ?: INVARIANT\n" +
      "    }\n" +
      "}\n"
    );
  }

  static contract(header: string, ids: { wire: string; storage: string; host: string }): string {
    return (
      `${header}package sh.estifanos.convex.embedded.wire\n\n` +
      "internal object Contract {\n" +
      `  const val BRIDGE: String = ${ids.host}\n` +
      `  const val WIRE: String = ${ids.wire}\n` +
      `  const val STORAGE: String = ${ids.storage}\n` +
      "}\n"
    );
  }
}
