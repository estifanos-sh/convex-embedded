import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Hex } from "../../lib/digest";
import { Writer as Bytes } from "../../lib/writer";
import { ID, Id, Writer } from "../../sequence/id";
import { Key } from "../../sequence/key";
import type { Kind } from "../../sequence/schema";
import { type Atom, type Char, type Container, Seq, State } from "../../sequence/state";
import { Values } from "../../sequence/values";

/**
 * A field's whole canonical state as the deployment stores a base of it: every container under the
 * key `State` holds it by, each placement with its tag, and the retracted items the sequencer's
 * laws read. It is the deployment's own storage, never sent: a device installs a snapshot of the
 * visible state as ops (`Unfold`). A text is held as runs of id-consecutive scalars with one set of
 * marks, so a typed text is a few runs, not a record a scalar.
 */
export class States {
  static encode(this: void, state: State): Uint8Array {
    return Bytes.encode((out) => {
      out.count(state.boxes.size);
      for (const [key, container] of state.boxes) {
        out.str(key);
        States.#container(out, container);
      }
      out.count(state.retracted.size);
      for (const key of state.retracted) out.str(key);
    }, 256);
  }

  static decode(this: void, kind: Kind, bytes: Uint8Array): State {
    const reader = new Reader(bytes);
    const state = new State(kind, false);
    const boxes = reader.count();
    for (let at = 0; at < boxes; at++) state.boxes.set(reader.str(), States.#read(reader));
    const retracted = reader.count();
    for (let at = 0; at < retracted; at++) state.retracted.add(reader.str());
    reader.finish();
    return state;
  }

  static #container(out: Bytes, container: Container): void {
    switch (container.kind) {
      case "text": {
        const runs = States.#runs(container.chars);
        out.byte(0);
        out.count(runs.length);
        for (const [first, text, marks] of runs) {
          out.raw(first.bytes);
          out.str(text);
          out.count(marks.size);
          for (const [key, value] of marks) {
            out.str(key);
            out.value(value);
          }
        }
        return;
      }
      case "seq": {
        const seq = container.seq;
        out.byte(1);
        out.count(seq.lists.size);
        for (const [key, list] of seq.lists) {
          States.#parent(out, key === "" ? undefined : States.#keyed(key));
          out.count(list.length);
          for (const atom of list) {
            out.raw(atom.id.bytes);
            out.u64(BigInt(atom.tag[0]));
            out.u64(BigInt(atom.tag[1]));
          }
        }
        out.count(seq.values.size);
        for (const [key, value] of seq.values) {
          out.str(key);
          out.value(value);
        }
        return;
      }
      case "map":
        out.byte(2);
        out.count(container.fields.size);
        for (const [key, value] of container.fields) {
          out.str(key);
          out.value(value);
        }
        return;
      case "set":
        out.byte(3);
        out.count(container.members.size);
        for (const member of container.members.values()) out.value(member.value);
        return;
      case "count":
        out.byte(4);
        out.value(container.value);
        return;
      case "cell":
        out.byte(5);
        out.bool(container.value !== undefined);
        if (container.value !== undefined) out.value(container.value);
        return;
    }
  }

  static #parent(out: Bytes, parent: Id | undefined): void {
    if (parent === undefined) out.byte(0);
    else {
      out.byte(1);
      out.raw(parent.bytes);
    }
  }

  /** The id `Id.key` spells: its writer's hex and its clock. */
  static #keyed(key: string): Id {
    const at = key.indexOf(":");
    const bytes = Hex.decode(key.slice(0, at));
    const writer = bytes === undefined ? undefined : Writer.decode(bytes);
    if (writer === undefined) throw new EmbeddedInvariantError("sequencer: a list's parent key");
    return new Id(writer, Number(key.slice(at + 1)));
  }

  static #id(reader: Reader): Id {
    return Id.decode(reader.take(ID)) ?? reader.refuse("an id");
  }

  static #read(reader: Reader): Container {
    switch (reader.tag(6)) {
      case 0: {
        const chars: Char[] = [];
        const runs = reader.count();
        for (let at = 0; at < runs; at++) {
          const first = States.#id(reader);
          const text = reader.str();
          const marks = new Map<string, Value>();
          const count = reader.count();
          for (let mark = 0; mark < count; mark++) marks.set(reader.str(), reader.value());
          // A mark writes each scalar's map afresh, so a run's scalars may share one.
          Array.from(text).forEach((ch, offset) =>
            chars.push({ id: first.add(offset), ch, marks }),
          );
        }
        return { kind: "text", chars };
      }
      case 1: {
        const seq = new Seq();
        const lists = reader.count();
        for (let at = 0; at < lists; at++) {
          const parent = reader.bool() ? States.#id(reader) : undefined;
          const count = reader.count();
          const list: Atom[] = [];
          for (let item = 0; item < count; item++) {
            const id = States.#id(reader);
            const tag = [Number(reader.u64()), Number(reader.u64())] as const;
            list.push({ id, tag });
            const parents = seq.at.get(id.key);
            if (parents === undefined) seq.at.set(id.key, [parent]);
            else parents.push(parent);
          }
          seq.lists.set(parent === undefined ? "" : parent.key, list);
        }
        const values = reader.count();
        for (let at = 0; at < values; at++) seq.values.set(reader.str(), reader.value());
        return { kind: "seq", seq };
      }
      case 2: {
        const fields = new Map<string, Value>();
        const count = reader.count();
        for (let at = 0; at < count; at++) fields.set(reader.str(), reader.value());
        return { kind: "map", fields };
      }
      case 3: {
        const members = new Map<string, { key: Uint8Array; value: Value }>();
        const count = reader.count();
        for (let at = 0; at < count; at++) {
          const value = reader.value();
          members.set(Key.text(value), { key: Key.of(value), value });
        }
        return { kind: "set", members };
      }
      case 4: {
        const value = reader.value();
        if (typeof value !== "number")
          throw new EmbeddedInvariantError("sequencer: a stored count is not a number");
        return { kind: "count", value };
      }
      default:
        return { kind: "cell", value: reader.bool() ? reader.value() : undefined };
    }
  }

  /** A text's scalars as runs of id-consecutive scalars carrying equal marks. */
  static #runs(chars: readonly Char[]): [Id, string, ReadonlyMap<string, Value>][] {
    const runs: [Id, string, ReadonlyMap<string, Value>][] = [];
    let last: Char | undefined;
    for (const char of chars) {
      const run = runs.at(-1);
      if (
        run !== undefined &&
        last !== undefined &&
        last.id.precedes(char.id) &&
        States.#same(last.marks, char.marks)
      )
        run[1] += char.ch;
      else runs.push([char.id, char.ch, char.marks]);
      last = char;
    }
    return runs;
  }

  static #same(a: ReadonlyMap<string, Value>, b: ReadonlyMap<string, Value>): boolean {
    if (a === b) return true;
    if (a.size !== b.size) return false;
    for (const [key, value] of a) if (!Values.equal(value, b.get(key))) return false;
    return true;
  }
}
