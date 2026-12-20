import type { Usage } from "./key";
import { Serde } from "./serde";
import { Usages } from "./usages";
import type { Keyed } from "../../../../../../docs/spec/runtime/shim.yaml";

const text = (value: unknown): string | undefined => Serde.optional(value, Serde.text);

/** {@link Keyed} */
export class Jwk {
  constructor(
    readonly kty: string | undefined,
    readonly use: string | undefined,
    readonly keyOps: string[] | undefined,
    readonly alg: string | undefined,
    readonly ext: boolean | undefined,
    readonly crv: string | undefined,
    readonly x: string | undefined,
    readonly y: string | undefined,
    readonly d: string | undefined,
    readonly n: string | undefined,
    readonly e: string | undefined,
    readonly p: string | undefined,
    readonly q: string | undefined,
    readonly dp: string | undefined,
    readonly dq: string | undefined,
    readonly qi: string | undefined,
    readonly oth: boolean,
    readonly k: string | undefined,
    readonly pub: string | undefined,
    readonly priv: string | undefined,
  ) {}

  /** {@link Keyed} */
  static decode(value: unknown): Jwk {
    const fields = Serde.struct(value);
    const member = (name: string): string | undefined => fields.read(name, text);
    const kty = member("kty");
    const use = member("use");
    const keyOps = fields.read("key_ops", (ops) =>
      Serde.optional(ops, (items) => Serde.sequence(items, Serde.text)),
    );
    const alg = member("alg");
    const ext = fields.read("ext", (flag) => Serde.optional(flag, (inner) => inner === true));
    const crv = member("crv");
    const x = member("x");
    const y = member("y");
    const d = member("d");
    const n = member("n");
    const e = member("e");
    const p = member("p");
    const q = member("q");
    const dp = member("dp");
    const dq = member("dq");
    const qi = member("qi");
    const oth = fields.read("oth", (others) =>
      Serde.optional(others, (items) =>
        Serde.sequence(items, (item) => {
          const prime = Serde.struct(item);
          prime.read("r", text);
          prime.read("d", text);
          prime.read("t", text);
          return true;
        }),
      ),
    );
    const k = member("k");
    const pub = member("pub");
    const priv = member("priv");
    return new Jwk(
      kty,
      use,
      keyOps,
      alg,
      ext,
      crv,
      x,
      y,
      d,
      n,
      e,
      p,
      q,
      dp,
      dq,
      qi,
      oth !== undefined,
      k,
      pub,
      priv,
    );
  }

  check(member: "kty" | "crv" | "alg", expected: string): void {
    if (this[member] !== expected) {
      throw new DOMException(`JWK "${member}" must be ${JSON.stringify(expected)}`, "DataError");
    }
  }

  /** {@link Keyed} */
  extractable(extractable: boolean): void {
    if (this.ext === false && extractable)
      throw new DOMException('JWK "ext" must be true', "DataError");
  }

  /** {@link Keyed} */
  usable(usages: readonly Usage[], use: string): void {
    if (usages.length > 0 && this.use !== undefined && this.use !== use) {
      throw new DOMException(`JWK "use" must be ${JSON.stringify(use)}`, "DataError");
    }
    const ops = this.keyOps;
    if (ops === undefined) return;
    if (new Set(ops).size !== ops.length) {
      throw new DOMException('JWK "key_ops" must not contain duplicates', "DataError");
    }
    for (const usage of usages) {
      if (!ops.includes(usage)) {
        throw new DOMException(
          `JWK "key_ops" does not contain ${Usages.variant(usage)}`,
          "DataError",
        );
      }
    }
  }

  /** {@link Keyed} */
  algorithm(expected: readonly string[]): void {
    if (this.alg !== undefined && !expected.includes(this.alg)) {
      const names = expected.map((name) => JSON.stringify(name)).join(" or ");
      throw new DOMException(`JWK "alg" must be ${names}`, "DataError");
    }
  }

  /** {@link Keyed} */
  static export(
    usages: readonly Usage[],
    extractable: boolean,
    members: Record<string, string>,
  ): Record<string, unknown> {
    const out: Record<string, unknown> = {};
    for (const name of [
      "kty",
      "use",
      "key_ops",
      "alg",
      "ext",
      "crv",
      "x",
      "y",
      "d",
      "n",
      "e",
      "p",
      "q",
      "dp",
      "dq",
      "qi",
      "k",
      "pub",
      "priv",
    ]) {
      if (name === "key_ops") out[name] = [...usages];
      else if (name === "ext") out[name] = extractable;
      else if (members[name] !== undefined) out[name] = members[name];
    }
    return out;
  }
}
