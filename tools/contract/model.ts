// `BINDING_DECLARATION`'s model: type expressions, declared shapes, operations and the binding.
// Declaration order is the encoding: a union's variant and an operation are numbered by their
// place, so reordering either is a contract change like any other edit.
type Json = Record<string, unknown>;

const SCALARS = new Set([
  "bool",
  "flag",
  "u32",
  "u64",
  "i64",
  "f64",
  "bigint",
  "str",
  "text",
  "name",
  "id",
  "bytes",
  "value",
  "encoded",
  "b16",
  "b8",
  "b12",
  "b32",
  "b48",
  "b64",
  "b112",
  "true",
  "strOrFalse",
]);
const SUFFIXES: Array<[string, "list" | "map" | "option" | "nullable"]> = [
  ["|null", "nullable"],
  ["[]", "list"],
  ["{}", "map"],
  ["?", "option"],
];

/**
 * A scalar or a declared name, wrapped: `Scalar[]?` is an option of a list of `Scalar`.
 * `text` is a `str` that a Rust decoder lends from the buffer it reads rather than copying. `name`
 * is a `str` in ASCII, a Convex field name or an array index, which TypeScript reads as
 * `Reader.name` reads a field name: hash-shared, with no `TextDecoder` call. `id`
 * is a `str` holding a document id, one a device minted encoded as its table and sixteen bytes.
 * `encoded` is a `value` on the wire that Rust holds as its encoding (`value::Encoded`) rather than
 * a tree.
 * `true` and `strOrFalse` are an envelope's literal and its string that may be `false`, and `|null`
 * wraps what may be `null`; no binary codec writes them.
 * `b8` to `b112` are that many bytes with no length before them: a key, digest, nonce or
 * signature of a frozen layout, which Rust holds as an array.
 */
export class Expression {
  readonly kind: "scalar" | "named" | "list" | "map" | "option" | "nullable";
  readonly name: string;
  readonly inner: Expression | undefined;

  constructor(kind: Expression["kind"], name = "", inner?: Expression) {
    this.kind = kind;
    this.name = name;
    this.inner = inner;
  }

  static decode(text: string): Expression | undefined {
    for (const [suffix, kind] of SUFFIXES) {
      if (text.endsWith(suffix)) {
        const inner = Expression.decode(text.slice(0, -suffix.length));
        if (inner === undefined || (kind === "option" && inner.kind === "option")) return undefined;
        return new Expression(kind, "", inner);
      }
    }
    if (!/^[A-Za-z][A-Za-z0-9]*$/.test(text)) return undefined;
    return new Expression(SCALARS.has(text) ? "scalar" : "named", text);
  }

  get wrapped(): Expression {
    if (this.inner === undefined) throw new Error(`${this.name} wraps nothing`);
    return this.inner;
  }

  get names(): Set<string> {
    if (this.inner !== undefined) return this.inner.names;
    return new Set(this.kind === "named" ? [this.name] : []);
  }

  /** Every scalar the expression holds, through its wrappers. */
  get scalars(): Set<string> {
    if (this.inner !== undefined) return this.inner.scalars;
    return new Set(this.kind === "scalar" ? [this.name] : []);
  }
}

export type Fields = Array<[string, Expression]>;

const members = (data: unknown): Fields | undefined => {
  const fields: Fields = [];
  for (const [field, text] of Object.entries((data ?? {}) as Json)) {
    const expression = Expression.decode(String(text));
    if (expression === undefined) return undefined;
    fields.push([field, expression]);
  }
  return fields;
};

/** A struct's `fields`, a union's `variants` under its `tag`, or an enum's `values`. */
export class Shape {
  readonly name: string;
  readonly fields: Fields;
  readonly tag: string;
  readonly variants: Array<[string, Fields]>;
  readonly values: string[];

  constructor(
    name: string,
    parts: { fields?: Fields; tag?: string; variants?: Array<[string, Fields]>; values?: string[] },
  ) {
    this.name = name;
    this.fields = parts.fields ?? [];
    this.tag = parts.tag ?? "";
    this.variants = parts.variants ?? [];
    this.values = parts.values ?? [];
  }

  static decode(name: string, data: Json): Shape | undefined {
    if ("values" in data) {
      const values = (data.values as unknown[]).map(String);
      if (values.length === 0 || new Set(values).size !== values.length) return undefined;
      return new Shape(name, { values });
    }
    if ("variants" in data) {
      const variants: Array<[string, Fields]> = [];
      for (const [variant, declared] of Object.entries(data.variants as Json)) {
        const fields = members(declared);
        if (fields === undefined) return undefined;
        variants.push([variant, fields]);
      }
      return variants.length > 0
        ? new Shape(name, { tag: typeof data.tag === "string" ? data.tag : "", variants })
        : undefined;
    }
    const fields = members(data.fields);
    return fields !== undefined && fields.length > 0 ? new Shape(name, { fields }) : undefined;
  }

  get kind(): "enum" | "union" | "struct" {
    if (this.values.length > 0) return "enum";
    return this.variants.length > 0 ? "union" : "struct";
  }

  /** Every expression the shape holds: its fields', then each variant's. */
  get expressions(): Expression[] {
    return [...this.fields, ...this.variants.flatMap(([, fields]) => fields)].map(([, e]) => e);
  }

  get names(): Set<string> {
    return new Set(this.expressions.flatMap((expression) => [...expression.names]));
  }
}

const MODES = new Set(["store", "read", "core"]);

/** The effects a native platform performs itself, and the core inputs that complete them. */
export interface Performed {
  readonly effects: string[];
  readonly completions: string[];
  readonly loop: string[];
}

/** One operation of the call table: its receiver path, mode, arguments and return type. */
export class Operation {
  readonly path: string;
  readonly mode: string;
  readonly args: Fields;
  readonly returns: Expression | undefined;

  constructor(path: string, mode: string, args: Fields, returns: Expression | undefined) {
    this.path = path;
    this.mode = mode;
    this.args = args;
    this.returns = returns;
  }

  static decode(path: string, data: Json): Operation | undefined {
    const mode = typeof data.mode === "string" ? data.mode : "store";
    const args = members(data.args ?? {});
    const returns = data.returns ?? undefined;
    const result = typeof returns === "string" ? Expression.decode(returns) : undefined;
    if (!MODES.has(mode) || args === undefined) return undefined;
    if (returns !== undefined && result === undefined) return undefined;
    return new Operation(path, mode, args, result);
  }

  get names(): Set<string> {
    const expressions = this.args.map(([, e]) => e);
    if (this.returns !== undefined) expressions.push(this.returns);
    return new Set(expressions.flatMap((expression) => [...expression.names]));
  }
}

/**
 * `BINDING_DECLARATION`: the types, the call table, and the core's `input`
 * and `effect`, the types its host writes to `Core::exchange` and reads back.
 */
export class Exchange {
  readonly shapes: Shape[];
  readonly operations: Operation[];
  readonly core: { input?: Expression; effect?: Expression; pack?: Expression };
  readonly performer: Performed;

  constructor(
    shapes: Shape[],
    operations: Operation[],
    core: { input?: Expression; effect?: Expression; pack?: Expression } = {},
    performer: Performed = { effects: [], completions: [], loop: [] },
  ) {
    this.shapes = shapes;
    this.operations = operations;
    this.core = core;
    this.performer = performer;
  }

  static decode(data: Json): Exchange | undefined {
    const types = Object.entries(data.types as Json);
    const operations = Object.entries(data.operations as Json);
    const core = (data.core ?? {}) as Json;
    const named = (key: string): Expression | undefined =>
      typeof core[key] === "string" ? Expression.decode(core[key]) : undefined;
    const performer = (data.performer ?? {}) as Json;
    const listed = (key: string): string[] =>
      Array.isArray(performer[key]) ? performer[key].map(String) : [];
    const binding = new Exchange(
      types.flatMap(([name, declared]) => Shape.decode(name, declared as Json) ?? []),
      operations.flatMap(([path, declared]) => Operation.decode(path, declared as Json) ?? []),
      { input: named("input"), effect: named("effect"), pack: named("pack") },
      { effects: listed("effects"), completions: listed("completions"), loop: listed("loop") },
    );
    const counts = [binding.shapes.length, binding.operations.length];
    if (counts.join() !== [types.length, operations.length].join()) return undefined;
    return binding.valid ? binding : undefined;
  }

  /** The operations no receiver groups, called on the table itself. */
  get root(): Operation[] {
    return this.operations.filter((operation) => !operation.path.includes("."));
  }

  /** The operations grouped by the receiver their path names first, in declared order. */
  get receivers(): Map<string, Operation[]> {
    const grouped = new Map<string, Operation[]>();
    for (const operation of this.operations) {
      const [receiver, ...rest] = operation.path.split(".");
      if (receiver === undefined || rest.length === 0) continue;
      grouped.set(receiver, [...(grouped.get(receiver) ?? []), operation]);
    }
    return grouped;
  }

  get valid(): boolean {
    const declared = new Set(this.shapes.map((shape) => shape.name));
    const items = [...this.shapes, ...this.operations];
    const used = [
      ...items.flatMap((item) => [...item.names]),
      ...this.inputs.flatMap((e) => [...e.names]),
      ...this.effects.flatMap((e) => [...e.names]),
    ];
    const paths = this.operations.map((operation) => operation.path);
    return (
      used.every((name) => declared.has(name)) &&
      declared.size === this.shapes.length &&
      new Set(paths).size === paths.length &&
      paths.every((path) => /^[a-z][A-Za-z]*(\.[a-z][A-Za-z]*)?$/.test(path)) &&
      this.operations.every((operation) => MODES.has(operation.mode)) &&
      this.#variants(this.core.effect, this.performer.effects) &&
      this.#variants(this.core.effect, this.performer.loop) &&
      this.#variants(this.core.input, this.performer.completions) &&
      this.members.every((fields) => fields.every(([, e]) => !(e.inner && e.scalars.has("flag"))))
    );
  }

  /** Whether every name of `names` is a variant of the union `root` names. */
  #variants(root: Expression | undefined, names: string[]): boolean {
    if (names.length === 0) return true;
    const shape = this.shapes.find((declared) => declared.name === root?.name);
    const variants = new Set(shape?.variants.map(([name]) => name));
    return names.every((name) => variants.has(name));
  }

  /**
   * What the host writes: every operation's arguments, host answer and core input, and what its
   * packer writes into the pack the core installs from.
   */
  get inputs(): Expression[] {
    return [
      ...this.operations.flatMap((op) => op.args.map(([, e]) => e)),
      ...(this.core.input === undefined ? [] : [this.core.input]),
      ...(this.core.pack === undefined ? [] : [this.core.pack]),
    ];
  }

  /** What the artifact writes: every operation's answer, host call and core effect. */
  get effects(): Expression[] {
    return [
      ...this.operations.flatMap((op) => (op.returns === undefined ? [] : [op.returns])),
      ...(this.core.effect === undefined ? [] : [this.core.effect]),
    ];
  }

  /** Every field list: each struct's, variant's and operation's. */
  get members(): Fields[] {
    return [
      ...this.shapes.filter((shape) => shape.kind === "struct").map((shape) => shape.fields),
      ...this.shapes.flatMap((shape) => shape.variants.map(([, fields]) => fields)),
      ...this.operations.map((operation) => operation.args),
    ];
  }

  /** The declared types that name themselves, directly or through others. */
  get recursive(): Set<string> {
    return new Set(
      this.shapes
        .filter((shape) => this.reached(shape.expressions).has(shape.name))
        .map((shape) => shape.name),
    );
  }

  /** The declared types `roots` name, and every type those name in turn. */
  reached(roots: Expression[]): Set<string> {
    const shapes = new Map(this.shapes.map((shape) => [shape.name, shape]));
    const pending = [...roots];
    const found = new Set<string>();
    for (let expression = pending.pop(); expression; expression = pending.pop()) {
      if (expression.inner !== undefined) pending.push(expression.inner);
      else if (expression.kind === "named" && !found.has(expression.name)) {
        found.add(expression.name);
        pending.push(...(shapes.get(expression.name)?.expressions ?? []));
      }
    }
    return found;
  }
}
