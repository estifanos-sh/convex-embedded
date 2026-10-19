// The Rust side of the binding, `crates/binding/src/call.rs`, and of each declared record codec:
// every declared type with the encoder and decoder the artifact uses; `answer`, which reads a store
// call and answers it through the `Handler` trait; and `CoreCall`, answered through `CorePort`.
// A `document` is a slice of the call
// it arrived in, so a type that holds one, directly or through others, takes the lifetime `'a`.
import type { Binding, Expression, Fields, Operation, Shape } from "./binding.ts";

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
  i64: "i64",
  bigint: "i64",
  f64: "f64",
  str: "String",
  value: "Value",
  document: "&'a [u8]",
  bytes: "Vec<u8>",
  records: "Parts",
};
const WRITE: Record<string, string> = {
  bool: "out.bool(*{0})",
  flag: "out.bool(*{0})",
  u32: "out.u32(*{0})",
  i64: "out.i64(*{0})",
  bigint: "out.i64(*{0})",
  f64: "out.f64(*{0})",
  str: "out.str({0})",
  value: "Value::write({0}, out)",
  document: "out.raw(*{0})",
  bytes: "out.bytes({0})",
  records: "Parts::encode({0}, out)",
};
const READ: Record<string, string> = {
  bool: "input.bool()",
  flag: "input.bool()",
  u32: "input.u32()",
  i64: "input.i64()",
  bigint: "input.i64()",
  f64: "input.f64()",
  str: "input.str()",
  value: "Value::read(input)",
  document: "Value::span(input)",
  bytes: "input.bytes()",
  records: "Parts::decode(input)",
};
// A store operation borrows its bytes from the call they arrived in rather than copying them.
const BORROWED: Record<string, [string, string]> = { bytes: ["&[u8]", "input.slice()?"] };
const COPIED = new Set(["bool", "flag", "u32", "i64", "bigint", "f64"]);

export const snake = (name: string): string =>
  name.replaceAll(".", "_").replace(/[A-Z]/g, (letter) => `_${letter.toLowerCase()}`);

export const pascal = (name: string): string =>
  name
    .split(/[._]/)
    .map((part) => part.slice(0, 1).toUpperCase() + part.slice(1))
    .join("");

export class Rust {
  readonly binding: Binding;
  readonly header: string;
  readonly #borrowing: Set<string>;
  readonly #recursive: Set<string>;

  constructor(binding: Binding, header: string) {
    this.binding = binding;
    this.header = header;
    this.#recursive = binding.recursive;
    const direct = new Set(
      binding.shapes
        .filter((shape) => shape.expressions.some((e) => e.scalars.has("document")))
        .map((shape) => shape.name),
    );
    this.#borrowing = new Set(
      binding.shapes
        .filter(
          (shape) =>
            direct.has(shape.name) ||
            [...binding.reached(shape.expressions)].some((name) => direct.has(name)),
        )
        .map((shape) => shape.name),
    );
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

  generics(name: string, life = "'a"): string {
    return this.#borrowing.has(name) ? `<${life}>` : "";
  }

  type(expression: Expression, life = "'a"): string {
    switch (expression.kind) {
      case "scalar":
        return TYPES[expression.name].replace("'a", life);
      case "named":
        return `${expression.name}${this.generics(expression.name, life)}`;
      case "list":
        return `Vec<${this.type(expression.wrapped, life)}>`;
      case "map":
        return `BTreeMap<String, ${this.type(expression.wrapped, life)}>`;
      default:
        return `Option<${this.type(expression.wrapped, life)}>`;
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
        return `${place}.encode(out)`;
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
    return [this.type(expression, "'_"), this.read(expression)];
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
        return `${expression.name}::decode(input)`;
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
    const generics = this.generics(shape.name);
    const waiver =
      flags > 3
        ? '#[expect(clippy::struct_excessive_bools, reason = "a declared record\'s flags")]\n'
        : "";
    return (
      `#[derive(Clone, Debug, PartialEq)]\n${waiver}pub struct ${shape.name}${generics} {\n` +
      `${this.members(shape.fields)}}\n\n` +
      `impl${generics} ${shape.name}${generics} {\n` +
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
    const life = this.#borrowing.has(shape.name) ? "'a" : "'_";
    const signature = `    pub fn decode(input: &mut Reader<${life}>) -> Result<Self, Refusal> {\n`;
    if (!this.#recursive.has(shape.name)) return `${signature}        Ok(${body})\n    }\n`;
    return (
      `${signature}        Self::nested(input, 0)\n    }\n\n` +
      `    fn nested(input: &mut Reader<${life}>, depth: usize) -> Result<Self, Refusal> {\n` +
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

  union(shape: Shape, writes: boolean, reads: boolean): string {
    const variants = shape.variants.map(([name, fields]): [string, Fields] => [
      pascal(name),
      fields,
    ]);
    const declared = variants.map(([name, fields]) => this.declared(name, fields)).join("");
    const encodes = variants
      .map(
        ([name, fields], index) =>
          `            Self::${name}${this.bind(fields)} => {\n` +
          `                out.u64(${index});\n` +
          fields.map(([f, e]) => `                ${this.write(e, this.field(f))};\n`).join("") +
          "            }\n",
      )
      .join("");
    const render = this.render(shape);
    const decodes = Rust.arms(
      variants.map(([name, fields]) => [name, this.literal(fields, render)]),
    );
    const generics = this.generics(shape.name);
    return (
      `#[derive(Clone, Debug, PartialEq)]\npub enum ${shape.name}${generics} {\n${declared}}\n\n` +
      `impl${generics} ${shape.name}${generics} {\n` +
      Rust.codec(
        `    pub fn encode(&self, out: &mut Writer) {\n        match self {\n${encodes}` +
          "        }\n    }\n",
        this.decoder(shape, `match input.tag(${variants.length})? {\n${decodes}        }`),
        writes,
        reads,
      ) +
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

  shape(shape: Shape, writes: boolean, reads: boolean): string {
    switch (shape.kind) {
      case "struct":
        return this.struct(shape, writes, reads);
      case "union":
        return this.union(shape, writes, reads);
      default:
        return this.enum(shape, writes, reads);
    }
  }

  /** A declared record's codec module: its types, read, and written if `writes`. */
  record(writes: boolean): string {
    const shapes = this.binding.shapes.map((shape) => this.shape(shape, writes, true)).join("\n");
    const scalars = new Set(
      this.binding.members.flatMap((fields) => fields.flatMap(([, e]) => [...e.scalars])),
    );
    const names = [
      "Reader",
      "Refusal",
      ...(scalars.has("value") || scalars.has("document") ? ["Value"] : []),
      ...(writes ? ["Writer"] : []),
    ].join(", ");
    return (
      this.header +
      '#![allow(clippy::too_many_lines, reason = "one arm per declared variant")]\n\n' +
      `use value::{${names}};\n\n${shapes}`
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

  signature(operation: Operation, settled = false): string {
    const args = operation.args
      .map(([n, e]) => `, ${this.field(n)}: ${settled ? this.type(e, "'_") : this.parameter(e)[0]}`)
      .join("");
    if (!settled && Rust.streamed(operation)) {
      return (
        `fn ${snake(operation.path)}(&self${args}, reply: &mut Vec<u8>) ` +
        "-> Result<bool, Failure>"
      );
    }
    const returns = operation.returns === undefined ? "()" : this.type(operation.returns);
    if (settled) return `fn ${snake(operation.path)}(&self${args}, settle: Settle<${returns}>)`;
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
      "            Err(failure) => Reply::failed(failure).into(),\n        }"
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
        "        Err(failure) => Reply::failed(failure).into(),\n    })\n}\n\n"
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
    const read = this.type(argument.wrapped, "'_");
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

  corePort(operations: Operation[]): string {
    const table = this.binding.operations;
    const methods = operations.map((op) => `    ${this.signature(op, true)};\n`).join("");
    const variants = operations.map((op): [string, Operation] => [pascal(op.path), op]);
    const declared = variants.map(([v, op]) => this.declared(v, op.args)).join("");
    const reads = variants
      .map(
        ([v, op]) =>
          `            ${table.indexOf(op)} => Self::${v}${this.literal(op.args, "read")},\n`,
      )
      .join("");
    const answers = variants
      .map(([v, op]) => {
        const names = this.names(op.args);
        return (
          `            Self::${v}${this.bind(op.args)} => {\n                port.${snake(op.path)}(` +
          `${names}${names ? ", " : ""}Box::new(move |result| {\n                    settle(reply_${snake(op.path)}(result));\n                }));\n            }\n`
        );
      })
      .join("");
    const replies = operations
      .map(
        (op) =>
          `fn reply_${snake(op.path)}(result: Result<` +
          `${op.returns === undefined ? "()" : this.type(op.returns)}, Failure>) -> Message {\n` +
          `    ${this.reply(op, "result")}\n}\n\n`,
      )
      .join("");
    return (
      "/// One call's answer, settled once, from whichever thread answers it.\n" +
      "pub type Settle<T> = Box<dyn FnOnce(Result<T, Failure>) + Send>;\n\n" +
      "/// Each core pipe call settles once on its owner's thread.\n" +
      `pub trait CorePort {\n${methods}}\n\n` +
      `#[derive(Clone, Debug, PartialEq)]\npub enum CoreCall {\n${declared}}\n\n` +
      "impl CoreCall {\n" +
      "    pub fn decode(request: &[u8]) -> Result<Self, Refusal> {\n" +
      "        let mut reader = Reader::new(request);\n" +
      "        let input = &mut reader;\n" +
      "        let call = match input.u64()? {\n" +
      `${reads}            _ => return Err(Refusal::operation()),\n        };\n` +
      "        input.finish()?;\n        Ok(call)\n    }\n\n" +
      "    pub fn answer(self, port: &dyn CorePort, settle: Box<dyn FnOnce(Message) + Send>) {\n" +
      `        match self {\n${answers}        }\n    }\n}\n\n${replies}`
    );
  }

  static copied(expression: Expression): boolean {
    return expression.kind === "scalar" && COPIED.has(expression.name);
  }

  /** A host argument's type: a scalar by value, anything else borrowed. */
  argument(expression: Expression): string {
    if (Rust.copied(expression)) return this.type(expression, "'_");
    if (expression.kind === "scalar") return expression.name === "bytes" ? "&[u8]" : "&str";
    if (expression.kind === "list") return `&[${this.type(expression.wrapped, "'_")}]`;
    return `&${this.type(expression, "'_")}`;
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

  source(): string {
    const binding = this.binding;
    const store = binding.operations.filter((op) => op.mode !== "core" && op.mode !== "read");
    const reading = binding.operations.filter((op) => op.mode === "read");
    const core = binding.operations.filter((op) => op.mode === "core");
    const native = binding.operations.filter((op) =>
      ["clock.read", "read", "file.append", "transfer.chunk", "transfer.append"].includes(op.path),
    );
    const read = binding.reached([
      ...binding.inputs,
      ...(binding.core.effect === undefined ? [] : [binding.core.effect]),
      ...native.flatMap((op) => (op.returns === undefined ? [] : [op.returns])),
    ]);
    const written = binding.reached([
      ...native.flatMap((op) => op.args.map(([, e]) => e)),
      ...binding.effects,
      ...(binding.core.input === undefined ? [] : [binding.core.input]),
    ]);
    const shapes = binding.shapes
      .map((shape) => this.shape(shape, written.has(shape.name), read.has(shape.name)))
      .join("\n");
    return (
      this.header +
      (shapes.includes("BTreeMap<") ? "use std::collections::BTreeMap;\n\n" : "") +
      "use crate::FRAME;\n" +
      "use crate::{Failure, Message, Mode, Parts, Reader, Refusal, Reply, Value, Writer};\n\n" +
      `${shapes}\n` +
      `${this.modes()}${this.store(store)}` +
      `${this.readings(reading)}\n${this.corePort(core)}\n${this.helpers(native)}`
    );
  }
}
