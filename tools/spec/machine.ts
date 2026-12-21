// A YAML rule's `machine` (docs/spec/principles.yaml, Explicit): the states a value is in, each
// with the data it `holds` and the inputs that end it when it is a wait (`ends`), the inputs it
// takes, and its `transitions`, each state's inputs to the state they lead to or to the guarded
// targets one of which they lead to. `include` takes in a shared machine: its states, inputs and
// transitions, which the including machine's own extend and, for one state and input, replace.
//
//   Lifecycle:
//     rule: ...
//     machine:
//       states: { Open: {}, Fenced: { holds: { done: opaque } }, Closed: {} }
//       inputs: { Close: {}, Stepped: {} }
//       transitions: { Open: { Close: Fenced }, Fenced: { Close: Fenced, Stepped: [Fenced, Closed] } }
//
// A field's type is `id`, `time`, `u32`, `bool`, `opaque`, or another machine (`Name` in the same
// file, `<path>.Name` in another), each optionally `?`. A wait holds an `id` field named as one its
// every ending input holds, so an input for another id is stale.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { isMap, isNode, isScalar, isSeq, parseDocument } from "yaml";

export interface Named {
  readonly name: string;
  readonly start: number;
}

export interface Field extends Named {
  readonly type: string;
}

export interface Place extends Named {
  readonly holds: readonly Field[];
  /** A state's ending inputs, which make it a wait; none for an input. */
  readonly ends: readonly Named[];
}

export interface Transition {
  readonly from: Named;
  readonly input: Named;
  readonly to: readonly Named[];
}

/** A wait: its state, the id it holds, and an input that ends it. */
export interface Wait {
  readonly state: Place;
  readonly id: Field;
  readonly input: Place;
}

export type Report = (text: string, start: number, length: number) => void;

const STATE = /^[A-Z][A-Za-z0-9]*$/;
const FIELD = /^[a-z][A-Za-z0-9]*$/;
const TYPE = /^(?:id|time|u32|bool|opaque|(?:[a-z]+(?:\/[a-z]+)*\.)?[A-Z][A-Za-z0-9]*)\??$/;
const BASIC = new Set(["id", "time", "u32", "bool", "opaque"]);
const SECTIONS = new Set(["states", "inputs", "transitions", "include"]);
export class Machine {
  /**
   * A name, its first letter capitalised, that is an "-ing" word (docs/engineering/lexicon.yaml,
   * Nouns), past the nouns `.ast-grep/rules/no-ing-name.yml` allows. It holds a state, input,
   * field, `kind` tag and `v.literal` alike; `.ast-grep/rules/no-ing-name-ts.yml` holds the last
   * two in the sources.
   */
  static readonly GERUND = new RegExp(`^(?!.*${Machine.allowed()})[A-Z][A-Za-z0-9]*ing$`);

  readonly states: readonly Place[];
  readonly inputs: readonly Place[];
  readonly transitions: readonly Transition[];
  readonly include: readonly Named[];

  constructor(
    states: readonly Place[],
    inputs: readonly Place[],
    transitions: readonly Transition[],
    include: readonly Named[],
  ) {
    this.states = states;
    this.inputs = inputs;
    this.transitions = transitions;
    this.include = include;
  }

  /** A `machine` field's node read, its problems of form and names reported. */
  static decode(node: unknown, report: Report): Machine {
    const states: Place[] = [];
    const inputs: Place[] = [];
    const transitions: Transition[] = [];
    const include: Named[] = [];
    if (!isMap(node)) {
      report(
        "'machine' is a map of 'states', 'inputs', 'transitions' and 'include'.",
        ...Machine.at(node),
      );
      return new Machine(states, inputs, transitions, include);
    }
    for (const pair of node.items) {
      const section = isScalar(pair.key) ? pair.key.value : undefined;
      if (typeof section !== "string" || !SECTIONS.has(section)) {
        report(
          "A machine holds only 'states', 'inputs', 'transitions' and 'include'.",
          ...Machine.at(pair.key),
        );
      } else if (section === "include") {
        const items = isSeq(pair.value) ? pair.value.items : [pair.value];
        for (const item of items) {
          if (isScalar(item) && typeof item.value === "string" && TYPE.test(item.value)) {
            include.push({ name: item.value, start: Machine.at(item)[0] });
          } else report("'include' names a machine: 'Name' or '<path>.Name'.", ...Machine.at(item));
        }
      } else if (section === "transitions") {
        for (const [from, inputs] of Machine.entries(pair.value, report, "transitions")) {
          for (const [input, target] of Machine.entries(inputs, report, "a state's transitions")) {
            const to: Named[] = [];
            for (const item of isSeq(target) ? target.items : [target]) {
              if (isScalar(item) && typeof item.value === "string") {
                to.push({ name: item.value, start: Machine.at(item)[0] });
              } else
                report("A transition leads to a state or a list of states.", ...Machine.at(item));
            }
            if (to.length === 0)
              report("A transition leads to a state.", input.start, input.name.length);
            transitions.push({ from, input, to });
          }
        }
      } else {
        const into = section === "states" ? states : inputs;
        for (const [named, value] of Machine.entries(pair.value, report, section)) {
          into.push(Machine.place(named, value, section === "states", report));
        }
      }
    }
    for (const named of [...states, ...inputs]) Machine.name(named, STATE, report);
    for (const field of [...states, ...inputs].flatMap(({ holds }) => holds)) {
      Machine.name(field, FIELD, report);
      if (!TYPE.test(field.type)) {
        report(
          `'${field.type}' is no field type: 'id', 'time', 'u32', 'bool', 'opaque' or a machine, each optionally '?'.`,
          field.start,
          field.name.length,
        );
      }
    }
    return new Machine(states, inputs, transitions, include);
  }

  /** The machine with each included one taken in, its own entries last. */
  merge(included: readonly Machine[]): Machine {
    const states = new Map<string, Place>();
    const inputs = new Map<string, Place>();
    const transitions = new Map<string, Transition>();
    for (const machine of [...included, this]) {
      for (const state of machine.states) states.set(state.name, state);
      for (const input of machine.inputs) inputs.set(input.name, input);
      for (const step of machine.transitions) {
        transitions.set(`${step.from.name}\0${step.input.name}`, step);
      }
    }
    return new Machine([...states.values()], [...inputs.values()], [...transitions.values()], []);
  }

  /** Every wait and the id it holds for each input that ends it. */
  get waits(): Wait[] {
    const found: Wait[] = [];
    for (const state of this.states) {
      for (const end of state.ends) {
        const input = this.inputs.find(({ name }) => name === end.name);
        const id = input?.holds.find(
          (field) =>
            field.type === "id" &&
            state.holds.some(({ name, type }) => name === field.name && type === "id"),
        );
        if (input !== undefined && id !== undefined) found.push({ state, id, input });
      }
    }
    return found;
  }

  /**
   * Report what the merged machine names and does not hold: an ending input or a transition's
   * state, input or target, a wait without its id, and a field naming a machine `known` does not.
   */
  check(report: Report, known: (name: string) => boolean): void {
    const states = new Set(this.states.map(({ name }) => name));
    const inputs = new Set(this.inputs.map(({ name }) => name));
    if (states.size === 0) report("A machine has states.", 0, 0);
    const missing = (named: Named, set: Set<string>, what: string): void => {
      if (!set.has(named.name)) {
        report(`'${named.name}' names no ${what} of this machine.`, named.start, named.name.length);
      }
    };
    for (const state of this.states) {
      for (const end of state.ends) {
        missing(end, inputs, "input");
        const input = this.inputs.find(({ name }) => name === end.name);
        if (input === undefined) continue;
        const ids = input.holds.filter(({ type }) => type === "id");
        if (
          !ids.some((id) => state.holds.some(({ name, type }) => name === id.name && type === "id"))
        ) {
          report(
            `The wait '${state.name}' holds no id named as one its ending input '${input.name}' holds (${ids.map(({ name }) => name).join(", ") || "none"}): an answer for another id is stale only by its id.`,
            state.start,
            state.name.length,
          );
        }
      }
    }
    for (const step of this.transitions) {
      missing(step.from, states, "state");
      missing(step.input, inputs, "input");
      for (const to of step.to) missing(to, states, "state");
    }
    for (const field of [...this.states, ...this.inputs].flatMap(({ holds }) => holds)) {
      const type = field.type.replace(/\?$/, "");
      if (!BASIC.has(type) && !known(type)) {
        report(`'${type}' names no machine.`, field.start, field.name.length);
      }
    }
  }

  private static place(named: Named, value: unknown, state: boolean, report: Report): Place {
    const holds: Field[] = [];
    const ends: Named[] = [];
    const keys = state ? "'holds' and 'ends'" : "'holds'";
    if (value !== null && !(isScalar(value) && value.value === null) && !isMap(value)) {
      report(`'${named.name}' is a map of ${keys}.`, named.start, named.name.length);
      return { ...named, holds, ends };
    }
    for (const pair of isMap(value) ? value.items : []) {
      const key = isScalar(pair.key) ? pair.key.value : undefined;
      if (key === "holds") {
        for (const [field, type] of Machine.entries(pair.value, report, "'holds'")) {
          if (isScalar(type) && typeof type.value === "string") {
            holds.push({ ...field, type: type.value });
          } else report("A field's type is text.", field.start, field.name.length);
        }
      } else if (key === "ends" && state) {
        if (!isSeq(pair.value)) report("'ends' is a list of inputs.", ...Machine.at(pair.value));
        for (const item of isSeq(pair.value) ? pair.value.items : []) {
          if (isScalar(item) && typeof item.value === "string") {
            ends.push({ name: item.value, start: Machine.at(item)[0] });
          } else report("'ends' names inputs.", ...Machine.at(item));
        }
      } else report(`'${named.name}' holds only ${keys}.`, ...Machine.at(pair.key));
    }
    return { ...named, holds, ends };
  }

  private static entries(node: unknown, report: Report, what: string): Array<[Named, unknown]> {
    if (!isMap(node)) {
      report(`${what} is a map.`, ...Machine.at(node));
      return [];
    }
    const found: Array<[Named, unknown]> = [];
    for (const pair of node.items) {
      if (isScalar(pair.key) && typeof pair.key.value === "string") {
        found.push([{ name: pair.key.value, start: Machine.at(pair.key)[0] }, pair.value]);
      } else report(`A key of ${what} is a name.`, ...Machine.at(pair.key));
    }
    return found;
  }

  private static name(named: Named, shape: RegExp, report: Report): void {
    if (!shape.test(named.name)) {
      report(
        `'${named.name}' is no name here: ${shape === STATE ? "a state or input is PascalCase" : "a field is lowerCamel"}.`,
        named.start,
        named.name.length,
      );
    }
    const word = named.name.charAt(0).toUpperCase() + named.name.slice(1);
    if (Machine.GERUND.test(word)) {
      report(
        `'${named.name}' is an "-ing" word: a state, input or field is named for what holds (docs/engineering/lexicon.yaml, Nouns).`,
        named.start,
        named.name.length,
      );
    }
  }

  private static allowed(): string {
    const rule = parseDocument(
      readFileSync(resolve(import.meta.dirname, "../../.ast-grep/rules/no-ing-name.yml"), "utf8"),
    ).getIn(["rule", "all"]);
    for (const item of isSeq(rule) ? rule.items : []) {
      const regex = isMap(item) ? item.getIn(["not", "regex"]) : undefined;
      if (typeof regex === "string") return regex;
    }
    return "$^";
  }

  private static at(node: unknown): [number, number] {
    const range = isNode(node) ? node.range : undefined;
    return range === undefined || range === null ? [0, 0] : [range[0], range[1] - range[0]];
  }
}
