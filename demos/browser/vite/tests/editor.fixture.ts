import type { FieldStatus } from "../../../../packages/embedded/src/merge/binding";
import * as wire from "../../../../packages/embedded/src/merge/wire";
import { Signal } from "../../../../packages/embedded/src/lib/signal";
import { Field, type MergeDocScope } from "../../../../packages/embedded/src/runtime/field";
import { Change, type Commit } from "../../../../packages/embedded/src/runtime/change";
import type {
  MergeFieldPort,
  MergeReadAnswer,
} from "../../../../packages/embedded/src/storage/types";
import type { Edit, EditResult } from "../../../app/convex/lib/edits";
import type { EditorProjection } from "../src/lib/editor";
import { Script, type Resolved } from "../src/lib/script";
import type { SourceEditorField } from "./testkit/editor";

interface EditorFieldFixture {
  bind(): Promise<SourceEditorField>;
  checkpoint(): unknown;
  deferNextExecute(): { release(): void; started: Promise<void> };
  deferNextTextList(): { release(): void; started: Promise<void> };
  field: any;
  invalidate(): void;
  logs: { method: string; args: any }[];
  publications(): number;
  reads: string[];
  restore(saved: unknown): void;
  statusReads(): number;
  emitStatus(status: FieldStatus): void;
}

const address = { table: "documents", rowId: "documents:1", field: "body", kind: "doc" } as const;

/**
 * An in-memory document field behind the merge field port: the editor's plans run against plain
 * maps, trees and character arrays, and reads come back in the reader's wire encoding, the way the
 * native store answers them.
 */
export function createEditorField(): EditorFieldFixture {
  let ordinal = 0;
  const id = () => ({ key: String(++ordinal), bytes: new ArrayBuffer(77) });
  const logs: { method: string; args: any }[] = [];
  const reads: string[] = [];
  type Deferral = { release: Promise<void>; resolveRelease(): void; resolveStarted(): void };
  let deferredTextList: Deferral | undefined;
  let deferredExecute: Deferral | undefined;
  const deferral = (assign: (deferred: Deferral) => void) => {
    let resolveRelease!: () => void;
    let resolveStarted!: () => void;
    const release = new Promise<void>((resolve) => (resolveRelease = resolve));
    const started = new Promise<void>((resolve) => (resolveStarted = resolve));
    assign({ release, resolveRelease, resolveStarted });
    return { release: resolveRelease, started };
  };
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
                chars.map((char) => ({
                  text: char.value,
                  scalars: [{ ...char.id, count: 1 }],
                  marks: [...char.marks.values()],
                })),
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
        node.positionId = result.id;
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
          await Promise.resolve();
          return page([...charFor(scalarId).marks.values()]);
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
  const commits = new Set<(commit: Commit) => void>();
  const changeListeners = new Set<() => void>();
  const statuses = new Set<Signal<FieldStatus>>();
  let driven = false;
  let version = 0;
  let announcing = false;
  // What the store announces once a group lands on the row, a task later the way the worker's
  // commit reaches the page, and once for every group that landed by then: every open field
  // reads the manifest again and finds the version moved.
  const committed = () => {
    version++;
    if (announcing) return;
    announcing = true;
    setTimeout(() => {
      announcing = false;
      const change = new Change();
      change.rows.set(address.table, new Map([[address.rowId, undefined]]));
      for (const listener of commits) listener({ change, source: "local" });
    }, 0);
  };
  let fieldStatusReads = 0;
  let publications = 0;
  const target = (address: any) =>
    address.ref === null ? field.root : handles.get(address.ref.id.key);
  // A script edit names an identity as a token or as a ref to what an earlier edit returned,
  // exactly as `documents.editBody` resolves it.
  const resolved = (input: any, results: any[]) => {
    if (!("ref" in input)) return input;
    const result = results[input.ref];
    return input.field === undefined ? result : result[input.field];
  };
  const identity = (input: any, results: any[]) => {
    const value = resolved(input, results);
    return "kind" in value ? value.id : value;
  };
  const container = (input: any, results: any[]) =>
    input === "root" ? field.root : handles.get(identity(input, results).key);
  const value = (input: any, results: any[]) =>
    input !== null && typeof input === "object" && "ref" in input
      ? resolved(input, results)
      : input;
  const treePosition = (handle: any, parentNodeId: any, anchor: any, results: any[]) => {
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
    const anchorId = identity(anchor.anchor, results);
    const index = siblings.findIndex(
      (node: any) => node.id.key === anchorId.key || node.positionId.key === anchorId.key,
    );
    return handle.position.capture({
      parentNodeId,
      index: BigInt(index + (anchor.type === "after" ? 1 : 0)),
      affinity: "right",
    });
  };
  const textPosition = (handle: any, anchor: any, results: any[]) => {
    if (anchor.type === "start") return handle.position.capture({ index: 0n, affinity: "right" });
    if (anchor.type === "end")
      return handle.position.capture({ index: BigInt(handle._chars.length), affinity: "right" });
    const operationId = identity(anchor.anchor.operationId, results);
    const index = handle._chars.findIndex(
      (char: any) =>
        char.id.operationId.key === operationId.key &&
        char.id.scalarOffset === anchor.anchor.scalarOffset,
    );
    return handle.position.capture({
      index: BigInt(index + (anchor.type === "after" ? 1 : 0)),
      affinity: "right",
    });
  };
  const scalars = (runs: any[], results: any[]) =>
    runs.flatMap((run: any) => {
      const operationId = identity(run.operationId, results);
      return Array.from({ length: run.count }, (_, index) => ({
        operationId,
        scalarOffset: run.scalarOffset + index,
      }));
    });
  const run = (edit: any, results: any[]): any => {
    if (edit.verb === "map" || edit.verb === "text" || edit.verb === "tree")
      return field.container.create({ kind: edit.verb }).ref;
    const handle = container(edit.target, results);
    switch (edit.verb) {
      case "map.assign":
        return handle.assign({ key: edit.key, value: value(edit.value, results) }).id;
      case "map.retract":
        return handle.retract({ key: edit.key }).id;
      case "text.insert": {
        const result = handle.insert({
          position: textPosition(handle, edit.at, results),
          text: edit.text,
        });
        return { id: result.id, scalarCount: result.scalarCount };
      }
      case "text.retract":
        return handle.retract({ scalarIds: scalars(edit.scalars, results) }).id;
      case "text.mark.assign":
      case "text.mark.retract":
        return handle.mark[edit.verb === "text.mark.assign" ? "assign" : "retract"]({
          scalarIds: scalars(edit.scalars, results),
          key: edit.key,
          ...(edit.verb === "text.mark.assign" ? { value: edit.value } : {}),
          affinity: edit.affinity,
        }).id;
      case "tree.insert": {
        const parent = edit.parent === null ? null : identity(edit.parent, results);
        const result = handle.insert({
          position: treePosition(handle, parent, edit.at, results),
          value: value(edit.value, results),
        });
        return { id: result.id, positionId: result.positionId };
      }
      case "tree.move": {
        const nodeId = identity(edit.node, results);
        const parent = edit.parent === null ? null : identity(edit.parent, results);
        const result = handle.move({
          nodeId,
          position: treePosition(handle, parent, edit.at, results),
        });
        return { id: nodeId, positionId: result.id };
      }
      case "tree.retract":
        return handle.retract({ nodeId: identity(edit.node, results) }).id;
      default:
        throw new Error(`Unsupported test edit ${edit.verb}`);
    }
  };
  /** Runs an edit script as `documents.editBody` would, as one group. */
  const write = async (edits: readonly Edit[]): Promise<EditResult[]> => {
    if (deferredExecute) {
      const deferred = deferredExecute;
      deferredExecute = undefined;
      deferred.resolveStarted();
      await deferred.release;
    }
    const results: any[] = [];
    for (const edit of edits) results.push(run(edit, results));
    publications++;
    committed();
    return results;
  };
  // Reads leave the model in the reader's wire encoding: identities as byte arrays with their
  // key, values tagged, so the field decodes them exactly as it decodes the native store's.
  const encodeToken = (token: any) => wire.encodeIdentity(token);
  const encodeEntry = (entry: any) => ({
    key: entry.key,
    operationId: encodeToken(entry.operationId),
    value: wire.encodeFieldValue(entry.value),
  });
  const encodeNode = (node: any) => ({
    id: encodeToken(node.id),
    parentNodeId: node.parentNodeId ? encodeToken(node.parentNodeId) : null,
    positionId: encodeToken(node.positionId),
    value: wire.encodeFieldValue(node.value),
  });
  const encodeRun = (run: any) => ({
    text: run.text,
    scalars: run.scalars.map((run: any) => ({
      operationId: encodeToken(run.operationId),
      scalarOffset: run.scalarOffset,
      count: run.count,
    })),
    marks: run.marks.map(encodeEntry),
  });
  const encodePage = (page: any, item: (value: any) => unknown) => ({
    ...page,
    page: page.page.map(item),
  });
  const encodeResult = (kind: string, method: string, result: any): unknown => {
    if (method === "mark.list") return encodePage(result, encodeEntry);
    if (kind === "map")
      return method === "list"
        ? encodePage(result, encodeEntry)
        : result === null
          ? null
          : encodeEntry(result);
    if (kind === "tree") return encodePage(result, encodeNode);
    return encodePage(result, encodeRun);
  };
  const port: MergeFieldPort = {
    wal: { fence: { write: async () => undefined } },
    manifest: {
      read: async (at) => ({
        ...at,
        kind: "doc",
        epoch: 0,
        version,
        frontier: new Uint8Array(),
        acceptedFrontier: new Uint8Array(),
        held: true,
      }),
    },
    field: () => ({
      has: async () => false,
      read: async (requests) => {
        const answers: MergeReadAnswer[] = [];
        for (const encoded of requests) {
          const { address, method, args } = JSON.parse(encoded);
          if (method === "activity") {
            reads.push("container.get");
            answers.push({
              value: JSON.stringify(
                address.ref !== null && handles.has(address.ref.id.key) ? "active" : null,
              ),
            });
            continue;
          }
          reads.push(method);
          const handle = target(address);
          const result = method.startsWith("mark.")
            ? await handle.mark[method.slice(5)](args)
            : await handle[method](args);
          answers.push({ value: JSON.stringify(encodeResult(address.kind, method, result)) });
        }
        return answers;
      },
    }),
    // No journal: the binding reads the document whole on every change, and a test about the
    // journal stands its own pages in on the bound field.
    change: {
      list: async () => {
        throw new Error("Unused test operation");
      },
      cursor: async () => {
        throw new Error("Unused test operation");
      },
    },
  };
  return {
    ...model,
    // The opened field is handed out with a status and change feed the test can drive: a status
    // emitted here stands in for the store's, and an invalidation for a remote commit it saw.
    bind: async () => {
      const opened = await Field.open<MergeDocScope<EditorProjection>, "map">(port, address, {
        committed: (listener) => {
          commits.add(listener);
          return () => {
            commits.delete(listener);
          };
        },
      });
      const status = new Signal<FieldStatus>(opened.status.get());
      // The field's own transitions are mirrored until a test emits a status of its own; from
      // then on the test speaks for the store, and only the field's closing still comes through.
      opened.status.subscribe({
        listener: (next) => {
          if (!driven) status.write(next);
          else if (next.lifecycle !== status.get().lifecycle)
            status.write({ ...status.get(), lifecycle: next.lifecycle });
        },
      });
      statuses.add(status);
      return {
        ...opened,
        write,
        author: async <T>(build: (script: Script) => T): Promise<Resolved<T>> => {
          const script = new Script();
          const planned = build(script);
          return script.resolve(planned, await write(script.edits));
        },
        change: {
          ...opened.change,
          subscribe: ({ listener }: { listener: () => void }) => {
            changeListeners.add(listener);
            const stop = opened.change.subscribe({ listener });
            return () => {
              changeListeners.delete(listener);
              stop();
            };
          },
        },
        status: {
          get: () => {
            fieldStatusReads++;
            return status.get();
          },
          subscribe: ({ listener }: { listener: (value: FieldStatus) => void }) => {
            const stop = status.subscribe(listener);
            listener(status.get());
            return stop;
          },
        },
      };
    },
    deferNextExecute: () => deferral((deferred) => (deferredExecute = deferred)),
    deferNextTextList: () => deferral((deferred) => (deferredTextList = deferred)),
    publications: () => publications,
    reads,
    statusReads: () => fieldStatusReads,
    emitStatus: (next) => {
      driven = true;
      for (const status of statuses) status.write(next);
    },
    invalidate: () => {
      for (const listener of changeListeners) listener();
    },
  };
}
