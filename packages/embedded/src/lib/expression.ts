import { CommitTsPlaceholder, jsonToConvex, type JSONValue, type Value } from "convex/values";

import { base64 } from "./base64";
import { EmbeddedInvalidArgumentError } from "./error";
import { record } from "./record";

type Maybe = Value | undefined;
type Comparison = "$eq" | "$neq" | "$lt" | "$lte" | "$gt" | "$gte";
type Arithmetic = "$add" | "$sub" | "$mul" | "$div" | "$mod";

type Node =
  | { kind: "compare"; op: Comparison; left: Node; right: Node }
  | { kind: "arithmetic"; op: Arithmetic; left: Node; right: Node }
  | { kind: "neg" | "not"; inner: Node }
  | { kind: "and" | "or"; terms: Node[] }
  | { kind: "field"; path: string[] }
  | { kind: "literal"; value: Maybe };

const COMPARISONS: readonly string[] = ["$eq", "$neq", "$lt", "$lte", "$gt", "$gte"];
const ARITHMETIC: Readonly<Record<string, string>> = {
  $add: "add",
  $sub: "subtract",
  $mul: "multiply",
  $div: "divide",
  $mod: "mod",
};
const MIN_INT64 = -(2n ** 63n);
const MAX_INT64 = 2n ** 63n - 1n;
const MAX_IDENTIFIER_LEN = 64;
const IDENTIFIER = /^[A-Za-z0-9_]$/u;
const MAX_FIELD_NAME_LENGTH = 1024;
/** The characters Rust's `str` `Debug` writes as `\u{...}` (`char::escape_debug_ext`). */
const ESCAPED =
  /[\p{Cc}\p{Co}\p{Cs}\p{Cf}\p{Cn}\p{White_Space}\p{Grapheme_Extend}\p{Default_Ignorable_Code_Point}]/u;

/**
 * Convex's filter expression as `.filter` serializes it (convex-js `filter_builder_impl.ts`),
 * evaluated as convex-backend evaluates it (`crates/common/src/query.rs` `Expression::eval`): the
 * operations, the value order and the refusals, word for word. The device store evaluates the
 * same expression in Rust (`crates/storage/src/query/expression.rs`), held equal to this one by
 * parity; this one serves the deployment's rebuilt pages and the rows the device reads in
 * JavaScript, a search's and a virtual system table's.
 */
export class Expression {
  private constructor(private readonly node: Node) {}

  /** The expression `json` serializes; a shape `.filter` never writes is refused. */
  static decode(json: JSONValue): Expression {
    return new Expression(parse(json));
  }

  /** Whether `doc` passes: the expression must evaluate to a boolean. */
  passes(doc: Record<string, unknown>): boolean {
    return boolean(evaluate(this.node, doc));
  }
}

function malformed(): never {
  throw new EmbeddedInvalidArgumentError("invalid filter expression");
}

function parse(json: JSONValue): Node {
  const fields = record(json);
  const entries = fields === undefined ? [] : Object.entries(fields);
  const [entry] = entries;
  if (entry === undefined || entries.length !== 1 || Array.isArray(json)) malformed();
  const [op, operand] = entry;
  const pair = (): [Node, Node] => {
    if (!Array.isArray(operand) || operand.length !== 2) malformed();
    const [left, right] = operand as [JSONValue, JSONValue];
    return [parse(left), parse(right)];
  };
  if (COMPARISONS.includes(op)) {
    const [left, right] = pair();
    return { kind: "compare", op: op as Comparison, left, right };
  }
  if (op in ARITHMETIC) {
    const [left, right] = pair();
    return { kind: "arithmetic", op: op as Arithmetic, left, right };
  }
  switch (op) {
    case "$neg":
      return { kind: "neg", inner: parse(operand as JSONValue) };
    case "$not":
      return { kind: "not", inner: parse(operand as JSONValue) };
    case "$and":
    case "$or":
      if (!Array.isArray(operand)) malformed();
      return { kind: op === "$and" ? "and" : "or", terms: operand.map(parse) };
    case "$field":
      if (typeof operand !== "string") malformed();
      return { kind: "field", path: fieldPath(operand) };
    case "$literal":
      return { kind: "literal", value: literal(operand as JSONValue) };
    default:
      return malformed();
  }
}

function literal(json: JSONValue): Maybe {
  const fields = record(json);
  if (fields !== undefined && Object.keys(fields).length === 1 && "$undefined" in fields)
    return undefined;
  return jsonToConvex(json);
}

function refuse(message: string): never {
  throw new EmbeddedInvalidArgumentError(message);
}

/** convex-backend `FieldPath::from_str`. */
function fieldPath(path: string): string[] {
  const trimmed = path.replace(/^\.+|\.+$/gu, "");
  if (trimmed === "") refuse(`Empty path ${path}`);
  return trimmed.split(".").map((name) => {
    if (name.startsWith("$")) refuse(`Field name ${name} starts with '$', which is reserved.`);
    const bad = first(name, (code) => code > 0x7f || code < 0x20 || code === 0x7f);
    if (bad !== undefined)
      refuse(
        `Field name ${name} has invalid character ${quote(bad, "'")}: Field names can only contain non-control ASCII characters`,
      );
    if (name.length > MAX_FIELD_NAME_LENGTH)
      refuse(`Field name is too long (${name.length} > maximum ${MAX_FIELD_NAME_LENGTH})`);
    const [lead] = name;
    if (lead === undefined) refuse("Identifier cannot be empty");
    if (!/[A-Za-z_]/u.test(lead))
      refuse(
        `Invalid first character ${quote(lead, "'")} in ${name}: Identifiers must start with an alphabetic character or underscore`,
      );
    const invalid = first(name.slice(1), (code) => !IDENTIFIER.test(String.fromCodePoint(code)));
    if (invalid !== undefined)
      refuse(
        `Identifier ${name} has invalid character ${quote(invalid, "'")}: Identifiers can only contain alphanumeric characters or underscores`,
      );
    if (name.length > MAX_IDENTIFIER_LEN)
      refuse(`Identifier is too long (${name.length} > maximum ${MAX_IDENTIFIER_LEN})`);
    if (/^_+$/u.test(name)) refuse(`Identifier ${name} cannot have exclusively underscores`);
    return name;
  });
}

/** The first character of `text` whose code point `test` holds for. */
function first(text: string, test: (code: number) => boolean): string | undefined {
  for (const c of text) if (test(c.codePointAt(0) ?? 0)) return c;
  return undefined;
}

function evaluate(node: Node, doc: Record<string, unknown>): Maybe {
  switch (node.kind) {
    case "field":
      return field(doc, node.path);
    case "literal":
      return node.value;
    case "compare": {
      const order = compare(evaluate(node.left, doc), evaluate(node.right, doc));
      switch (node.op) {
        case "$eq":
          return order === 0;
        case "$neq":
          return order !== 0;
        case "$lt":
          return order < 0;
        case "$lte":
          return order <= 0;
        case "$gt":
          return order > 0;
        case "$gte":
          return order >= 0;
      }
      break;
    }
    case "arithmetic":
      return arithmetic(node.op, evaluate(node.left, doc), evaluate(node.right, doc));
    case "neg": {
      const value = evaluate(node.inner, doc);
      if (typeof value === "bigint") {
        if (value === MIN_INT64)
          refuse(`Cannot negate ${value}: the result is out of range for Int64`);
        return -value;
      }
      if (typeof value === "number") return -value;
      return refuse(`Cannot negate ${shown(value)} (type ${typeName(value)})`);
    }
    case "and":
      for (const term of node.terms) if (!boolean(evaluate(term, doc))) return false;
      return true;
    case "or":
      for (const term of node.terms) if (boolean(evaluate(term, doc))) return true;
      return false;
    case "not":
      return !boolean(evaluate(node.inner, doc));
  }
  return undefined;
}

function field(doc: Record<string, unknown>, path: readonly string[]): Maybe {
  let current: unknown = doc;
  for (const name of path) {
    const fields = plain(current);
    if (fields === undefined || !Object.hasOwn(fields, name)) return undefined;
    current = fields[name];
  }
  return current as Maybe;
}

function plain(value: unknown): Record<string, unknown> | undefined {
  if (Array.isArray(value) || value instanceof ArrayBuffer) return undefined;
  return record(value);
}

function arithmetic(op: Arithmetic, left: Maybe, right: Maybe): Value {
  const verb = ARITHMETIC[op] ?? "";
  if (typeof left === "bigint" && typeof right === "bigint") {
    const result = integers(op, left, right);
    if (result === undefined)
      refuse(
        right === 0n
          ? `Cannot ${verb} ${left} by zero`
          : `Cannot ${verb} ${left} and ${right}: the result is out of range for Int64`,
      );
    return result;
  }
  if (typeof left === "number" && typeof right === "number") {
    switch (op) {
      case "$add":
        return left + right;
      case "$sub":
        return left - right;
      case "$mul":
        return left * right;
      case "$div":
        return left / right;
      case "$mod":
        return left % right;
    }
  }
  return refuse(
    `Cannot ${verb} ${shown(left)} (type ${typeName(left)}) and ${shown(right)} (type ${typeName(right)})`,
  );
}

function integers(op: Arithmetic, left: bigint, right: bigint): bigint | undefined {
  if ((op === "$div" || op === "$mod") && right === 0n) return undefined;
  const result =
    op === "$add"
      ? left + right
      : op === "$sub"
        ? left - right
        : op === "$mul"
          ? left * right
          : op === "$div"
            ? left / right
            : left % right;
  // Rust's `checked_rem` refuses `MIN % -1`, whose quotient overflows.
  if (op === "$mod" && left === MIN_INT64 && right === -1n) return undefined;
  return result < MIN_INT64 || result > MAX_INT64 ? undefined : result;
}

function boolean(value: Maybe): boolean {
  if (typeof value === "boolean") return value;
  return refuse(`Cannot use value ${shown(value)} (type ${typeName(value)}) as a Boolean`);
}

function typeName(value: Maybe): string {
  if (value === undefined) return "undefined";
  if (value === null) return "Null";
  if (typeof value === "bigint" || value instanceof CommitTsPlaceholder) return "Int64";
  if (typeof value === "number") return "Float64";
  if (typeof value === "boolean") return "Boolean";
  if (typeof value === "string") return "String";
  if (value instanceof ArrayBuffer) return "Bytes";
  if (Array.isArray(value)) return "Array";
  return "Object";
}

function rank(value: Value): number {
  if (value === null) return 1;
  if (typeof value === "bigint" || value instanceof CommitTsPlaceholder) return 2;
  if (typeof value === "number") return 3;
  if (typeof value === "boolean") return 4;
  if (typeof value === "string") return 5;
  if (value instanceof ArrayBuffer) return 6;
  if (Array.isArray(value)) return 7;
  return 10;
}

const view = new DataView(new ArrayBuffer(8));

/** The bits IEEE total order compares a float by, every NaN the one a value encodes. */
function totalBits(value: number): bigint {
  if (Number.isNaN(value)) return 0xfff8_0000_0000_0000n;
  view.setFloat64(0, value);
  const bits = view.getBigUint64(0);
  return bits & 0x8000_0000_0000_0000n
    ? ~bits & 0xffff_ffff_ffff_ffffn
    : bits | 0x8000_0000_0000_0000n;
}

function sign(order: number | bigint): number {
  return order < 0 ? -1 : order > 0 ? 1 : 0;
}

/** Two strings in UTF-8 byte order, which is code point order. */
function compareText(left: string, right: string): number {
  let at = 0;
  for (;;) {
    const l = left.codePointAt(at);
    const r = right.codePointAt(at);
    if (l === undefined || r === undefined)
      return sign((l === undefined ? 0 : 1) - (r === undefined ? 0 : 1));
    if (l !== r) return sign(l - r);
    at += l > 0xffff ? 2 : 1;
  }
}

/** The order an index sorts values in (convex-backend `value/src/sorting.rs`). */
function compare(left: Maybe, right: Maybe): number {
  if (left === undefined || right === undefined)
    return sign((left === undefined ? 0 : 1) - (right === undefined ? 0 : 1));
  const ranks = rank(left) - rank(right);
  if (ranks !== 0) return sign(ranks);
  if (left instanceof CommitTsPlaceholder || right instanceof CommitTsPlaceholder) {
    const key = (value: Value): [bigint, number] =>
      value instanceof CommitTsPlaceholder ? [MAX_INT64, 0] : [value as bigint, 1];
    const [l, lr] = key(left);
    const [r, rr] = key(right);
    return l !== r ? sign(l - r) : sign(lr - rr);
  }
  if (typeof left === "bigint" && typeof right === "bigint") return sign(left - right);
  if (typeof left === "number" && typeof right === "number")
    return sign(totalBits(left) - totalBits(right));
  if (typeof left === "boolean" && typeof right === "boolean")
    return sign(Number(left) - Number(right));
  if (typeof left === "string" && typeof right === "string") return compareText(left, right);
  if (left instanceof ArrayBuffer && right instanceof ArrayBuffer) {
    const l = new Uint8Array(left);
    const r = new Uint8Array(right);
    for (let at = 0; at < Math.min(l.length, r.length); at++) {
      const order = (l[at] ?? 0) - (r[at] ?? 0);
      if (order !== 0) return sign(order);
    }
    return sign(l.length - r.length);
  }
  if (Array.isArray(left) && Array.isArray(right)) {
    for (let at = 0; at < Math.min(left.length, right.length); at++) {
      const order = compare(left[at], right[at]);
      if (order !== 0) return order;
    }
    return sign(left.length - right.length);
  }
  const l = entries(left);
  const r = entries(right);
  for (let at = 0; at < Math.min(l.length, r.length); at++) {
    const [lk, lv] = l[at] ?? ["", null];
    const [rk, rv] = r[at] ?? ["", null];
    const order = compareText(lk, rk) || compare(lv, rv);
    if (order !== 0) return order;
  }
  return sign(l.length - r.length);
}

/** An object's fields in UTF-8 order of their names, as Convex holds them. */
function entries(value: Value): [string, Value][] {
  return Object.entries(record(value) ?? {})
    .filter((entry): entry is [string, Value] => entry[1] !== undefined)
    .sort(([left], [right]) => compareText(left, right));
}

/** A value as convex-backend's `Display` writes it into a refusal. */
function shown(value: Maybe): string {
  if (value === undefined) return "undefined";
  if (value === null) return "null";
  if (value instanceof CommitTsPlaceholder) return `${MAX_INT64}`;
  if (typeof value === "bigint") return `${value}`;
  if (typeof value === "number") return float(value);
  if (typeof value === "boolean") return `${value}`;
  if (typeof value === "string") return quote(value, '"');
  if (value instanceof ArrayBuffer) return `b${quote(base64(new Uint8Array(value)), '"')}`;
  if (Array.isArray(value)) return `[${value.map(shown).join(", ")}]`;
  return `{${entries(value)
    .map(([name, item]) => `${name}: ${shown(item)}`)
    .join(", ")}}`;
}

/** A float as Rust's `Debug` writes it: shortest digits, an exponent outside [1e-4, 1e16). */
function float(value: number): string {
  if (Number.isNaN(value)) return "NaN";
  if (!Number.isFinite(value)) return value > 0 ? "inf" : "-inf";
  if (value === 0) return Object.is(value, -0) ? "-0.0" : "0.0";
  const magnitude = Math.abs(value);
  if (magnitude < 1e-4 || magnitude >= 1e16) return value.toExponential().replace("e+", "e");
  const text = String(value);
  return text.includes(".") ? text : `${text}.0`;
}

/** Text as Rust's `Debug` writes a `str` (in `"`) or a `char` (in `'`). */
function quote(text: string, mark: '"' | "'"): string {
  let out = mark;
  for (const c of text) {
    const code = c.codePointAt(0) ?? 0;
    if (c === mark || c === "\\") out += `\\${c}`;
    else if (c === "\n") out += "\\n";
    else if (c === "\t") out += "\\t";
    else if (c === "\r") out += "\\r";
    else if (c === "\0") out += "\\0";
    else if ((code >= 0x20 && code <= 0x7e) || code === 0xff9e || code === 0xff9f) out += c;
    else if (ESCAPED.test(c)) out += `\\u{${code.toString(16)}}`;
    else out += c;
  }
  return out + mark;
}
