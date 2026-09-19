import {
  bindField,
  type FieldBackend,
  type FieldStatus,
} from "../../../../packages/embedded/src/merge/binding";
import type { MergeDocScope } from "../../../../packages/embedded/src/runtime/field";
import type { EditorProjection } from "../src/lib/editor";
import type { SourceEditorField } from "./testkit/editor";

interface EditorFieldFixture {
  bind(): SourceEditorField;
  checkpoint(): unknown;
  deferNextTextList(): { release(): void; started: Promise<void> };
  field: any;
  group: any;
  invalidate(): void;
  logs: { method: string; args: any }[];
  maxConcurrentMarkReads(): number;
  publications(): number;
  reads: string[];
  restore(saved: unknown): void;
  statusReads(): number;
  emitStatus(status: FieldStatus): void;
}

export function createEditorField(): EditorFieldFixture {
  let ordinal = 0;
  const id = () => ({ key: String(++ordinal), bytes: new ArrayBuffer(77) });
  const logs: { method: string; args: any }[] = [];
  const reads: string[] = [];
  let activeMarkReads = 0;
  let maxConcurrentMarkReads = 0;
  let deferredTextList:
    | { release: Promise<void>; resolveRelease(): void; resolveStarted(): void }
    | undefined;
  const handles = new Map<string, any>();
  const stores: { entries: Map<string, any>; nodes: any[]; chars: any[] }[] = [];
  const make = (kind: string) => {
    const entries = new Map<string, any>();
    const nodes: any[] = [];
    const chars: any[] = [];
    stores.push({ entries, nodes, chars });
    const charFor = (scalar: any) =>
      chars.find(
        (char) =>
          char.id.operationId.key === scalar.operationId.key &&
          char.id.scalarOffset === scalar.scalarOffset,
      );
    const place = (position: any, node: any) => {
      const siblings = nodes.filter(
        (entry) => entry.parentNodeId?.key === position.parentNodeId?.key,
      );
      const next =
        position.right === undefined
          ? undefined
          : nodes.find((entry) => entry.id.key === position.right);
      const at = next
        ? nodes.indexOf(next)
        : siblings.length
          ? nodes.indexOf(siblings.at(-1)) + 1
          : nodes.length;
      nodes.splice(at, 0, node);
    };
    const log = (method: string, args: any) => {
      logs.push({ method: `${kind}.${method}`, args });
      return { id: id() };
    };
    const page = (values: any[], options?: { numItems: number; cursor: string | null }) => {
      if (!options) return { page: values, isDone: true, continueCursor: "" };
      const start = options.cursor === null ? 0 : Number(options.cursor);
      const result = values.slice(start, start + options.numItems);
      const end = start + result.length;
      return {
        page: result,
        isDone: end >= values.length,
        continueCursor: end >= values.length ? "" : String(end),
      };
    };
    const handle: any = {
      _nodes: nodes,
      _chars: chars,
      assign: (args: any) => {
        if (args.value === undefined)
          throw new Error(`Undefined fixture map value for ${args.key}`);
        const result = log("assign", args);
        entries.set(args.key, { key: args.key, value: args.value, operationId: result.id });
        return result;
      },
      get: async ({ key }: any) => entries.get(key) ?? null,
      list: async (args: any) => {
        if (kind === "text" && deferredTextList) {
          const deferred = deferredTextList;
          deferredTextList = undefined;
          deferred.resolveStarted();
          await deferred.release;
        }
        return kind === "map"
          ? page([...entries.values()], args.paginationOpts)
          : kind === "tree"
            ? page(
                nodes.filter((node) => node.parentNodeId?.key === args.parentNodeId?.key),
                args.paginationOpts,
              )
            : page(
                chars.map((char) => ({ text: char.value, scalarIds: [char.id] })),
                args.paginationOpts,
              );
      },
      position: {
        capture: (args: any) => ({
          ...id(),
          index: Number(args.index),
          parentNodeId: args.parentNodeId,
          right: nodes.filter((node) => node.parentNodeId?.key === args.parentNodeId?.key)[
            Number(args.index)
          ]?.id.key,
        }),
      },
      insert: (args: any) => {
        const result = log("insert", args);
        if (kind === "tree")
          place(args.position, {
            id: result.id,
            value: args.value,
            parentNodeId: args.position.parentNodeId,
            positionId: result.id,
          });
        else
          chars.splice(
            args.position.index,
            0,
            ...Array.from(args.text as string, (value, scalarOffset) => ({
              value,
              id: { ...id(), operationId: result.id, scalarOffset },
              marks: new Map(),
            })),
          );
        return {
          ...result,
          operationId: result.id,
          positionId: result.id,
          scalarCount: Array.from(args.text ?? "").length,
        };
      },
      move: (args: any) => {
        const result = log("move", args);
        const at = nodes.findIndex((node) => node.id.key === args.nodeId.key);
        const node = nodes.splice(at, 1)[0];
        node.parentNodeId = args.position.parentNodeId;
        place(args.position, node);
        return { ...result, operationId: result.id };
      },
      retract: (args: any) => {
        const result = log("retract", args);
        if (kind === "map") entries.delete(args.key);
        else if (kind === "tree")
          nodes.splice(
            nodes.findIndex((node) => node.id.key === args.nodeId.key),
            1,
          );
        else
          for (const scalar of args.scalarIds) {
            const at = chars.findIndex(
              (char) =>
                char.id.operationId.key === scalar.operationId.key &&
                char.id.scalarOffset === scalar.scalarOffset,
            );
            chars.splice(at, 1);
          }
        return result;
      },
      mark: {
        assign: (args: any) => {
          const result = log("mark.assign", args);
          for (const scalar of args.scalarIds)
            charFor(scalar).marks.set(args.key, {
              key: args.key,
              value: args.value,
              operationId: result.id,
            });
          return result;
        },
        retract: (args: any) => {
          const result = log("mark.retract", args);
          for (const scalar of args.scalarIds) charFor(scalar).marks.delete(args.key);
          return result;
        },
        list: async ({ scalarId }: any) => {
          activeMarkReads++;
          maxConcurrentMarkReads = Math.max(maxConcurrentMarkReads, activeMarkReads);
          try {
            await Promise.resolve();
            return page([...charFor(scalarId).marks.values()]);
          } finally {
            activeMarkReads--;
          }
        },
      },
    };
    return handle;
  };
  const field: any = {
    root: make("map"),
    container: {
      create: ({ kind }: any) => {
        const value = id();
        const handle = make(kind);
        const ref = { id: value, kind };
        handles.set(value.key, handle);
        logs.push({ method: "container.create", args: { ref } });
        return { id: value, operationId: value, ref, handle };
      },
      get: async ({ ref }: any) => ({ state: "active", handle: handles.get(ref.id.key) }),
    },
  };
  const model = {
    field,
    logs,
    group: {} as any,
    checkpoint: () => structuredClone(stores),
    restore: (saved: typeof stores) =>
      saved.forEach((data, index) => {
        const target = stores[index]!;
        target.entries.clear();
        for (const [key, value] of data.entries) target.entries.set(key, value);
        target.nodes.splice(0, target.nodes.length, ...data.nodes);
        target.chars.splice(0, target.chars.length, ...data.chars);
      }),
  };
  const listeners = new Set<Parameters<FieldBackend["subscribe"]>[0]>();
  let fieldStatus: FieldStatus = { lifecycle: "ready", dirty: false, error: null, refused: 0 };
  let fieldStatusReads = 0;
  let publications = 0;
  const target = (address: any) =>
    address.ref === null ? field.root : handles.get(address.ref.id.key);
  const planRef = (value: any, slots: Map<number, any>) => {
    if (value.type === "root") return field.root;
    if (value.type === "slot") return slots.get(value.slot)?.handle;
    if (value.type === "external") return handles.get(value.token.key);
    throw new Error("Invalid test plan reference");
  };
  const tokenRef = (value: any, slots: Map<number, any>) => {
    if (value.type === "slot") {
      const result = slots.get(value.slot);
      return value.kind?.endsWith("placement") ? result?.positionId : result?.id;
    }
    if (value.type === "external") return value.token;
    throw new Error("Invalid test plan token");
  };
  const value = (input: any, slots: Map<number, any>): any => {
    if (input.type === "container") return { id: tokenRef(input.ref, slots), kind: input.kind };
    if (input.type === "array") return input.items.map((item: any) => value(item, slots));
    if (input.type === "object")
      return Object.fromEntries(
        input.entries.map((entry: any) => [entry.key, value(entry.value, slots)]),
      );
    if (input.type === "null") return null;
    if (input.type === "integer") return BigInt(input.value);
    if (input.type === "float") {
      const bytes = new DataView(new ArrayBuffer(8));
      bytes.setBigUint64(0, BigInt(`0x${input.bits}`));
      return bytes.getFloat64(0);
    }
    return input.value;
  };
  const treePosition = (handle: any, parentNodeId: any, anchor: any, slots: Map<number, any>) => {
    const siblings = handle._nodes.filter(
      (node: any) => node.parentNodeId?.key === parentNodeId?.key,
    );
    if (anchor.type === "start")
      return handle.position.capture({ parentNodeId, index: 0n, affinity: "right" });
    if (anchor.type === "end")
      return handle.position.capture({
        parentNodeId,
        index: BigInt(siblings.length),
        affinity: "right",
      });
    const anchorId = tokenRef(anchor.ref, slots);
    const index = siblings.findIndex((node: any) => node.id.key === anchorId.key);
    return handle.position.capture({
      parentNodeId,
      index: BigInt(index + (anchor.type === "after" ? 1 : 0)),
      affinity: "right",
    });
  };
  const textPosition = (handle: any, anchor: any, slots: Map<number, any>) => {
    if (anchor.type === "start") return handle.position.capture({ index: 0n, affinity: "right" });
    if (anchor.type === "end")
      return handle.position.capture({ index: BigInt(handle._chars.length), affinity: "right" });
    const selected =
      anchor.ref.type === "externalScalar"
        ? anchor.ref.selector
        : { operationId: tokenRef(anchor.ref, slots), scalarOffset: anchor.ref.scalarOffset };
    const index = handle._chars.findIndex(
      (char: any) =>
        char.id.operationId.key === selected.operationId.key &&
        char.id.scalarOffset === selected.scalarOffset,
    );
    return handle.position.capture({
      index: BigInt(index + (anchor.type === "after" ? 1 : 0)),
      affinity: "right",
    });
  };
  const scalar = (input: any, slots: Map<number, any>) =>
    input.type === "externalScalar"
      ? input.selector
      : { operationId: tokenRef(input, slots), scalarOffset: input.scalarOffset };
  const execute = async (plan: any) => {
    const slots = new Map<number, any>();
    for (const command of plan.commands) {
      if (command.type === "containerCreate") {
        const created = field.container.create({ kind: command.kind });
        slots.set(command.slot, { ...created.ref, handle: created.handle });
        continue;
      }
      const handle = planRef(command.target, slots);
      switch (command.type) {
        case "mapAssign":
          handle.assign({ key: command.key, value: value(command.value, slots) });
          break;
        case "mapRetract":
          handle.retract({ key: command.key });
          break;
        case "textInsert": {
          const result = handle.insert({
            position: textPosition(handle, command.anchor, slots),
            text: command.text,
          });
          slots.set(command.slot, { id: result.id });
          break;
        }
        case "textRetract":
          handle.retract({ scalarIds: command.scalars.map((item: any) => scalar(item, slots)) });
          break;
        case "textMarkAssign":
        case "textMarkRetract":
          handle.mark[command.type === "textMarkAssign" ? "assign" : "retract"]({
            scalarIds: command.scalars.map((item: any) => scalar(item, slots)),
            key: command.key,
            ...(command.type === "textMarkAssign" ? { value: value(command.value, slots) } : {}),
            affinity: command.affinity,
          });
          break;
        case "treeInsert": {
          const result = handle.insert({
            position: treePosition(
              handle,
              command.parent === null ? null : tokenRef(command.parent, slots),
              command.anchor,
              slots,
            ),
            value: value(command.value, slots),
          });
          slots.set(command.slot, { id: result.id });
          break;
        }
        case "treeMove": {
          const nodeId = tokenRef(command.node, slots);
          const result = handle.move({
            nodeId,
            position: treePosition(
              handle,
              command.parent === null ? null : tokenRef(command.parent, slots),
              command.anchor,
              slots,
            ),
          });
          slots.set(command.slot, { id: nodeId, positionId: result.id });
          break;
        }
        case "treeRetract":
          handle.retract({ nodeId: tokenRef(command.node, slots) });
          break;
        default:
          throw new Error(`Unsupported test plan command ${command.type}`);
      }
    }
    publications++;
    for (const listener of listeners) listener({ type: "change" });
    return { id: id(), result: null };
  };
  const backend = (): FieldBackend<MergeDocScope<EditorProjection>> => ({
    epoch: () => 1n,
    execute,
    read: async ({ address, method, args }) => {
      if (method === "activity") {
        reads.push("container.get");
        return address.ref !== null && handles.has(address.ref.id.key) ? "active" : null;
      }
      reads.push(method);
      const handle = target(address);
      return method.startsWith("mark.") ? handle.mark[method.slice(5)](args) : handle[method](args);
    },
    changes: async () => {
      throw new Error("Unused test operation");
    },
    status: () => {
      fieldStatusReads++;
      return fieldStatus;
    },
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    flush: async () => undefined,
    close: async () => undefined,
    visibility: async () => {
      throw new Error("Unused test operation");
    },
    refusal: {
      get: async () => {
        throw new Error("Unused test operation");
      },
      list: async () => {
        throw new Error("Unused test operation");
      },
      remove: async () => {
        throw new Error("Unused test operation");
      },
    },
  });
  return {
    ...model,
    bind: () => bindField<MergeDocScope<EditorProjection>, "map">(backend(), "map"),
    deferNextTextList: () => {
      let resolveRelease!: () => void;
      let resolveStarted!: () => void;
      const release = new Promise<void>((resolve) => (resolveRelease = resolve));
      const started = new Promise<void>((resolve) => (resolveStarted = resolve));
      deferredTextList = { release, resolveRelease, resolveStarted };
      return { release: resolveRelease, started };
    },
    maxConcurrentMarkReads: () => maxConcurrentMarkReads,
    publications: () => publications,
    reads,
    statusReads: () => fieldStatusReads,
    emitStatus: (next) => {
      fieldStatus = next;
      for (const listener of listeners) listener({ type: "status", value: next });
    },
    invalidate: () => {
      for (const listener of listeners) listener({ type: "change" });
    },
  };
}
