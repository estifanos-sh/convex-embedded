import type { Block } from "@blocknote/core";
import type { Node } from "prosemirror-model";
import type { Transaction } from "prosemirror-state";

import { openEditorBinding, type EditorBindingOptions } from "./editor-binding";
import { equalEditorStatus, type EditorField, type EditorStatus, type Inline } from "./editor";
import type { NativeEditorStructure } from "./editor-extension";
import type { ScriptWrite } from "./script";

type EditorBinding = Pick<
  Awaited<ReturnType<typeof openEditorBinding>>,
  "apply" | "close" | "flush" | "flushCommits" | "status" | "subscribe"
>;

export type BodyOpenPhase = "failed" | "pending" | "ready";

export function bodyOpenPhase(state: {
  failedKey: string | null;
  openedKey: string | null;
  sessionKey: string;
}): BodyOpenPhase {
  if (state.openedKey === state.sessionKey) return "ready";
  return state.failedKey === state.sessionKey ? "failed" : "pending";
}

export interface BodyController {
  apply(transaction: Transaction): Promise<void>;
  close(): Promise<void>;
  flush(): Promise<void>;
  flushCommits(): Promise<void>;
  open(): Promise<void>;
  status(): EditorStatus | null;
  subscribe(listener: (status: EditorStatus | null) => void): () => void;
}

export function openBodyController(options: {
  bind?: (
    field: EditorField,
    write: ScriptWrite,
    port: {
      current?(): Node;
      edit?(contents: ReadonlyMap<string, Inline>): Node | null;
      matches?(document: Block[]): boolean;
      replace(document: Block[]): Node;
      restructure?(structure: NativeEditorStructure): Node;
    },
    initial: Block[],
    options?: EditorBindingOptions,
  ) => Promise<EditorBinding>;
  current?: () => Node;
  edit?: (contents: ReadonlyMap<string, Inline>) => Node | null;
  initial: Block[];
  matches?: (document: Block[]) => boolean;
  open: () => Promise<EditorField>;
  /** Runs one edit script as the body's mutation. */
  write: ScriptWrite;
  replace: (document: Block[]) => Node;
  restructure?: (structure: NativeEditorStructure) => Node;
  commitHoldMs?: number;
  trace?: EditorBindingOptions["trace"];
}): BodyController {
  let binding: EditorBinding | undefined;
  let closed = false;
  let opening: Promise<void> | undefined;
  let closing: Promise<void> | undefined;
  let stopStatus: (() => void) | undefined;
  let snapshot: EditorStatus | null = null;
  const listeners = new Set<(status: EditorStatus | null) => void>();
  const notify = () => {
    const next = binding?.status() ?? null;
    if (next !== null && snapshot !== null && equalEditorStatus(snapshot, next)) return;
    if (next === null && snapshot === null) return;
    snapshot = next;
    const current = Array.from(listeners);
    for (const listener of current) {
      try {
        listener(snapshot);
      } catch {}
    }
  };
  const open = (): Promise<void> => {
    if (closed) return Promise.reject(new Error("Body editor controller is closed."));
    if (opening) return opening;
    opening = (async () => {
      options.trace?.({ kind: "phase", phase: "open" });
      const field = await options.open();
      options.trace?.({ kind: "phase", phase: "field" });
      const bind = options.bind ?? openEditorBinding;
      binding = await bind(
        field,
        options.write,
        {
          current: options.current,
          edit: options.edit,
          matches: options.matches,
          replace: options.replace,
          restructure: options.restructure,
        },
        options.initial,
        { commitHoldMs: options.commitHoldMs, trace: options.trace },
      );
      stopStatus = binding.subscribe(notify);
      options.trace?.({ kind: "phase", phase: "bound" });
    })();
    return opening;
  };
  const current = async () => {
    if (closed) throw new Error("Body editor controller is closed.");
    await open();
    if (!binding) throw new Error("Body editor binding did not open.");
    return binding;
  };
  return {
    apply: async (transaction) => (await current()).apply(transaction),
    close: async () => {
      if (closing) return closing;
      closed = true;
      closing = (async () => {
        try {
          // A field still waiting for its history is released once it arrives, or never; the
          // page does not wait on it to move on.
          if (binding === undefined) {
            void opening?.then(
              () => binding?.close(),
              () => undefined,
            );
          }
          await binding?.close();
        } finally {
          stopStatus?.();
          stopStatus = undefined;
          binding = undefined;
          notify();
        }
      })();
      return closing;
    },
    flush: async () => (await current()).flush(),
    flushCommits: async () => (await current()).flushCommits(),
    open,
    status: () => snapshot,
    subscribe(listener) {
      listeners.add(listener);
      try {
        listener(snapshot);
      } catch {}
      return () => listeners.delete(listener);
    },
  };
}
