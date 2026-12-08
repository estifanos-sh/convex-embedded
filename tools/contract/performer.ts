// React Native's side of the performer, `packages/platforms/react-native/cpp/ConvexEmbeddedPerformed.hpp`: the
// types the effects `BINDING_DECLARATION.performer` names hold, a `Performer` with one function
// per effect, `perform`, which reads the reply the host library hands a platform and calls it once
// per effect in order, and one writer per completion, encoding it as the `CoreInput` `cem_give`
// takes. Every host reads and writes the same encoding; this is that encoding for C++, over
// `ConvexEmbeddedCodec.hpp`.
import type { Exchange, Expression, Fields, Shape } from "./binding.ts";
import { pascal } from "./rust.ts";

const TYPES: Record<string, string> = {
  bool: "bool",
  flag: "bool",
  u32: "uint32_t",
  i64: "int64_t",
  bigint: "int64_t",
  f64: "double",
  str: "std::string",
  text: "std::string",
  bytes: "std::vector<uint8_t>",
};
const CODEC: Record<string, string> = {
  bool: "boolean",
  flag: "boolean",
  u32: "u32",
  i64: "i64",
  bigint: "i64",
  f64: "f64",
  str: "str",
  text: "str",
  bytes: "bytes",
};
const HELD = new Set(["str", "text", "bytes"]);

const camel = (name: string): string =>
  name.replace(/_([a-z])/g, (_, letter: string) => letter.toUpperCase());

type Variant = [name: string, tag: number, fields: Fields];

export class Performer {
  readonly #binding: Exchange;
  readonly #header: string;
  readonly #shapes: Map<string, Shape>;

  constructor(binding: Exchange, header: string) {
    this.#binding = binding;
    this.#header = header;
    this.#shapes = new Map(binding.shapes.map((shape) => [shape.name, shape]));
  }

  #shape(name: string): Shape {
    const shape = this.#shapes.get(name);
    if (shape === undefined) throw new Error(`the performer names no declared ${name}`);
    return shape;
  }

  /** The variants `names` of the union `root` names, each with its tag. */
  #variants(root: Expression | undefined, names: string[]): Variant[] {
    const variants = root === undefined ? [] : this.#shape(root.name).variants;
    return names.map((name) => {
      const at = variants.findIndex(([variant]) => variant === name);
      if (at < 0) throw new Error(`the core declares no ${name}`);
      return [name, at, variants[at][1]];
    });
  }

  #type(expression: Expression): string {
    if (expression.kind === "scalar") {
      const type = TYPES[expression.name];
      if (type === undefined) throw new Error(`the performer cannot hold a ${expression.name}`);
      return type;
    }
    if (expression.kind === "named") return expression.name;
    if (expression.kind === "option") return `std::optional<${this.#type(expression.wrapped)}>`;
    if (expression.kind === "list") return `std::vector<${this.#type(expression.wrapped)}>`;
    throw new Error(`the performer cannot hold a ${expression.kind}`);
  }

  #read(expression: Expression): string {
    if (expression.kind === "scalar") return `in.${CODEC[expression.name]}()`;
    if (expression.kind === "named") return `read${expression.name}(in)`;
    const type = this.#type(expression);
    const inner = this.#read(expression.wrapped);
    if (expression.kind === "option") return `in.boolean() ? ${type}(${inner}) : ${type}()`;
    return (
      `[&in] { ${type} items(in.count()); ` +
      `for (auto &item : items) item = ${inner}; return items; }()`
    );
  }

  #write(expression: Expression, value: string, depth = 0): string {
    if (expression.kind === "scalar") return `out.${CODEC[expression.name]}(${value});`;
    if (expression.kind === "named") return `write(out, ${value});`;
    const item = `item${depth}`;
    if (expression.kind === "option")
      return (
        `out.boolean(${value}.has_value()); ` +
        `if (${value}) { ${this.#write(expression.wrapped, `*${value}`, depth + 1)} }`
      );
    return (
      `out.u64(${value}.size()); ` +
      `for (const auto &${item} : ${value}) { ${this.#write(expression.wrapped, item, depth + 1)} }`
    );
  }

  #reached(variants: Variant[]): Set<string> {
    return this.#binding.reached(
      variants.flatMap(([, , fields]) => fields.map(([, expression]) => expression)),
    );
  }

  #enum(shape: Shape, read: boolean, written: boolean): string {
    const values = shape.values.map((value, at) => `${pascal(value)} = ${at}`).join(", ");
    const reader = read
      ? `inline ${shape.name} read${shape.name}(Reader &in) {\n` +
        `  return static_cast<${shape.name}>(in.tag(${shape.values.length}));\n}\n\n`
      : "";
    const writer = written
      ? `inline void write(Writer &out, ${shape.name} value) {\n` +
        "  out.u64(static_cast<uint64_t>(value));\n}\n\n"
      : "";
    return `enum class ${shape.name} : uint32_t { ${values} };\n\n${reader}${writer}`;
  }

  #struct(shape: Shape, read: boolean, written: boolean): string {
    const members = shape.fields
      .map(([name, expression]) => `  ${this.#type(expression)} ${camel(name)};\n`)
      .join("");
    const fields = (line: (name: string, expression: Expression) => string): string =>
      shape.fields.map(([name, expression]) => `  ${line(camel(name), expression)}\n`).join("");
    const reader = read
      ? `inline ${shape.name} read${shape.name}(Reader &in) {\n  ${shape.name} value;\n` +
        fields((name, expression) => `value.${name} = ${this.#read(expression)};`) +
        "  return value;\n}\n\n"
      : "";
    const writer = written
      ? `inline void write(Writer &out, const ${shape.name} &value) {\n` +
        fields((name, expression) => this.#write(expression, `value.${name}`)) +
        "}\n\n"
      : "";
    return `struct ${shape.name} {\n${members}};\n\n${reader}${writer}`;
  }

  #parameters(fields: Fields, borrowed: boolean): string {
    return fields
      .map(([name, expression]) => {
        const type = this.#type(expression);
        const scalar = expression.kind === "scalar" && !HELD.has(expression.name);
        return borrowed && !scalar ? `const ${type} &${camel(name)}` : `${type} ${camel(name)}`;
      })
      .join(", ");
  }

  source(): string {
    const effect = this.#binding.core.effect;
    const effects = this.#variants(effect, this.#binding.performer.effects);
    const completions = this.#variants(
      this.#binding.core.input,
      this.#binding.performer.completions,
    );
    const read = this.#reached(effects);
    const written = this.#reached(completions);
    const shapes = this.#binding.shapes
      .filter((shape) => read.has(shape.name) || written.has(shape.name))
      .map((shape) => {
        if (shape.kind === "union")
          throw new Error(`the performer cannot hold the union ${shape.name}`);
        const reads = read.has(shape.name);
        const writes = written.has(shape.name);
        return shape.kind === "enum"
          ? this.#enum(shape, reads, writes)
          : this.#struct(shape, reads, writes);
      })
      .join("");
    const slots = effects
      .map(
        ([name, , fields]) =>
          `  virtual void ${camel(name)}(${this.#parameters(fields, false)}) = 0;\n`,
      )
      .join("");
    const arms = effects
      .map(([name, at, fields]) => {
        const locals = fields
          .map(
            ([field, expression]) => `        auto ${camel(field)} = ${this.#read(expression)};\n`,
          )
          .join("");
        const moved = fields
          .map(([field, expression]) =>
            expression.kind === "scalar" && !HELD.has(expression.name)
              ? camel(field)
              : `std::move(${camel(field)})`,
          )
          .join(", ");
        return `      case ${at}: {\n${locals}        performer.${camel(name)}(${moved});\n        break;\n      }\n`;
      })
      .join("");
    const writers = completions
      .map(([name, at, fields]) => {
        const body = fields
          .map(([field, expression]) => `  ${this.#write(expression, camel(field))}\n`)
          .join("");
        return (
          `/// \`${name}\`, encoded as the one \`CoreInput\` \`cem_give\` takes.\n` +
          `inline std::vector<uint8_t> ${camel(name)}(${this.#parameters(fields, true)}) {\n` +
          `  Writer out;\n  out.u64(${at});\n${body}  return out.finish();\n}\n\n`
        );
      })
      .join("");
    const count = effect === undefined ? 0 : this.#shape(effect.name).variants.length;
    return (
      this.#header +
      "#ifndef CONVEX_EMBEDDED_PERFORMED_HPP\n#define CONVEX_EMBEDDED_PERFORMED_HPP\n\n" +
      "#include <cstddef>\n#include <cstdint>\n#include <optional>\n#include <stdexcept>\n" +
      "#include <string>\n#include <utility>\n#include <vector>\n\n" +
      '#include "ConvexEmbeddedCodec.hpp"\n\n' +
      "namespace convex_embedded::performed {\n\n" +
      shapes +
      "/// What performs the effects a platform performs: each starts its work and returns.\n" +
      `class Performer {\n public:\n  virtual ~Performer() = default;\n${slots}};\n\n` +
      "/// Reads the reply the host library hands a platform's `perform`, behind the turn's header,\n" +
      "/// and calls `performer` once per effect, in order. Bytes that are not one throw.\n" +
      "inline void perform(const uint8_t *bytes, size_t size, Performer &performer) {\n" +
      "  Reader in(bytes, size);\n" +
      '  if (in.tag(2) != 0) throw std::runtime_error("the platform\'s effects are a failed reply");\n' +
      "  in.boolean();\n  if (in.boolean()) in.f64();\n" +
      `  while (!in.done()) {\n    switch (in.tag(${count})) {\n${arms}` +
      "      default:\n" +
      '        throw std::runtime_error("the core handed the platform an effect it does not perform");\n' +
      "    }\n  }\n}\n\n" +
      writers +
      "}  // namespace convex_embedded::performed\n\n#endif\n"
    );
  }
}
