// The Rust side of the binding, `crates/binding/src/call.rs`, and of each declared record codec:
// every declared type with the encoder and decoder the artifact uses; `answer`, which reads a store
// call and answers it through the `Handler` trait; and `CoreCall`, which the core answers itself.
import { type Exchange, Expression, type Fields, type Operation, type Shape } from "./model.ts";
import { constant } from "./digests.ts";
import type { Held } from "./declaration.ts";

const KEYWORDS = new Set([
  "type",
  "ref",
  "move",
  "match",
  "fn",
  "mod",
  "use",
  "struct",
  "enum",
  "impl",
  "loop",
]);
const TYPES: Record<string, string> = {
  bool: "bool",
  flag: "bool",
  u32: "u32",
  u64: "u64",
  i64: "i64",
  bigint: "i64",
  f64: "f64",
  str: "String",
  text: "Cow<'a, str>",
  name: "String",
  id: "String",
  value: "Value",
  encoded: "Encoded",
  bytes: "Vec<u8>",
  b16: "[u8; 16]",
  b8: "[u8; 8]",
  b12: "[u8; 12]",
  b32: "[u8; 32]",
  b48: "[u8; 48]",
  b64: "[u8; 64]",
  b112: "[u8; 112]",
};
const WRITE: Record<string, string> = {
  bool: "out.bool(*{0})",
  flag: "out.bool(*{0})",
  u32: "out.u32(*{0})",
  u64: "out.u64(*{0})",
  i64: "out.i64(*{0})",
  bigint: "out.i64(*{0})",
  f64: "out.f64(*{0})",
  str: "out.str({0})",
  text: "out.str({0})",
  name: "out.str({0})",
  id: "out.id({0})",
  value: "Value::write({0}, out)",
  encoded: "Encoded::write({0}, out)",
  bytes: "out.bytes({0})",
  b16: "out.raw({0})",
  b8: "out.raw({0})",
  b12: "out.raw({0})",
  b32: "out.raw({0})",
  b48: "out.raw({0})",
  b64: "out.raw({0})",
  b112: "out.raw({0})",
};
const READ: Record<string, string> = {
  bool: "input.bool()",
  flag: "input.bool()",
  u32: "input.u32()",
  u64: "input.u64()",
  i64: "input.i64()",
  bigint: "input.i64()",
  f64: "input.f64()",
  str: "input.str()",
  text: "input.text().map(Cow::Borrowed)",
  name: "input.str()",
  id: "input.id()",
  value: "Value::read(input)",
  encoded: "Encoded::read(input)",
  bytes: "input.bytes()",
  b16: "input.array::<16>()",
  b8: "input.array::<8>()",
  b12: "input.array::<12>()",
  b32: "input.array::<32>()",
  b48: "input.array::<48>()",
  b64: "input.array::<64>()",
  b112: "input.array::<112>()",
};
const SKIP: Record<string, string> = {
  bool: "input.bool()?;",
  flag: "input.bool()?;",
  u32: "input.u32()?;",
  u64: "input.u64()?;",
  i64: "input.i64()?;",
  bigint: "input.i64()?;",
  f64: "input.f64()?;",
  str: "input.slice()?;",
  text: "input.slice()?;",
  name: "input.slice()?;",
  id: "input.id()?;",
  value: "Value::skip(input)?;",
  encoded: "Value::skip(input)?;",
  bytes: "input.slice()?;",
  b16: "input.take(16)?;",
  b8: "input.take(8)?;",
  b12: "input.take(12)?;",
  b32: "input.take(32)?;",
  b48: "input.take(48)?;",
  b64: "input.take(64)?;",
  b112: "input.take(112)?;",
};
// A record's view reads in place: a string borrowed from the buffer it was read from, a value or
// bytes left as their encoding, an id rendered whole.
const VIEWED: Record<string, [string, string]> = {
  str: ["&'a str", "input.text()"],
  text: ["&'a str", "input.text()"],
  name: ["&'a str", "input.text()"],
  id: ["String", "input.id()"],
  value: ["&'a [u8]", "Value::span(input)"],
  encoded: ["&'a [u8]", "Value::span(input)"],
  bytes: ["&'a [u8]", "input.slice()"],
};
// A store operation borrows its bytes from the call they arrived in rather than copying them.
const BORROWED: Record<string, [string, string]> = { bytes: ["&[u8]", "input.slice()?"] };
const COPIED = new Set([
  "bool",
  "flag",
  "u32",
  "u64",
  "i64",
  "bigint",
  "f64",
  "b16",
  "b8",
  "b12",
  "b32",
  "b48",
  "b64",
  "b112",
]);

export const snake = (name: string): string =>
  name.replaceAll(".", "_").replace(/[A-Z]/g, (letter) => `_${letter.toLowerCase()}`);

export const pascal = (name: string): string =>
  name
    .split(/[._]/)
    .map((part) => part.slice(0, 1).toUpperCase() + part.slice(1))
    .join("");

export const camel = (name: string): string => name.slice(0, 1).toLowerCase() + name.slice(1);

/** The text with each line indented by the braces open at it, two spaces a level. */
export const indented = (text: string): string => {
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

export class Rust {
  readonly binding: Exchange;
  readonly header: string;
  readonly #recursive: Set<string>;
  readonly #lent: Set<string>;
  readonly #held: Record<string, Held>;

  constructor(binding: Exchange, header: string, held: Record<string, Held> = {}) {
    this.#held = held;
    this.binding = binding;
    this.header = header;
    this.#recursive = binding.recursive;
    this.#lent = Rust.lending(binding);
  }

  /** `Codes` and `Stated`, `crates/value/src/codes.rs`: each code's text, and each refusal as a
   * push error states it (`code: text`, an admission refusal between them), declared once for the
   * crates that state a refusal, so stating one formats nothing. Each is a function named for its
   * code: rustdoc reports a constant's value and no function's body, so an identity digests the
   * codes and never their wording (`Contract.described`). */
  static codes(
    header: string,
    declared: Record<string, string>,
    refusals: readonly string[],
  ): string {
    const literal = (name: string, text: string): string =>
      `    #[must_use]\n    pub const fn ${name.toLowerCase()}() -> &'static str {\n` +
      `        ${JSON.stringify(text)}\n    }\n`;
    const texts = Object.entries(declared)
      .map(([code, about]) => literal(code, about))
      .join("");
    const inadmissible = declared.EMBEDDED_INADMISSIBLE;
    if (inadmissible === undefined) throw new Error("codes: no EMBEDDED_INADMISSIBLE declared");
    const stated =
      Object.entries(declared)
        .map(([code, about]) => literal(code, `${code}: ${about}`))
        .join("") +
      refusals
        .map((refusal) =>
          literal(
            `EMBEDDED_INADMISSIBLE_${constant(refusal)}`,
            `EMBEDDED_INADMISSIBLE: ${refusal}: ${inadmissible}`,
          ),
        )
        .join("");
    return (
      `${header}/// What each \`EMBEDDED_*\` code means, declared once\n` +
      "/// (`packages/embedded/src/contract/codes.ts`).\n" +
      `pub struct Codes;\n\nimpl Codes {\n${texts}}\n\n` +
      "/// Each code as a refusal states it, `code: text`, and each admission refusal\n" +
      "/// (`packages/embedded/src/lib/refusal.ts`) as `EMBEDDED_INADMISSIBLE: refusal: text`.\n" +
      `pub struct Stated;\n\nimpl Stated {\n${stated}}\n`
    );
  }

  /** `Reach`, `crates/value/src/reach.rs`: what a refusal the device and the deployment both make
   * says, each text cut at what it names, declared once. */
  static reach(header: string, declared: Record<string, readonly [string, string]>): string {
    const texts = Object.entries(declared)
      .map(
        ([name, [before, after]]) =>
          `    #[must_use]\n    pub fn ${name}(named: &str) -> String {\n` +
          `        [${JSON.stringify(before)}, named, ${JSON.stringify(after)}].concat()\n    }\n`,
      )
      .join("");
    return (
      `${header}/// What a refusal the device and the deployment both make says, declared once\n` +
      "/// (`packages/embedded/src/contract/reach.ts`).\n" +
      `pub struct Reach;\n\nimpl Reach {\n${texts}}\n`
    );
  }

  /**
   * The shapes that hold a `text`, which the decoder lends from the input buffer: each carries the
   * lifetime of that buffer, and one that names such a shape carries it too.
   */
  static lending(binding: Exchange): Set<string> {
    const lent = new Set<string>();
    const fieldsOf = (shape: Shape): Fields => [
      ...shape.fields,
      ...shape.variants.flatMap(([, fields]) => fields),
    ];
    for (let grew = true; grew;) {
      grew = false;
      for (const shape of binding.shapes) {
        const holds = fieldsOf(shape).some(
          ([, e]) => e.scalars.has("text") || [...e.names].some((name) => lent.has(name)),
        );
        if (holds && !lent.has(shape.name)) {
          lent.add(shape.name);
          grew = true;
        }
      }
    }
    return lent;
  }

  /** A declared name with the lifetime of the buffer it lends from, when it lends. */
  lifetime(name: string): string {
    return this.#lent.has(name) ? "<'a>" : "";
  }

  /** An argument's local name, clear of the names the generated bodies bind. */
  local(name: string): string {
    const field = this.field(name);
    return ["input", "out", "handler", "reply", "remote"].includes(field) ? `${field}_` : field;
  }

  field(name: string): string {
    const lower = snake(name);
    return KEYWORDS.has(lower) ? `r#${lower}` : lower;
  }

  type(expression: Expression): string {
    switch (expression.kind) {
      case "scalar":
        return TYPES[expression.name];
      case "named":
        return (
          this.#held[expression.name]?.path ?? `${expression.name}${this.lifetime(expression.name)}`
        );
      case "list":
        return `Vec<${this.type(expression.wrapped)}>`;
      case "map":
        return `BTreeMap<String, ${this.type(expression.wrapped)}>`;
      default:
        return `Option<${this.type(expression.wrapped)}>`;
    }
  }

  /** The statement that encodes `value`, a reference to the expression's type. */
  write(expression: Expression, value: string, depth = 0): string {
    const item = `v${depth}`;
    const place = value.startsWith("&") ? value.slice(1) : value;
    switch (expression.kind) {
      case "scalar":
        return WRITE[expression.name].replace("{0}", value).replaceAll("*&", "");
      case "named":
        return this.#held[expression.name] === undefined
          ? `${place}.encode(out)`
          : `encode_${Rust.helper(expression.name)}(${value}, out)`;
      case "list":
      case "map": {
        const inner = this.write(expression.wrapped, item, depth + 1);
        return `out.${expression.kind}(${value}, &mut |out, ${item}| { ${inner}; })`;
      }
      default: {
        const inner = this.write(expression.wrapped, item, depth + 1);
        return `out.option(${place}.as_ref(), &mut |out, ${item}| { ${inner}; })`;
      }
    }
  }

  /** A store operation's argument type and the statement reading it from its call. */
  parameter(expression: Expression): [string, string] {
    if (expression.kind === "scalar" && expression.name in BORROWED) {
      return BORROWED[expression.name];
    }
    return [this.type(expression), this.read(expression)];
  }

  read(expression: Expression): string {
    return `${this.result(expression)}?`;
  }

  nest(expression: Expression): string {
    return `${this.result(expression, 0)}?`;
  }

  /** The expression reading one value from `input`; with a `level`, a recursive type's depth. */
  result(expression: Expression, level?: number): string {
    const depth = (at: number): string => (at ? `depth + ${at}` : "depth");
    switch (expression.kind) {
      case "scalar":
        return READ[expression.name];
      case "named":
        if (level !== undefined && this.#recursive.has(expression.name)) {
          return `${expression.name}::nested(input, ${depth(level)})`;
        }
        return this.#held[expression.name] === undefined
          ? `${expression.name}::decode(input)`
          : `decode_${Rust.helper(expression.name)}(input)`;
      default: {
        const inner =
          level === undefined ? undefined : level + (expression.kind !== "option" ? 1 : 0);
        const read = this.result(expression.wrapped, inner);
        const listed = `input.${expression.kind}(&mut |input| ${read})`;
        if (level === undefined || expression.kind === "option") return listed;
        return (
          `if ${depth(level)} >= value::Limits::VALUE_NESTING { ` +
          'Err(input.refusal_at(input.at(), "a value nested within the depth limit")) ' +
          `} else { ${listed} }`
        );
      }
    }
  }

  /** A match's arms: the indices of one body share an arm, and the last index's arm is `_`. */
  static grouped(bodies: string[]): string {
    const groups = new Map<string, number[]>();
    bodies.forEach((body, index) => groups.set(body, [...(groups.get(body) ?? []), index]));
    const last = bodies.length - 1;
    const ordered = [...groups].sort(
      ([, a], [, b]) => Number(a.includes(last)) - Number(b.includes(last)),
    );
    return ordered
      .map(([body, indices]) => {
        const head = indices.includes(last) ? "_" : indices.join(" | ");
        return `            ${head} => ${body},\n`;
      })
      .join("");
  }

  /** The statement reading past one value of `expression` without building it. */
  skip(expression: Expression): string {
    switch (expression.kind) {
      case "scalar":
        return SKIP[expression.name];
      case "named":
        return this.#held[expression.name] === undefined
          ? `${expression.name}::skip(input)?;`
          : `skip_${Rust.helper(expression.name)}(input)?;`;
      case "list":
        return `for _ in 0..input.count()? { ${this.skip(expression.wrapped)} }`;
      case "map":
        return `for _ in 0..input.count()? { input.slice()?; ${this.skip(expression.wrapped)} }`;
      default:
        return `if input.bool()? { ${this.skip(expression.wrapped)} }`;
    }
  }

  members(fields: Fields): string {
    return fields.map(([name, e]) => `    pub ${this.field(name)}: ${this.type(e)},\n`).join("");
  }

  variant(fields: Fields): string {
    return fields.map(([name, e]) => `${this.field(name)}: ${this.type(e)}`).join(", ");
  }

  literal(fields: Fields, render: "read" | "nest"): string {
    if (fields.length === 0) return "";
    const parts = fields.map(([name, e]) => `${this.field(name)}: ${this[render](e)}`).join(", ");
    return ` { ${parts} }`;
  }

  names(fields: Fields): string {
    return fields.map(([name]) => this.field(name)).join(", ");
  }

  bind(fields: Fields): string {
    return fields.length === 0 ? "" : ` { ${this.names(fields)} }`;
  }

  declared(name: string, fields: Fields): string {
    return `    ${name}${fields.length > 0 ? ` { ${this.variant(fields)} }` : ""},\n`;
  }

  static codec(encode: string, decode: string, writes: boolean, reads: boolean): string {
    return [writes ? [encode] : [], reads ? [decode] : []].flat().join("\n");
  }

  render(shape: Shape): "read" | "nest" {
    return this.#recursive.has(shape.name) ? "nest" : "read";
  }

  struct(shape: Shape, writes: boolean, reads: boolean): string {
    const encodes = shape.fields
      .map(([name, e]) => `        ${this.write(e, `&self.${this.field(name)}`)};\n`)
      .join("");
    const flags = shape.fields.filter(([, e]) => e.name === "bool" || e.name === "flag").length;
    const waiver =
      flags > 3
        ? '#[expect(clippy::struct_excessive_bools, reason = "a declared record\'s flags")]\n'
        : "";
    return (
      `#[derive(Clone, Debug, PartialEq)]\n${waiver}pub struct ${shape.name}${this.lifetime(shape.name)} {\n` +
      `${this.members(shape.fields)}}\n\n` +
      `impl${this.lifetime(shape.name)} ${shape.name}${this.lifetime(shape.name)} {\n` +
      Rust.codec(
        `    pub fn encode(&self, out: &mut Writer) {\n${encodes}    }\n`,
        this.decoder(shape, `Self${this.literal(shape.fields, this.render(shape))}`),
        writes,
        reads,
      ) +
      "}\n"
    );
  }

  /**
   * The decoder reading `Self` as `body` spells it. A type that names itself recurses once a level
   * its input nests, so its decoder carries the depth and refuses a list or map opened at
   * `value::Limits::VALUE_NESTING`, as `Value::nested` does.
   */
  decoder(shape: Shape, body: string): string {
    const reader = this.#lent.has(shape.name) ? "Reader<'a>" : "Reader<'_>";
    const signature = `    pub fn decode(input: &mut ${reader}) -> Result<Self, Refusal> {\n`;
    if (!this.#recursive.has(shape.name)) return `${signature}        Ok(${body})\n    }\n`;
    return (
      `${signature}        Self::nested(input, 0)\n    }\n\n` +
      `    fn nested(input: &mut ${reader}, depth: usize) -> Result<Self, Refusal> {\n` +
      `        Ok(${body})\n    }\n`
    );
  }

  /** A match over a tag: one arm per variant, the last one catching the rest. */
  static arms(variants: Array<[string, string]>): string {
    const last = variants.length - 1;
    return variants
      .map(
        ([variant, body], index) =>
          `            ${index === last ? "_" : index} => Self::${variant}${body},\n`,
      )
      .join("");
  }

  /**
   * The copy of a union that owns what it lends, for a host that keeps an input past the buffer it
   * decoded from.
   */
  owned(shape: Shape): string {
    if (!this.#lent.has(shape.name)) return "";
    const arms = shape.variants
      .map(([name, fields]) => {
        const rebuilt = fields.map(([f, e]) => {
          const field = this.field(f);
          if (e.kind === "scalar" && e.name === "text") {
            return `${field}: Cow::Owned(${field}.into_owned())`;
          }
          if (e.scalars.has("text") || [...e.names].some((n) => this.#lent.has(n))) {
            throw new Error(
              `${shape.name}.${f} lends through a wrapper the owned copy cannot read`,
            );
          }
          return field;
        });
        const variant = pascal(name);
        return (
          `            Self::${variant}${this.bind(fields)} => ` +
          `${shape.name}::${variant}${fields.length > 0 ? ` { ${rebuilt.join(", ")} }` : ""},\n`
        );
      })
      .join("");
    return (
      "\n    /// This input with what it lends copied out of the buffer it was decoded from.\n" +
      "    #[must_use]\n" +
      `    pub fn owned(self) -> ${shape.name}<'static> {\n        match self {\n${arms}        }\n    }\n`
    );
  }

  /**
   * A union's codec: one thin match whose arm for a variant that carries fields calls that
   * variant's own `#[inline(never)]` reader or writer, so no one function holds every variant's
   * body (docs/engineering/size.yaml, Compiles).
   */
  union(shape: Shape, writes: boolean, reads: boolean): string {
    const variants = shape.variants.map(([name, fields]): [string, Fields] => [
      pascal(name),
      fields,
    ]);
    const declared = variants.map(([name, fields]) => this.declared(name, fields)).join("");
    const recursive = this.#recursive.has(shape.name);
    const reader = this.#lent.has(shape.name) ? "Reader<'a>" : "Reader<'_>";
    const method = (name: string): string => snake(name.slice(0, 1).toLowerCase() + name.slice(1));
    const encodes = variants
      .map(([name, fields], index) =>
        fields.length === 0
          ? `            Self::${name} => out.u64(${index}),\n`
          : `            Self::${name} { .. } => self.encode_${method(name)}(out),\n`,
      )
      .join("");
    const writers = variants
      .flatMap(([name, fields], index) =>
        fields.length === 0
          ? []
          : [
              `\n    #[inline(never)]\n    fn encode_${method(name)}(&self, out: &mut Writer) {\n` +
                `        let Self::${name}${this.bind(fields)} = self else {\n            return;\n        };\n` +
                `        out.u64(${index});\n` +
                fields.map(([f, e]) => `        ${this.write(e, this.field(f))};\n`).join("") +
                "    }\n",
            ],
      )
      .join("");
    const render = this.render(shape);
    const last = variants.length - 1;
    const decodes = variants
      .map(([name, fields], index) => {
        const read =
          fields.length === 0
            ? `Self::${name}`
            : `Self::decode_${method(name)}(input${recursive ? ", depth" : ""})?`;
        return `            ${index === last ? "_" : index} => ${read},\n`;
      })
      .join("");
    const readers = variants
      .filter(([, fields]) => fields.length > 0)
      .map(
        ([name, fields]) =>
          `\n    #[inline(never)]\n    fn decode_${method(name)}(input: &mut ${reader}` +
          `${recursive ? ", depth: usize" : ""}) -> Result<Self, Refusal> {\n` +
          `        Ok(Self::${name}${this.literal(fields, render)})\n    }\n`,
      )
      .join("");
    return (
      `#[derive(Clone, Debug, PartialEq)]\npub enum ${shape.name}${this.lifetime(shape.name)} {\n${declared}}\n\n` +
      `impl${this.lifetime(shape.name)} ${shape.name}${this.lifetime(shape.name)} {\n` +
      Rust.codec(
        `    pub fn encode(&self, out: &mut Writer) {\n        match self {\n${encodes}` +
          `        }\n    }\n${writers}`,
        this.decoder(shape, `match input.tag(${variants.length})? {\n${decodes}        }`) +
          readers,
        writes,
        reads,
      ) +
      this.owned(shape) +
      "}\n"
    );
  }

  enum(shape: Shape, writes: boolean, reads: boolean): string {
    const values = shape.values.map(pascal);
    const declared = values.map((value) => `    ${value},\n`).join("");
    const encodes = values
      .map((value, index) => `            Self::${value} => ${index},\n`)
      .join("");
    const names = values
      .map((value, index) => `            Self::${value} => "${shape.values[index]}",\n`)
      .join("");
    const decodes = Rust.arms(values.map((value) => [value, ""]));
    return (
      "#[derive(Clone, Copy, Debug, PartialEq, Eq)]\n" +
      `pub enum ${shape.name} {\n${declared}}\n\n` +
      `impl ${shape.name} {\n` +
      Rust.codec(
        "    pub fn encode(&self, out: &mut Writer) {\n" +
          `        out.u64(match self {\n${encodes}        });\n    }\n`,
        this.decoder(shape, `match input.tag(${values.length})? {\n${decodes}        }`),
        writes,
        reads,
      ) +
      "\n" +
      "    /// The value's declared spelling.\n" +
      "    #[must_use]\n" +
      "    pub fn text(self) -> &'static str {\n" +
      `        match self {\n${names}        }\n    }\n` +
      "}\n"
    );
  }

  /** A held type's name in the functions that encode, decode and skip it. */
  static helper(name: string): string {
    return snake(camel(name));
  }

  /** A held type's codec: functions over the type, which the binding cannot give methods. */
  held(shape: Shape, held: Held, writes: boolean, reads: boolean): string {
    const { path, names = {}, tuple = false, made = {} } = held;
    const name = Rust.helper(shape.name);
    const item = (declared: string): string => `${path}::${names[declared] ?? pascal(declared)}`;
    const field = (declared: string): string => names[declared] ?? this.field(declared);
    let encode: string;
    let decode: string;
    if (shape.kind === "enum") {
      const tags = shape.values.map((value, at) => `            ${item(value)} => ${at},\n`);
      encode = `    out.u64(match value {\n${tags.join("")}    });\n`;
      const arms = shape.values.map(
        (value, at) => `        ${at === shape.values.length - 1 ? "_" : at} => ${item(value)},\n`,
      );
      decode = `match input.tag(${shape.values.length})? {\n${arms.join("")}    }`;
    } else if (shape.kind === "struct") {
      encode = shape.fields
        .map(([f, e]) => `    ${this.write(e, `&value.${field(f)}`)};\n`)
        .join("");
      const read = shape.fields.map(([f, e]) => `${field(f)}: ${this.read(e)}`).join(", ");
      decode = `${path} { ${read} }`;
    } else {
      const shaped = (fields: Fields, parts: string[]): string => {
        if (fields.length === 0) return "";
        return tuple ? `(${parts.join(", ")})` : ` { ${parts.join(", ")} }`;
      };
      const writers = shape.variants.map(([variant, fields], at) => {
        const bound = shaped(
          fields,
          fields.map(([f]) => this.field(f)),
        );
        const body = fields.map(([f, e]) => `            ${this.write(e, this.field(f))};\n`);
        return `        ${item(variant)}${bound} => {\n            out.u64(${at});\n${body.join("")}        }\n`;
      });
      encode = `    match value {\n${writers.join("")}    }\n`;
      const arms = shape.variants.map(([variant, fields], at) => {
        const read = fields.map(([f, e]) =>
          tuple ? this.read(e) : `${this.field(f)}: ${this.read(e)}`,
        );
        const built =
          made[variant]?.replace("{0}", read.join(", ")) ?? item(variant) + shaped(fields, read);
        return `        ${at === shape.variants.length - 1 ? "_" : at} => ${built},\n`;
      });
      decode = `match input.tag(${shape.variants.length})? {\n${arms.join("")}    }`;
    }
    return Rust.codec(
      `pub fn encode_${name}(value: &${path}, out: &mut Writer) {\n${encode}}\n`,
      `pub fn decode_${name}(input: &mut Reader<'_>) -> Result<${path}, Refusal> {\n    Ok(${decode})\n}\n`,
      writes,
      reads,
    );
  }

  shape(shape: Shape, writes: boolean, reads: boolean): string {
    const held = this.#held[shape.name];
    if (held !== undefined) return this.held(shape, held, writes, reads);
    switch (shape.kind) {
      case "struct":
        return this.struct(shape, writes, reads);
      case "union":
        return this.union(shape, writes, reads);
      default:
        return this.enum(shape, writes, reads);
    }
  }

  /**
   * The view of `root` and of each type it reaches that holds a string, a value or bytes: what a
   * record holds read in place, each string borrowed from the bytes it was read from and each value
   * and byte string left as its encoding, so a reader that wants a few of its fields builds no
   * value it never reads. A view reads the record in its declared order, so a change to the
   * declaration changes the view with it. A type that holds none of these is read whole.
   */
  views(root: string): string {
    const reached = this.binding.reached([new Expression("named", root)]);
    const shapes = this.binding.shapes.filter(
      (shape) => reached.has(shape.name) && shape.kind !== "enum",
    );
    const lends = new Set<string>();
    const lent = (e: Expression): boolean =>
      [...e.scalars].some((name) => VIEWED[name]?.[0].startsWith("&") === true) ||
      [...e.names].some((name) => lends.has(name));
    for (let grew = true; grew;) {
      grew = false;
      for (const shape of shapes) {
        if (!lends.has(shape.name) && shape.expressions.some(lent)) {
          lends.add(shape.name);
          grew = true;
        }
      }
    }
    const type = (e: Expression): string => {
      switch (e.kind) {
        case "scalar":
          return VIEWED[e.name]?.[0] ?? TYPES[e.name];
        case "named":
          return lends.has(e.name) ? `${e.name}View<'a>` : e.name;
        case "list":
          return `Vec<${type(e.wrapped)}>`;
        case "option":
          return `Option<${type(e.wrapped)}>`;
        default:
          throw new Error(`${root}'s view reaches a map, which it has no view of`);
      }
    };
    const read = (e: Expression): string => {
      switch (e.kind) {
        case "scalar":
          return VIEWED[e.name]?.[1] ?? READ[e.name];
        case "named":
          return lends.has(e.name) ? `${e.name}View::read(input)` : `${e.name}::decode(input)`;
        default:
          return `input.${e.kind}(&mut |input| ${read(e.wrapped)})`;
      }
    };
    const members = (fields: Fields, prefix: string): string =>
      fields.map(([name, e]) => `${prefix}${this.field(name)}: ${type(e)},\n`).join("");
    const literal = (fields: Fields): string =>
      fields.length === 0
        ? ""
        : ` { ${fields.map(([name, e]) => `${this.field(name)}: ${read(e)}?`).join(", ")} }`;
    const reader = "    pub fn read(input: &mut Reader<'a>) -> Result<Self, Refusal> {\n";
    return shapes
      .filter((shape) => lends.has(shape.name))
      .map((shape) => {
        if (this.#recursive.has(shape.name)) {
          throw new Error(`${shape.name} names itself and has no view`);
        }
        const name = `${shape.name}View`;
        const head = `\n/// \`${shape.name}\`, read in place.\n#[derive(Debug)]\n`;
        if (shape.kind === "struct") {
          return (
            `${head}pub struct ${name}<'a> {\n${members(shape.fields, "    pub ")}}\n\n` +
            `impl<'a> ${name}<'a> {\n${reader}        Ok(Self${literal(shape.fields)})\n    }\n}\n`
          );
        }
        const variants = shape.variants
          .map(([variant, fields]) => {
            const body = fields.length === 0 ? "" : ` {\n${members(fields, "        ")}    }`;
            return `    ${pascal(variant)}${body},\n`;
          })
          .join("");
        const arms = Rust.arms(
          shape.variants.map(([variant, fields]) => [pascal(variant), literal(fields)]),
        );
        return (
          `${head}pub enum ${name}<'a> {\n${variants}}\n\n` +
          `impl<'a> ${name}<'a> {\n${reader}` +
          `        Ok(match input.tag(${shape.variants.length})? {\n${arms}        })\n    }\n}\n`
        );
      })
      .join("");
  }

  /**
   * A declared record's codec module: its types, read, and written if `writes`, and the view of
   * `viewed` and the types it reaches, where a reader reads that record in place.
   */
  record(writes: boolean, viewed?: string): string {
    const shapes =
      this.binding.shapes.map((shape) => this.shape(shape, writes, true)).join("\n") +
      (viewed === undefined ? "" : this.views(viewed));
    const scalars = new Set(
      this.binding.members.flatMap((fields) => fields.flatMap(([, e]) => [...e.scalars])),
    );
    const names = [
      "Reader",
      "Refusal",
      ...(scalars.has("value") ? ["Value"] : []),
      ...(writes ? ["Writer"] : []),
    ].join(", ");
    return (
      this.header +
      '#![allow(clippy::too_many_lines, reason = "one arm per declared variant")]\n\n' +
      (this.#lent.size > 0 ? "use std::borrow::Cow;\n\n" : "") +
      `use value::{${names}};\n\n${shapes}`
    );
  }

  /** The type of an envelope's field: borrowed where the device writes it, owned where it reads. */
  enveloped(expression: Expression, written: boolean): string {
    const { kind, name } = expression;
    if (kind === "list") return `Vec<${this.enveloped(expression.wrapped, written)}>`;
    if (kind === "option" || kind === "nullable")
      return `Option<${this.enveloped(expression.wrapped, written)}>`;
    if (kind === "named") return `${name}${written && this.#borrowing(name) ? "<'a>" : ""}`;
    if (name === "str") return written ? "&'a str" : "String";
    if (name === "bytes") return written ? "&'a [u8]" : "Vec<u8>";
    return name === "strOrFalse" ? "Option<&'a str>" : TYPES[name];
  }

  #borrowing(name: string): boolean {
    const roots = [new Expression("named", name)];
    const reached = this.binding.reached(roots);
    return this.binding.shapes.some(
      (shape) =>
        reached.has(shape.name) &&
        shape.expressions.some((e) => [...e.scalars].some((scalar) => /^(str|bytes)/.test(scalar))),
    );
  }

  /** The writers of each envelope the device sends, in Convex values. */
  #written(shape: Shape): string {
    const lifetime = this.#borrowing(shape.name) ? "<'a>" : "";
    const anonymous = lifetime && "<'_>";
    const wire = (body: string): string =>
      `impl Wire for ${shape.name}${anonymous} {\nfn wire(self) -> Value {\n${body}\n}\n}\n`;
    const inserted = (fields: Fields, of: string): string =>
      fields
        .map(([name, e]) => {
          const held = `${of}${this.field(name)}`;
          const method = e.kind === "option" ? "optional" : "field";
          const value =
            e.name === "strOrFalse" ? `${held}.map_or(Value::Boolean(false), Wire::wire)` : held;
          return `.${method}("${name}", ${value})`;
        })
        .join("");
    const members = (fields: Fields, prefix: string): string =>
      fields
        .map(([name, e]) => `${prefix}${this.field(name)}: ${this.enveloped(e, true)},`)
        .join("");
    if (shape.kind === "enum") {
      const declared = this.enum(shape, false, false).replace(/pub (enum|fn)/g, "pub(crate) $1");
      return declared + wire("self.text().wire()");
    }
    if (shape.kind === "struct") {
      return (
        `pub(crate) struct ${shape.name}${lifetime} {${members(shape.fields, "pub(crate) ")}}\n` +
        wire(`Object::default()${inserted(shape.fields, "self.")}.finish()`)
      );
    }
    const variants = shape.variants
      .map(([name, fields]) => {
        const held = members(fields, "");
        return `${pascal(name)}${held && ` {${held}}`},`;
      })
      .join("");
    // An untagged union's variant is the arguments of its own function.
    const enveloped = (name: string, fields: Fields): string =>
      shape.tag === ""
        ? `${inserted(fields, "")}.arguments()`
        : `.text("${shape.tag}", "${name}")${inserted(fields, "")}.request()`;
    const arms = shape.variants
      .map(
        ([name, fields]) =>
          `Self::${pascal(name)}${this.bind(fields)} => Object::default()${enveloped(name, fields)},`,
      )
      .join("\n");
    return (
      `pub(crate) enum ${shape.name}${lifetime} {${variants}}\n` +
      `impl ${shape.name}${anonymous} {\n` +
      (shape.tag === "" ? "" : "/// The mutation's arguments, the envelope as their `request`.\n") +
      `pub(crate) fn args(self) -> ConvexArgs {\nmatch self {\n${arms}\n}\n}\n}\n`
    );
  }

  /** The reader of each envelope the device is answered; an untagged union's variant is told by
   * its first field. */
  #answered(shape: Shape): string {
    const spoken = snake(camel(shape.name)).replaceAll("_", " ");
    const methods: Record<string, string> = { str: "string", i64: "integer" };
    const kept = (fields: Fields): Fields => fields.filter(([, e]) => e.name !== "true");
    const built = (fields: Fields, named: string): [string, string] => {
      const checks = fields
        .filter(([, e]) => e.name === "true")
        .map(([name]) => `fields.truth("${name}")?;\n`);
      const values = kept(fields).map(([name, e]) => {
        const method = methods[e.name];
        if (e.kind === "scalar" && method !== undefined) {
          return `${this.field(name)}: fields.${method}("${name}")?,`;
        }
        if (e.kind !== "list") throw new Error(`${shape.name}.${name}: no envelope reader`);
        return (
          `${this.field(name)}: fields.array("${name}")?.map(${e.wrapped.name}::decode)` +
          ".collect::<RemoteResult<_>>()?,"
        );
      });
      const literal = values.length > 0 ? ` { ${values.join("")} }` : "";
      return [checks.join(""), `Ok(Self${named}${literal})`];
    };
    const only = (fields: Fields): string =>
      `fields.only(&[${fields.map(([name]) => `"${name}"`).join(",")}])?;\n`;
    const decode = (body: string): string =>
      `impl ${shape.name} {\npub(crate) fn decode(bytes: &[u8]) -> RemoteResult<Self> {\n` +
      `let fields = Spans::open(bytes, "${spoken}")?;\n${body}\n}\n}\n`;
    const members = (fields: Fields, prefix: string): string =>
      kept(fields)
        .map(([name, e]) => `${prefix}${this.field(name)}: ${this.enveloped(e, false)},`)
        .join("");
    if (shape.kind === "struct") {
      return (
        `pub(crate) struct ${shape.name} {${members(shape.fields, "pub(crate) ")}}\n` +
        decode(only(shape.fields) + built(shape.fields, "").join(""))
      );
    }
    if (shape.kind !== "union") throw new Error(`${shape.name}: no envelope reader`);
    const variants = shape.variants.map(([name, fields]) => {
      const held = members(fields, "");
      return `${pascal(name)}${held && ` {${held}}`},`;
    });
    const arms = shape.variants.map(([name, fields]) => {
      const [checks, value] = built(fields, `::${pascal(name)}`);
      return (
        `if fields.present("${fields[0]?.[0]}").is_some() {\n${only(fields)}` +
        `${checks}return ${value};\n}\n`
      );
    });
    return (
      `pub(crate) enum ${shape.name} {${variants.join("")}}\n` +
      decode(`${arms.join("")}Err(RemoteError::protocol("${spoken} is none of its shapes"))`)
    );
  }

  /** The envelopes' module: a writer of each of `requests`, a reader of each of `answers`. */
  envelopes(requests: readonly string[], answers: readonly string[]): string {
    const reached = (roots: readonly string[]): Set<string> =>
      this.binding.reached(roots.map((name) => new Expression("named", name)));
    const written = reached(requests);
    const read = reached(answers);
    const body = this.binding.shapes.flatMap((shape) => {
      if (written.has(shape.name) && read.has(shape.name)) {
        throw new Error(`${shape.name} is both written and read`);
      }
      if (written.has(shape.name)) return [this.#written(shape)];
      return read.has(shape.name) ? [this.#answered(shape)] : [];
    });
    return (
      this.header +
      '#![allow(clippy::too_many_lines, reason = "one arm per declared variant")]\n\n' +
      "use crate::{\n    ConvexArgs, RemoteError, RemoteResult,\n" +
      "    codec::{Object, Wire},\n    fields::Spans,\n    sync::Value,\n};\n\n" +
      body.join("\n")
    );
  }

  /**
   * Whether a store operation answers bytes or nothing. Its handler writes its whole reply into
   * the buffer it is handed, the head (`Reply::head`) and then the bytes, read in place where they
   * land, so they are never copied; it answers whether there were any.
   */
  static streamed(operation: Operation): boolean {
    const returns = operation.returns;
    return (
      returns !== undefined &&
      returns.kind === "option" &&
      returns.wrapped.kind === "scalar" &&
      returns.wrapped.name === "bytes"
    );
  }

  signature(operation: Operation): string {
    const args = operation.args
      .map(([n, e]) => `, ${this.field(n)}: ${this.parameter(e)[0].replace("&", "&'a ")}`)
      .join("");
    if (Rust.streamed(operation)) {
      return (
        `fn ${snake(operation.path)}(&self${args}, reply: &mut Vec<u8>) ` +
        "-> Result<bool, Failure>"
      );
    }
    const returns = operation.returns === undefined ? "()" : this.type(operation.returns);
    return `fn ${snake(operation.path)}(&self${args}) -> Result<${returns}, Failure>`;
  }

  /** The expression encoding `result`, the handler's answer, as the reply. */
  reply(operation: Operation, result: string): string {
    if (operation.returns === undefined) return `Reply::done(${result}).into()`;
    const write = this.write(operation.returns, "&value", 1);
    return (
      `match ${result} {\n` +
      `            Ok(value) => {\n` +
      `                let encode = |out: &mut Writer| {\n                    ${write};\n` +
      "                };\n" +
      "                let mut size = Writer::measure();\n" +
      "                encode(&mut size);\n" +
      "                let mut reply = Reply::sized(&size);\n" +
      "                encode(&mut reply);\n                reply.message()\n            }\n" +
      "            Err(failure) => Reply::failed(&failure).into(),\n        }"
    );
  }

  handler(operation: Operation): string {
    const name = snake(operation.path);
    const reads = operation.args
      .map(([n, e]) => `    let ${this.local(n)} = ${this.parameter(e)[1]};\n`)
      .join("");
    const names = operation.args.map(([n]) => this.local(n)).join(", ");
    const head =
      "#[inline(never)]\n" +
      `fn answer_${name}<H: Handler>(\n` +
      "    handler: &H,\n    input: &mut Reader<'_>,\n) -> Result<Message, Refusal> {\n" +
      `${reads}    input.finish()?;\n`;
    if (Rust.streamed(operation)) {
      return (
        `${head}    let mut reply = Vec::new();\n` +
        `    let answered = handler.${name}(${names}, &mut reply);\n` +
        "    Ok(match answered {\n" +
        "        Ok(true) => reply.into(),\n" +
        "        Ok(false) => Reply::none().into(),\n" +
        "        Err(failure) => Reply::failed(&failure).into(),\n    })\n}\n\n"
      );
    }
    return `${head}    Ok(${this.reply(operation, `handler.${name}(${names})`)})\n}\n\n`;
  }

  /** A pattern matching `numbers`, each run of consecutive ones as a range. */
  static numbers(numbers: number[]): string {
    const runs: number[][] = [];
    for (const number of numbers) {
      const run = runs.at(-1);
      if (run !== undefined && run[run.length - 1] + 1 === number) run.push(number);
      else runs.push([number]);
    }
    return runs
      .map((run) => (run.length === 1 ? `${run[0]}` : `${run[0]}..=${run[run.length - 1]}`))
      .join(" | ");
  }

  /** How each call number is answered: by the store, by the core's reads, or by the core pipe. */
  modes(): string {
    const table = this.binding.operations;
    const arms = [
      ["store", (op: Operation) => op.mode !== "core" && op.mode !== "read"],
      ["read", (op: Operation) => op.mode === "read"],
      ["core", (op: Operation) => op.mode === "core"],
    ]
      .map(
        ([mode, matches]) =>
          `        ${Rust.numbers(table.flatMap((op, index) => ((matches as (op: Operation) => boolean)(op) ? [index] : [])))}` +
          ` => Mode::${pascal(mode as string)},\n`,
      )
      .join("");
    return (
      "/// How the call `op` numbers is answered; `None` when no operation has that number.\n" +
      "#[must_use]\n" +
      "pub fn mode(op: u64) -> Option<Mode> {\n    Some(match op {\n" +
      `${arms}        _ => return None,\n    })\n}\n\n`
    );
  }

  store(operations: Operation[]): string {
    const table = this.binding.operations;
    const methods = operations.map((op) => `    ${this.signature(op)};\n`).join("");
    const arms = operations
      .map(
        (op) =>
          `            ${table.indexOf(op)} => answer_${snake(op.path)}(handler, &mut input),\n`,
      )
      .join("");
    return (
      "/// What answers the store calls: one method per operation, its arguments decoded.\n" +
      `pub trait Handler {\n${methods}}\n\n` +
      "/// The reply `handler` gives the store call `request` encodes.\n" +
      "pub fn answer<H: Handler>(handler: &H, request: &[u8]) -> Message {\n" +
      "    let mut input = Reader::new(request);\n" +
      "    let answered = match input.u64() {\n" +
      "        Err(refusal) => Err(refusal),\n" +
      "        Ok(op) => match op {\n" +
      `${arms}            _ => Err(Refusal::operation()),\n` +
      "        },\n    };\n" +
      "    answered.unwrap_or_else(|refusal| Reply::refused(refusal).into())\n}\n\n" +
      operations.map((op) => this.handler(op)).join("")
    );
  }

  /**
   * The core's reads: each read of the one call decoded, answered and kept in `answers` (room the
   * caller keeps between calls) as it is reached, so the call holds neither a list of reads nor a
   * fresh list of answers.
   */
  readings(operations: Operation[]): string {
    const [operation] = operations;
    const [[, argument]] = operation.args;
    if (operations.length !== 1 || operation.args.length !== 1 || argument.kind !== "list")
      throw new Error("the core's reads are one operation of one list of reads");
    const returns = operation.returns;
    if (returns === undefined || returns.kind !== "list")
      throw new Error("the core's reads answer a list");
    const read = this.type(argument.wrapped);
    const answer = this.type(returns.wrapped);
    const number = this.binding.operations.indexOf(operation);
    const name = snake(operation.path);
    return (
      "/// What answers the core's reads: one method per read, its argument decoded. A read that\n" +
      "/// fails answers its failure and the others still answer.\n" +
      `pub trait Readings {\n    fn ${name}(&self, read: ${read}) -> ${answer};\n}\n\n` +
      "/// The reply `handler` gives the core's read call `request` encodes. `answers` holds the\n" +
      "/// call's answers and is empty again when it returns.\n" +
      `pub fn answer_reads<H: Readings>(\n    handler: &H,\n    answers: &mut Vec<${answer}>,\n    request: &[u8],\n) -> Message {\n` +
      "    let mut input = Reader::new(request);\n" +
      "    let answered = match input.u64() {\n" +
      "        Err(refusal) => Err(refusal),\n" +
      "        Ok(op) => match op {\n" +
      `            ${number} => answer_${name}(handler, answers, &mut input),\n` +
      "            _ => Err(Refusal::operation()),\n        },\n    };\n" +
      "    answers.clear();\n" +
      "    answered.unwrap_or_else(|refusal| Reply::refused(refusal).into())\n}\n\n" +
      "#[inline(never)]\n" +
      `fn answer_${name}<H: Readings>(\n    handler: &H,\n    answers: &mut Vec<${answer}>,\n    input: &mut Reader<'_>,\n) -> Result<Message, Refusal> {\n` +
      "    let count = input.count()?;\n" +
      "    answers.reserve(count);\n" +
      "    for _ in 0..count {\n" +
      `        answers.push(handler.${name}(${this.read(argument.wrapped)}));\n    }\n` +
      "    input.finish()?;\n" +
      "    let encode = |out: &mut Writer| {\n" +
      `        ${this.write(returns, "answers")};\n    };\n` +
      "    let mut size = Writer::measure();\n" +
      "    encode(&mut size);\n" +
      "    let mut reply = Reply::sized(&size);\n" +
      "    encode(&mut reply);\n    Ok(reply.message())\n}\n\n"
    );
  }

  /** The calls a native host's loop answers beside the core, decoded for `Core::call`. */
  coreCall(operations: Operation[]): string {
    const table = this.binding.operations;
    const variants = operations.map((op): [string, Operation] => [pascal(op.path), op]);
    const declared = variants
      .map(([v, op]) =>
        op.args.length === 0
          ? `    ${v},\n`
          : `    ${v} { ${op.args.map(([n, e]) => `${this.field(n)}: ${this.parameter(e)[0].replace("&", "&'a ")}`).join(", ")} },\n`,
      )
      .join("");
    const reads = variants
      .map(([v, op]) => {
        const parts = op.args.map(([n, e]) => `${this.field(n)}: ${this.parameter(e)[1]}`);
        return `            ${table.indexOf(op)} => Self::${v}${parts.length > 0 ? ` { ${parts.join(", ")} }` : ""},\n`;
      })
      .join("");
    return (
      `#[derive(Clone, Debug, PartialEq)]\npub enum CoreCall<'a> {\n${declared}}\n\n` +
      "impl<'a> CoreCall<'a> {\n" +
      "    pub fn decode(request: &'a [u8]) -> Result<Self, Refusal> {\n" +
      "        let mut reader = Reader::new(request);\n" +
      "        let input = &mut reader;\n" +
      "        let call = match input.u64()? {\n" +
      `${reads}            _ => return Err(Refusal::operation()),\n        };\n` +
      "        input.finish()?;\n        Ok(call)\n    }\n}\n"
    );
  }

  static copied(expression: Expression): boolean {
    return expression.kind === "scalar" && COPIED.has(expression.name);
  }

  /** A host argument's type: a scalar by value, anything else borrowed. */
  argument(expression: Expression): string {
    if (Rust.copied(expression)) return this.type(expression);
    if (expression.kind === "scalar") return expression.name === "bytes" ? "&[u8]" : "&str";
    if (expression.kind === "list") return `&[${this.type(expression.wrapped)}]`;
    return `&${this.type(expression)}`;
  }

  helpers(operations: Operation[]): string {
    const table = this.binding.operations;
    const helpers: string[] = [];
    operations.forEach((op) => {
      const number = table.indexOf(op);
      const name = snake(op.path);
      const params = op.args.map(([n, e]) => `${this.field(n)}: ${this.argument(e)}`).join(", ");
      const writes = op.args
        .map(([n, e]) => `    ${this.write(e, (Rust.copied(e) ? "&" : "") + this.field(n))};\n`)
        .join("");
      helpers.push(
        `/// The host call \`${op.path}\`, encoded.\n#[must_use]\n` +
          `pub fn store_${name}(${params}) -> Vec<u8> {\n` +
          `    let encode = |out: &mut Writer| {\n        out.u64(${number});\n` +
          `${writes}    };\n` +
          "    let mut size = Writer::measure();\n    encode(&mut size);\n" +
          "    let mut writer = Writer::with_capacity(size.size() + FRAME);\n" +
          "    encode(&mut writer);\n    writer.finish()\n}\n\n",
      );
      const returns = op.returns === undefined ? "()" : this.type(op.returns);
      const read = op.returns === undefined ? "|_| Ok(())" : `|input| ${this.result(op.returns)}`;
      helpers.push(
        `/// What the host answered its call \`${op.path}\`.\n` +
          `pub fn read_store_${name}(reply: &[u8]) -> Result<${returns}, Failure> {\n` +
          `    Reply::decode(reply, &mut ${read})\n}\n\n`,
      );
    });
    return helpers.join("");
  }

  /**
   * `CoreEffect::peek`, which a native host's loop reads a turn's effects with: `taken` and the
   * effects `performer.loop` names, which the loop answers itself, decoded whole; a `settle` as far as its call, for the loop to read its
   * answer or pass it on; every other effect read past, its bytes left as they lie, the effects a
   * platform performs marked so the loop can hand them over apart. The bytes are the core's own,
   * so a skipped text is not checked as UTF-8. Each type a skipped field names gets the `skip`
   * that reads past it.
   */
  peek(): string {
    const root = this.binding.core.effect;
    if (root === undefined) return "";
    const effect = this.binding.shapes.find((shape) => shape.name === root.name);
    if (effect === undefined) return "";
    const decoded = new Set(["taken", ...this.binding.performer.loop]);
    const performed = new Set(this.binding.performer.effects);
    const variants = effect.variants;
    const [settle] = variants.filter(([name]) => name === "settle");
    if (settle === undefined || settle[1][0]?.[0] !== "call") {
      throw new Error("the core's effects declare no settle that begins with its call");
    }
    const skipped = variants.filter(([name]) => !decoded.has(name) && name !== "settle");
    const reached = this.binding.reached([
      ...settle[1].slice(1).map(([, e]) => e),
      ...skipped.flatMap(([, fields]) => fields.map(([, e]) => e)),
    ]);
    const arms = Rust.grouped(
      variants.map(([name, fields]): string => {
        const variant = pascal(name);
        if (name === "settle") return "Err(Unread::Settle { call: input.u32()? })";
        if (decoded.has(name)) {
          return `Ok(Self::${variant}${this.literal(fields, "read")})`;
        }
        const skips = fields.map(([, e]) => `                ${this.skip(e)}\n`).join("");
        const unread = performed.has(name) ? "Unread::Platform" : "Unread::Passed";
        return `{\n${skips}                Err(${unread})\n            }`;
      }),
    );
    const skippers = this.binding.shapes
      .filter((shape) => reached.has(shape.name))
      .map((shape) => {
        if (this.#recursive.has(shape.name)) {
          throw new Error(`${shape.name} names itself and is skipped by a native host's loop`);
        }
        return this.skipper(shape);
      })
      .join("\n");
    return (
      "\n/// An effect of a turn a native host's loop did not decode.\n" +
      "#[derive(Debug)]\n" +
      `pub enum Unread {\n    /// A settlement, read as far as its call; its answer follows.\n    Settle { call: u32 },\n` +
      "    /// An effect a platform performs, its bytes read past.\n    Platform,\n" +
      "    /// Any other effect, its bytes read past.\n    Passed,\n}\n\n" +
      `impl ${effect.name} {\n` +
      "    /// Reads one effect, deciding from its tag how much of it to decode: an effect the loop\n" +
      "    /// answers is decoded, any other left unread.\n" +
      `    pub fn peek(input: &mut Reader<'_>) -> Result<Result<${effect.name}, Unread>, Refusal> {\n` +
      `        Ok(match input.tag(${variants.length})? {\n${arms}        })\n    }\n}\n\n${skippers}`
    );
  }

  skipper(shape: Shape): string {
    const signature = "    pub fn skip(input: &mut Reader<'_>) -> Result<(), Refusal> {\n";
    let body: string;
    if (shape.kind === "struct") {
      body = shape.fields.map(([, e]) => `        ${this.skip(e)}\n`).join("");
    } else if (shape.kind === "union") {
      const skips = shape.variants.map(([, fields]) =>
        fields.map(([, e]) => `                ${this.skip(e)}\n`).join(""),
      );
      const carrying = skips.flatMap((each, at) => (each === "" ? [] : [at]));
      const [only] = carrying;
      const branch = (at: number) =>
        (skips[at] ?? "").replaceAll("                ", "            ");
      if (carrying.length === 1 && only !== undefined)
        body = `        if input.tag(${shape.variants.length})? == ${only} {\n${branch(only)}        }\n`;
      else if (carrying.length === skips.length && new Set(skips).size === 1)
        body = `        input.tag(${shape.variants.length})?;\n${(skips[0] ?? "").replaceAll("                ", "        ")}`;
      else if (shape.variants.length === 2 && carrying.length === 2)
        body = `        if input.tag(2)? == 0 {\n${branch(0)}        } else {\n${branch(1)}        }\n`;
      else {
        const arms = Rust.grouped(
          skips.map((each) => (each === "" ? "{}" : `{\n${each}            }`)),
        );
        body = `        match input.tag(${shape.variants.length})? {\n${arms}        }\n`;
      }
    } else {
      body = `        input.tag(${shape.values.length})?;\n`;
    }
    if (this.#held[shape.name] !== undefined) {
      const name = Rust.helper(shape.name);
      return `pub fn skip_${name}(input: &mut Reader<'_>) -> Result<(), Refusal> {\n${body}    Ok(())\n}\n`;
    }
    return `impl ${shape.name} {\n${signature}${body}        Ok(())\n    }\n}\n`;
  }

  source(): string {
    const binding = this.binding;
    const store = binding.operations.filter((op) => op.mode !== "core" && op.mode !== "read");
    const reading = binding.operations.filter((op) => op.mode === "read");
    const core = binding.operations.filter((op) => op.mode === "core");
    const native = binding.operations.filter((op) =>
      ["clock.read", "file.append", "transfer.append"].includes(op.path),
    );
    const read = binding.reached([
      ...binding.inputs,
      ...(binding.core.effect === undefined ? [] : [binding.core.effect]),
      ...native.flatMap((op) => (op.returns === undefined ? [] : [op.returns])),
    ]);
    const unions = new Set(
      binding.shapes.filter((shape) => shape.kind === "union").map((shape) => shape.name),
    );
    const written = binding.reached([
      ...native.flatMap((op) => op.args.map(([, e]) => e)),
      ...binding.effects,
      // The core's input is written by the JavaScript, Swift and Kotlin hosts. Rust matches a union
      // the input carries and never writes it, but writes the records it carries.
      ...binding.shapes
        .filter((shape) => shape.name === binding.core.input?.name)
        .flatMap((shape) => shape.expressions)
        .filter((expression) => [...expression.names].every((name) => !unions.has(name))),
    ]);
    const shapes = binding.shapes
      .map((shape) => this.shape(shape, written.has(shape.name), read.has(shape.name)))
      .join("\n");
    return (
      this.header +
      (shapes.includes("Cow<") ? "use std::borrow::Cow;\n" : "") +
      (shapes.includes("BTreeMap<") ? "use std::collections::BTreeMap;\n\n" : "") +
      "use crate::FRAME;\n" +
      "use crate::{Encoded, Message, Mode, Reader, Refusal, Reply, Value, Writer};\n\n" +
      `${shapes}\n` +
      `${this.peek()}${this.modes()}${this.store(store)}` +
      `${this.readings(reading)}\n${this.coreCall(core)}\n${this.helpers(native)}`
    );
  }
}
