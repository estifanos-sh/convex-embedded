import { CommitTsPlaceholder, type Value } from "convex/values";

import type { Edited } from "../../sequence/chunk/fold";
import type { Edit } from "../../sequence/chunk/edits";
import type { ItemId } from "../../sequence/chunk/items";
import type { Op } from "../../sequence/chunk/op";
import { equalValues } from "../../sequence/values";
import { digest } from "./version";
import type { Faithful } from "../../../../../docs/spec/fields/log.yaml";

type Met = Value | undefined;
type Fields = { readonly [key: string]: Met };

/** {@link Faithful} */
type Claim =
  | { readonly kind: "text" | "item"; readonly value: Value }
  | { readonly kind: "key" | "element" | "mark"; readonly key: string; readonly value: Value }
  | { readonly kind: "gone"; readonly at: readonly string[]; readonly element?: Value };

/** {@link Faithful} */
export interface Moved {
  readonly at: readonly string[];
  readonly difference: number;
  readonly put?: Value;
}

/** {@link Faithful} */
export class Handed {
  readonly claims: readonly Claim[];
  readonly moved: readonly Moved[];

  constructor(edits: readonly Edited[], own: number) {
    const claims: Claim[] = [];
    const moved: Moved[] = [];
    const puts = new Map<string, Value>();
    const id = (item: ItemId) => item.resolved([own]).text;
    for (const { address, ops } of edits)
      for (const each of ops) {
        const op = Handed.#met(each);
        switch (op.kind) {
          case "insert":
            claims.push({ kind: "text", value: op.text });
            break;
          case "put":
          case "nest":
            for (const item of op.items) {
              puts.set(id(item.id), item.value);
              claims.push({ kind: "item", value: item.value });
            }
            break;
          case "mark":
            if (op.value !== undefined) claims.push({ kind: "mark", key: op.key, value: op.value });
            break;
          case "set":
            if (op.value !== undefined) claims.push({ kind: "key", key: op.key, value: op.value });
            break;
          case "keyed": {
            const item = op.item === undefined ? undefined : id(op.item);
            const at = [...address, ...(item === undefined ? [] : [item]), ...op.path];
            if (op.edit.kind === "count") {
              const put = item === undefined ? undefined : puts.get(item);
              moved.push({
                at,
                difference: op.edit.difference,
                ...(put === undefined ? {} : { put }),
              });
            } else Handed.#keyed(claims, at, op.edit);
            break;
          }
          case "delete":
          case "drop":
          case "move":
          case "hang":
          case "ahead":
            break;
        }
      }
    this.claims = claims;
    this.moved = moved;
  }

  static carried(this: void, claim: Claim): Value {
    return claim.kind === "gone" ? (claim.element ?? null) : claim.value;
  }

  static spelled(this: void, claim: Claim, value: Value): Claim {
    if (claim.kind !== "gone") return { ...claim, value };
    return claim.element === undefined ? claim : { ...claim, element: value };
  }

  static #keyed(
    this: void,
    claims: Claim[],
    at: readonly string[],
    edit: Exclude<Edit, { kind: "count" }>,
  ): void {
    const key = at.at(-1) ?? "";
    switch (edit.kind) {
      case "assign":
        claims.push({ kind: "key", key, value: edit.value });
        break;
      case "add":
        claims.push({ kind: "element", key, value: edit.value });
        break;
      case "remove":
        claims.push({ kind: "gone", at, element: edit.value });
        break;
      case "unset":
        claims.push({ kind: "gone", at });
        break;
      case "reach":
        break;
    }
  }

  static #met(this: void, op: Op): Op {
    return op.kind === "ahead" ? Handed.#met(op.op) : op;
  }

  /** {@link Faithful} */
  static holds(this: void, handed: Value, claims: readonly Claim[]): boolean {
    const nodes: Value[] = [];
    Handed.#walk(handed, nodes);
    const fields: Fields[] = [];
    /** docs/spec/principles.yaml, Cost */
    const listed = new Set<Value>();
    const members = new Map<string, Set<Value>>(
      Array.isArray(handed) ? [["", new Set<Value>(handed)]] : [],
    );
    const keyed = new Map<string, Map<Value, Fields[]>>();
    for (const node of nodes) {
      if (Array.isArray(node)) for (const item of node) listed.add(item);
      const held = Handed.#fields(node);
      if (held === undefined) continue;
      fields.push(held);
      for (const [key, value] of Object.entries(held)) {
        if (value === undefined) continue;
        if (Array.isArray(value)) {
          const set = members.get(key) ?? new Set<Value>();
          members.set(key, set);
          for (const each of value) set.add(each);
        }
        const values = keyed.get(key) ?? new Map<Value, Fields[]>();
        keyed.set(key, values);
        const alike = values.get(value);
        if (alike === undefined) values.set(value, [held]);
        else alike.push(held);
      }
    }
    const shapes = new Map<string, Set<string>>();
    /** docs/spec/principles.yaml, Cost */
    const exact = (sought: Fields): boolean => {
      const keys = Object.keys(sought)
        .filter((key) => sought[key] !== undefined)
        .sort();
      const shape = keys.join("\0");
      const picked = (node: Fields): string =>
        digest(
          Object.fromEntries(
            keys.flatMap((key) => (node[key] === undefined ? [] : [[key, node[key]]])),
          ) as Value,
        );
      let seen = shapes.get(shape);
      if (seen === undefined) shapes.set(shape, (seen = new Set(fields.map(picked))));
      return seen.has(picked(sought));
    };
    const item = (value: Value): boolean => {
      const sought = Handed.#fields(value);
      if (sought === undefined)
        return listed.has(value) || nodes.some((n) => equalValues(n, value));
      if (exact(sought)) return true;
      let among: readonly Fields[] = fields;
      for (const [key, held] of Object.entries(sought)) {
        if (held === undefined || typeof held === "object" || held === "" || held === 0) continue;
        const alike = keyed.get(key)?.get(held) ?? [];
        if (alike.length < among.length) among = alike;
      }
      return among.some((node) => Handed.#within(sought, node));
    };
    const stored = new Map<readonly Value[], Set<string>>();
    const has = (held: readonly Value[], element: Value): boolean => {
      let seen = stored.get(held);
      if (seen === undefined) stored.set(held, (seen = new Set(held.map((each) => digest(each)))));
      return seen.has(digest(element));
    };
    return claims.every((claim) => {
      switch (claim.kind) {
        case "text": {
          const { value: text } = claim;
          return (
            typeof text === "string" &&
            nodes.some((node) => typeof node === "string" && node.includes(text))
          );
        }
        case "item":
          return item(claim.value);
        case "key":
          return (
            (claim.key === "" && Handed.#within(claim.value, handed)) ||
            (claim.value !== 0 && keyed.get(claim.key)?.has(claim.value) === true) ||
            fields.some((node) => Handed.#within(claim.value, node[claim.key]))
          );
        case "element": {
          if (claim.value !== 0 && members.get(claim.key)?.has(claim.value) === true) return true;
          const sets = claim.key === "" ? [handed] : fields.map((node) => node[claim.key]);
          return sets.some(
            (set) => Array.isArray(set) && set.some((held) => equalValues(held, claim.value)),
          );
        }
        case "mark":
          return fields.some(
            (mark) => mark["key"] === claim.key && equalValues(mark["value"], claim.value),
          );
        case "gone": {
          let held: Met = handed;
          for (const part of claim.at) held = Handed.#fields(held)?.[part];
          return claim.element === undefined
            ? held === undefined
            : !Array.isArray(held) || !has(held, claim.element);
        }
      }
    });
  }

  /** {@link Faithful} */
  static counts(this: void, handed: Value, moved: readonly Moved[], before: Value): boolean {
    const nodes: Value[] = [];
    Handed.#walk(handed, nodes);
    const sums = new Map<string, number>();
    for (const { at, difference } of moved) {
      const path = at.join("/");
      sums.set(path, (sums.get(path) ?? 0) + difference);
    }
    return moved.every(({ at, put }) => {
      const path = at.join("/");
      if (put !== undefined) {
        const key = at.at(-1) ?? "";
        const first = Handed.#fields(put)?.[key];
        const made = (typeof first === "number" ? first : 0) + (sums.get(path) ?? 0);
        return nodes.some((node) => Handed.#fields(node)?.[key] === made);
      }
      const row = Handed.at(before, at);
      const meant = Handed.at(handed, at);
      return meant === Number(row ?? 0) + (sums.get(path) ?? 0);
    });
  }

  static at(this: void, value: Met, at: readonly string[]): Met {
    let held = value;
    for (const part of at)
      held = Array.isArray(held)
        ? held.find(
            (item) =>
              Handed.#fields(item)?.["_id"] === (part.startsWith("$") ? part.slice(1) : part),
          )
        : Handed.#fields(held)?.[part];
    return held;
  }

  static #fields(this: void, value: Met): Fields | undefined {
    return typeof value === "object" &&
      value !== null &&
      !Array.isArray(value) &&
      !(value instanceof ArrayBuffer) &&
      !(value instanceof CommitTsPlaceholder)
      ? value
      : undefined;
  }

  static #walk(this: void, value: Met, out: Value[]): void {
    if (value === undefined) return;
    out.push(value);
    if (Array.isArray(value)) for (const item of value) Handed.#walk(item, out);
    else for (const item of Object.values(Handed.#fields(value) ?? {})) Handed.#walk(item, out);
  }

  static #within(this: void, value: Met, handed: Met): boolean {
    if (equalValues(value, handed)) return true;
    const empty = value === "" || value === 0 || (Array.isArray(value) && value.length === 0);
    if (handed === undefined) {
      const fields = Handed.#fields(value);
      return empty || (fields !== undefined && Object.keys(fields).length === 0);
    }
    const fields = Handed.#fields(value);
    const meant = Handed.#fields(handed);
    if (fields !== undefined && meant !== undefined)
      return Object.entries(fields).every(([key, held]) => Handed.#within(held, meant[key]));
    return (
      Array.isArray(value) &&
      Array.isArray(handed) &&
      value.every((item) => handed.some((held) => Handed.#within(item, held)))
    );
  }
}
