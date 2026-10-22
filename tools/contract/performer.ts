// The C side of a native platform's performer, `crates/host/src/abi/c/performer.rs`: the table of
// function pointers a platform fills, one per effect `BINDING_DECLARATION.performer` names, each
// handed that effect's fields borrowed for the call, and `app` for every other effect; and one
// `cem_<input>` per completion it names, each taking its input's fields from C. cbindgen writes
// both into the host's C header. A field crosses as C holds it: a number or a flag as itself, text
// and bytes as a `CemSlice` (a null pointer for one absent), an enum as its `u32` index, a record
// as its own struct (by pointer when optional, null when absent), a list as a pointer and a
// length, and an optional number as a `has_` flag beside its value.
import type { Binding, Expression, Fields, Shape } from "./binding.ts";
import { Rust, pascal, snake } from "./rust.ts";

const NUMBERS: Record<string, string> = {
  bool: "bool",
  flag: "bool",
  u32: "u32",
  i64: "i64",
  bigint: "i64",
  f64: "f64",
};
const SLICES = new Set(["str", "bytes"]);

/** One C field of a lowered value: its name, its C type, and the Rust expression that fills it. */
type Field = [name: string, type: string, value: string];

/** Whether lifting `values` calls a function that reads what C lent. */
const unsafe = (values: string): boolean =>
  /(?<![.\w])(text|bytes|optional_text|optional_bytes|pointed|items)\(|lift_\w+\(&|\|value\| lift_/.test(
    values,
  );
/** `statement` with `values` read in an unsafe block where they need one, at `indent`. */
const guarded = (indent: string, statement: (values: string) => string, values: string): string =>
  unsafe(values)
    ? `${indent}// SAFETY: the caller's contract above.\n${indent}${statement(`unsafe { ${values} }`)}`
    : `${indent}${statement(values)}`;

const upper = (name: string): string => snake(name).replace(/^_/, "").toUpperCase();
const lower = (name: string): string => snake(name).replace(/^_/, "");

export class Performer {
  readonly #binding: Binding;
  readonly #header: string;
  readonly #rust: Rust;
  readonly #shapes: Map<string, Shape>;
  #locals = 0;

  constructor(binding: Binding, header: string) {
    this.#binding = binding;
    this.#header = header;
    this.#rust = new Rust(binding, header);
    this.#shapes = new Map(binding.shapes.map((shape) => [shape.name, shape]));
  }

  #shape(name: string): Shape {
    const shape = this.#shapes.get(name);
    if (shape === undefined) throw new Error(`the performer names no declared ${name}`);
    return shape;
  }

  #variants(root: Expression | undefined, names: string[]): Array<[string, Fields]> {
    const variants = new Map(root === undefined ? [] : this.#shape(root.name).variants);
    return names.map((name) => {
      const fields = variants.get(name);
      if (fields === undefined) throw new Error(`the core declares no ${name}`);
      return [name, fields];
    });
  }

  get #effects(): Array<[string, Fields]> {
    return this.#variants(this.#binding.core.effect, this.#binding.performer.effects);
  }

  get #completions(): Array<[string, Fields]> {
    return this.#variants(this.#binding.core.input, this.#binding.performer.completions);
  }

  /** The declared shapes the fields of `variants` reach, in declaration order. */
  #reached(variants: Array<[string, Fields]>): Shape[] {
    const reached = this.#binding.reached(
      variants.flatMap(([, fields]) => fields.map(([, expression]) => expression)),
    );
    return this.#binding.shapes.filter((shape) => reached.has(shape.name));
  }

  /** The C fields `expression` is held in under `name`. */
  #declare(name: string, expression: Expression): Array<[string, string]> {
    const field = this.#rust.field(name);
    if (expression.kind === "scalar" && expression.name in NUMBERS)
      return [[field, NUMBERS[expression.name]]];
    if (expression.kind === "scalar" && SLICES.has(expression.name)) return [[field, "CemSlice"]];
    if (expression.kind === "named") {
      const shape = this.#shape(expression.name);
      if (shape.kind === "enum") return [[field, "u32"]];
      if (shape.kind === "struct") return [[field, `Cem${shape.name}`]];
    }
    if (expression.kind === "option") {
      const inner = expression.wrapped;
      if (inner.kind === "scalar" && SLICES.has(inner.name)) return [[field, "CemSlice"]];
      if (inner.kind === "scalar" && inner.name in NUMBERS)
        return [
          [`has_${lower(name)}`, "bool"],
          [field, NUMBERS[inner.name]],
        ];
      if (inner.kind === "named" && this.#shape(inner.name).kind === "struct")
        return [[field, `*const Cem${inner.name}`]];
    }
    if (expression.kind === "list" && expression.wrapped.kind === "named")
      return [
        [field, `*const Cem${expression.wrapped.name}`],
        [`${lower(name)}_len`, "usize"],
      ];
    throw new Error(`the performer cannot hand C the ${expression.kind} ${name}`);
  }

  #struct(name: string, fields: Fields): string {
    const members = fields
      .flatMap(([field, expression]) => this.#declare(field, expression))
      .map(([field, type]) => `    pub ${field}: ${type},\n`)
      .join("");
    return `#[repr(C)]\npub struct ${name} {\n${members}}\n\n`;
  }

  #constants(shape: Shape): string {
    return shape.values
      .map((value, at) => `pub const CEM_${upper(shape.name)}_${upper(value)}: u32 = ${at};\n`)
      .join("");
  }

  static #lowerer(shape: Shape): string {
    const arms = shape.values
      .map((value, at) => `        ${shape.name}::${pascal(value)} => ${at},\n`)
      .join("");
    return (
      `const fn lower_${lower(shape.name)}(value: ${shape.name}) -> u32 {\n` +
      `    match value {\n${arms}    }\n}\n\n`
    );
  }

  static #enumLifter(shape: Shape): string {
    const arms = shape.values
      .map((value, at) => `        ${at} => Ok(${shape.name}::${pascal(value)}),\n`)
      .join("");
    return (
      `fn lift_${lower(shape.name)}(value: u32) -> BridgeResult<${shape.name}> {\n` +
      `    match value {\n${arms}        _ => Err(unknown("${shape.name}")),\n    }\n}\n\n`
    );
  }

  /**
   * The C fields that hold the value at `path`, a place (`reference` when it is a reference
   * bound by a match), pushing each list it lowers onto `locals`, which the fields borrow.
   */
  #lower(
    name: string,
    expression: Expression,
    path: string,
    reference: boolean,
    locals: string[],
  ): Field[] {
    const declared = this.#declare(name, expression);
    const [[field, type]] = declared;
    if (expression.kind === "scalar" && expression.name in NUMBERS)
      return [[field, type, reference ? `*${path}` : path]];
    if (expression.kind === "scalar")
      return [
        [field, type, `CemSlice::of(${path}${expression.name === "str" ? ".as_bytes()" : ""})`],
      ];
    if (expression.kind === "named") {
      const shape = this.#shape(expression.name);
      if (shape.kind === "enum")
        return [[field, type, `lower_${lower(shape.name)}(${reference ? `*${path}` : path})`]];
      return [[field, type, this.#literal(shape, path, locals)]];
    }
    if (expression.kind === "option") {
      const inner = expression.wrapped;
      if (inner.kind === "scalar" && inner.name === "str")
        return [[field, type, `CemSlice::maybe(${path}.as_deref().map(str::as_bytes))`]];
      if (inner.kind === "scalar" && inner.name === "bytes")
        return [[field, type, `CemSlice::maybe(${path}.as_deref())`]];
      if (inner.kind === "scalar") {
        const [[flag], [value, number]] = declared;
        return [
          [flag, "bool", `${path}.is_some()`],
          [value, number, `${path}.unwrap_or_default()`],
        ];
      }
      const local = `held${this.#locals++}`;
      const literal = this.#literal(this.#shape(inner.name), "value", locals);
      locals.push(`let ${local} = ${path}.as_ref().map(|value| ${literal});\n`);
      return [[field, type, `${local}.as_ref().map_or(std::ptr::null(), std::ptr::from_ref)`]];
    }
    const element = this.#shape(expression.wrapped.name);
    const local = `items${this.#locals++}`;
    const nested: string[] = [];
    const literal = this.#literal(element, "value", nested);
    if (nested.length > 0) throw new Error(`the performer cannot lower lists in ${element.name}`);
    locals.push(
      `let ${local}: Vec<Cem${element.name}> = ${path}.iter().map(|value| ${literal}).collect();\n`,
    );
    return [
      [field, type, `${local}.as_ptr()`],
      [declared[1][0], "usize", `${local}.len()`],
    ];
  }

  #literal(shape: Shape, path: string, locals: string[]): string {
    const fields = shape.fields
      .flatMap(([name, expression]) =>
        this.#lower(name, expression, `${path}.${this.#rust.field(name)}`, false, locals),
      )
      .map(([field, , value]) => `${field}: ${value}`)
      .join(", ");
    return `Cem${shape.name} { ${fields} }`;
  }

  /** The Rust value the C fields of `name` in `input` hold, read under the caller's contract. */
  #lift(name: string, expression: Expression, input: string): string {
    const place = `${input}.${this.#rust.field(name)}`;
    if (expression.kind === "scalar" && expression.name in NUMBERS) return place;
    if (expression.kind === "scalar")
      return expression.name === "str" ? `text(${place})?` : `bytes(${place})?`;
    if (expression.kind === "named") {
      const shape = this.#shape(expression.name);
      return shape.kind === "enum"
        ? `lift_${lower(shape.name)}(${place})?`
        : `lift_${lower(shape.name)}(&${place})?`;
    }
    if (expression.kind === "option") {
      const inner = expression.wrapped;
      if (inner.kind === "scalar" && inner.name === "str") return `optional_text(${place})?`;
      if (inner.kind === "scalar" && inner.name === "bytes") return `optional_bytes(${place})?`;
      if (inner.kind === "scalar") return `${input}.has_${lower(name)}.then_some(${place})`;
      return `pointed(${place}).map(|value| lift_${lower(inner.name)}(value)).transpose()?`;
    }
    const element = lower(expression.wrapped.name);
    return (
      `items(${place}, ${input}.${lower(name)}_len)?.iter()` +
      `.map(|value| lift_${element}(value)).collect::<BridgeResult<Vec<_>>>()?`
    );
  }

  #lifter(shape: Shape): string {
    const fields = shape.fields
      .map(
        ([field, expression]) =>
          `${this.#rust.field(field)}: ${this.#lift(field, expression, "input")}`,
      )
      .join(", ");
    return (
      "/// # Safety\n///\n/// Every slice and pointer `input` holds is valid for the call.\n" +
      `unsafe fn lift_${lower(shape.name)}(input: &Cem${shape.name}) -> BridgeResult<${shape.name}> {\n` +
      `${guarded("    ", (values) => values, `Ok(${shape.name} { ${fields} })`)}\n}\n\n`
    );
  }

  #table(): string {
    const slots = this.#effects
      .map(
        ([name]) =>
          `    pub ${this.#rust.field(name)}: extern "C" fn(*mut c_void, *const Cem${pascal(name)}Effect),\n`,
      )
      .join("");
    const arms = this.#effects
      .map(([name, fields]) => {
        const locals: string[] = [];
        const lowered = fields.flatMap(([field, expression]) =>
          this.#lower(field, expression, this.#rust.field(field), true, locals),
        );
        const bound = fields.map(([field]) => this.#rust.field(field)).join(", ");
        const literal = lowered.map(([field, , value]) => `${field}: ${value}`).join(", ");
        return (
          `        CoreEffect::${pascal(name)} { ${bound} } => {\n` +
          locals.map((local) => `            ${local}`).join("") +
          `            let effect = Cem${pascal(name)}Effect { ${literal} };\n` +
          `            (self.${this.#rust.field(name)})(self.context, std::ptr::from_ref(&effect));\n` +
          "            false\n        }\n"
        );
      })
      .join("");
    return (
      "/// What a platform performs for its store's core, filled by the platform and handed to its\n" +
      "/// open: one function per effect it performs, each called on the store's thread with the\n" +
      "/// effect borrowed for the call, which starts the work and returns; `app`, handed the reply\n" +
      "/// that holds every other effect of a turn in order (a failed reply once the store failed),\n" +
      "/// which the platform frees with `cem_buffer_free`; and `release`, called once, last, when\n" +
      "/// the store has closed. Each is handed `context`.\n" +
      "#[repr(C)]\npub struct CemPerformer {\n    pub context: *mut c_void,\n" +
      `${slots}    pub app: extern "C" fn(*mut c_void, CemBuffer),\n` +
      '    pub release: extern "C" fn(*mut c_void),\n}\n\n' +
      "// SAFETY: `cem_open_path`'s contract requires each function to accept `context` on any thread.\n" +
      "unsafe impl Send for CemPerformer {}\n\n" +
      "impl CemPerformer {\n" +
      "    /// Starts the effect if the platform performs it: whether the application's reply keeps it.\n" +
      "    fn perform(&self, effect: &CoreEffect) -> bool {\n" +
      `        match effect {\n${arms}            _ => true,\n        }\n    }\n}\n\n` +
      "impl Performer for CemPerformer {\n" +
      "    fn perform(&mut self, turn: Turn) {\n" +
      "        if let Some(reply) = turn.reply(&mut |effect| Self::perform(self, effect)) {\n" +
      "            (self.app)(self.context, CemBuffer::from_vec(reply));\n        }\n    }\n\n" +
      "    fn failed(&mut self, failure: &Failure) {\n" +
      "        (self.app)(self.context, CemBuffer::from_vec(Reply::failed(failure)));\n    }\n}\n\n" +
      "impl Drop for CemPerformer {\n    fn drop(&mut self) {\n" +
      "        (self.release)(self.context);\n    }\n}\n\n"
    );
  }

  #completion(name: string, fields: Fields): string {
    const shape = `Cem${pascal(name)}Input`;
    const values = fields
      .map(
        ([field, expression]) =>
          `${this.#rust.field(field)}: ${this.#lift(field, expression, "input")}`,
      )
      .join(", ");
    return (
      `/// Hands the core the \`${name}\` input \`input\` holds.\n///\n` +
      "/// On failure this writes a UTF-8 error into `error` when it is non-null.\n///\n" +
      "/// # Safety\n///\n" +
      `/// \`input\` points to a \`${shape}\` whose slices and pointers are valid for this call, and a\n` +
      "/// non-null `error` to writable `CemBuffer` storage.\n" +
      "#[unsafe(no_mangle)]\n" +
      `pub unsafe extern "C" fn cem_${lower(name)}(handle: u64, input: *const ${shape}, error: *mut CemBuffer) {\n` +
      "    ffi_result(error, || {\n" +
      "        // SAFETY: the caller's contract above.\n" +
      "        let input = unsafe { pointed(input) }.ok_or_else(absent)?;\n" +
      `${guarded("        ", (values) => `let input = ${values};`, `CoreInput::${pascal(name)} { ${values} }`)}\n` +
      "        Ok(Host::find(handle).give(vec![input])?)\n" +
      "    });\n}\n\n"
    );
  }

  source(): string {
    const lowered = this.#reached(this.#effects);
    const lifted = this.#reached(this.#completions);
    const shapes = this.#binding.shapes.filter(
      (shape) => lowered.includes(shape) || lifted.includes(shape),
    );
    const records = shapes
      .filter((shape) => shape.kind === "struct")
      .map((shape) => this.#struct(`Cem${shape.name}`, shape.fields))
      .join("");
    const constants = shapes
      .filter((shape) => shape.kind === "enum")
      .map((shape) => this.#constants(shape))
      .join("");
    const effects = this.#effects
      .map(([name, fields]) => this.#struct(`Cem${pascal(name)}Effect`, fields))
      .join("");
    const inputs = this.#completions
      .map(([name, fields]) => this.#struct(`Cem${pascal(name)}Input`, fields))
      .join("");
    const lifters = lifted
      .map((shape) => (shape.kind === "enum" ? Performer.#enumLifter(shape) : this.#lifter(shape)))
      .join("");
    const lowerers = lowered
      .filter((shape) => shape.kind === "enum")
      .map((shape) => Performer.#lowerer(shape))
      .join("");
    const completions = this.#completions
      .map(([name, fields]) => this.#completion(name, fields))
      .join("");
    const named = [...lifted, ...lowered.filter((shape) => shape.kind === "enum")].map(
      (shape) => shape.name,
    );
    const imported = [...new Set(named)].toSorted();
    const body = `${records}${constants}\n${effects}${inputs}${this.#table()}${lowerers}${lifters}${completions}`;
    const helpers = [
      "absent",
      "bytes",
      "ffi_result",
      "items",
      "optional_bytes",
      "optional_text",
      "pointed",
      "text",
      "unknown",
    ].filter((helper) => new RegExp(`(?<![.\\w])${helper}[()]`).test(body));
    return (
      this.#header +
      "use std::ffi::c_void;\n\n" +
      `use binding::{CoreEffect, CoreInput, Failure, Reply, ${imported.join(", ")}};\n\n` +
      `use super::{${[...helpers, "CemBuffer", "CemSlice"].join(", ")}};\n` +
      "use crate::abi::BridgeResult;\n" +
      "use crate::{Host, Performer, Turn};\n\n" +
      body
    );
  }
}
