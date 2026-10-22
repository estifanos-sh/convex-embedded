/// <reference lib="dom" />

import { convexToJson, jsonToConvex } from "convex/values";
import { EmbeddedInvalidArgumentError } from "../../lib/error";
import { record } from "../../lib/record";
import { Value } from "../../client/value";
import { json as jsonLanguage, jsonParseLinter } from "@codemirror/lang-json";
import { linter, lintGutter } from "@codemirror/lint";
import { basicSetup, EditorView } from "codemirror";
import { Minted } from "../../lib/minted";
import { button, el } from "./dom";

/** A CodeMirror JSON editor with a diagnostic line under it. */
export class JsonEditor {
  readonly element: HTMLElement;
  private readonly view: EditorView;
  private readonly diagnostic = el("div", { className: "ce-json-diagnostic" });

  constructor(value: string) {
    const editor = el("div", { className: "ce-json-codemirror" });
    this.element = el("div", { className: "ce-json-editor" }, editor, this.diagnostic);
    this.view = new EditorView({
      doc: value,
      extensions: [
        basicSetup,
        jsonLanguage(),
        lintGutter(),
        linter(jsonParseLinter(), { delay: 250 }),
        EditorView.lineWrapping,
        jsonEditorTheme,
        EditorView.updateListener.of((update) => {
          if (update.docChanged) this.validate(update.state.doc.toString());
        }),
      ],
      parent: editor,
    });
    this.validate(value);
  }

  get value(): string {
    return this.view.state.doc.toString();
  }

  close(): void {
    this.view.destroy();
  }

  private validate(value: string): void {
    try {
      parseObject(value);
      this.diagnostic.textContent = "";
      this.diagnostic.dataset.tone = "success";
    } catch (error) {
      this.diagnostic.textContent = error instanceof Error ? error.message : String(error);
      this.diagnostic.dataset.tone = "error";
    }
  }
}

const jsonEditorTheme = EditorView.theme(
  {
    "&": {
      backgroundColor: "transparent",
      color: "var(--ce-foreground-primary)",
      fontSize: "12px",
      minHeight: "260px",
    },
    "&.cm-focused": { outline: "0" },
    ".cm-activeLine": { backgroundColor: "var(--ce-background-secondary)" },
    ".cm-activeLineGutter": {
      backgroundColor: "var(--ce-background-secondary)",
      color: "var(--ce-foreground-muted)",
    },
    ".cm-content": { caretColor: "var(--ce-foreground-primary)", padding: "10px 0" },
    ".cm-diagnostic": {
      backgroundColor: "var(--ce-background-raised)",
      border: "1px solid var(--ce-border-primary)",
      color: "var(--ce-foreground-primary)",
      fontFamily: "var(--ce-font-sans)",
      fontSize: "12px",
    },
    ".cm-diagnostic-error": { borderLeftColor: "var(--ce-border-error)" },
    ".cm-gutters": {
      backgroundColor: "transparent",
      borderRight: "1px solid var(--ce-border-secondary)",
      color: "var(--ce-foreground-disabled)",
    },
    ".cm-line": { padding: "0 12px" },
    ".cm-lintRange-error": {
      backgroundImage:
        "linear-gradient(45deg, transparent 65%, var(--ce-foreground-error) 80%, transparent 90%)",
    },
    ".cm-scroller": {
      fontFamily: "var(--ce-font-mono)",
      lineHeight: "1.5",
      minHeight: "260px",
    },
    ".cm-selectionBackground, &.cm-focused .cm-selectionBackground": {
      backgroundColor: "var(--ce-background-accent-secondary)",
    },
  },
  { dark: true },
);

export function jsonViewer(value: unknown): HTMLElement {
  const text = stringify(value);
  const ids = extractIds(value);
  return el(
    "div",
    { className: "ce-json-viewer" },
    el(
      "div",
      { className: "ce-json-toolbar" },
      button("Copy JSON", () => void navigator.clipboard?.writeText(text)),
      ids.length
        ? button(
            ids.length === 1 ? "Copy ID" : `Copy IDs ${ids.length}`,
            () => void navigator.clipboard?.writeText(ids.join("\n")),
          )
        : null,
    ),
    highlightJson(text),
  );
}

/**
 * Convex's own JSON: a bigint is `{"$integer": …}` and bytes are `{"$bytes": …}`, so what the
 * editor shows parses back to the value the store holds.
 */
export function stringify(value: unknown, indent = 2): string {
  try {
    return JSON.stringify(convexToJson(Value.check(value)), null, indent);
  } catch {
    return JSON.stringify(value, null, indent) ?? String(value);
  }
}

export function parseObject(text: string): Record<string, unknown> {
  const parsed = record(jsonToConvex(JSON.parse(text)));
  if (parsed === undefined) throw new EmbeddedInvalidArgumentError("Expected a JSON object.");
  return parsed;
}

function highlightJson(text: string): HTMLElement {
  const pre = el("pre", { className: "ce-json-highlight" });
  const pattern =
    /("(?:\\u[\da-fA-F]{4}|\\[^u]|[^\\"])*"(?=\s*:))|("(?:\\u[\da-fA-F]{4}|\\[^u]|[^\\"])*")|(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)|\b(true|false)\b|\bnull\b|([{}[\],:])/g;
  let index = 0;
  for (const match of text.matchAll(pattern)) {
    const at = match.index ?? 0;
    if (at > index) pre.append(document.createTextNode(text.slice(index, at)));
    const token = match[0];
    const className = match[1]
      ? "ce-json-token-key"
      : match[2]
        ? "ce-json-token-string"
        : match[3]
          ? "ce-json-token-number"
          : match[4]
            ? "ce-json-token-boolean"
            : token === "null"
              ? "ce-json-token-null"
              : "ce-json-token-punctuation";
    pre.append(el("span", { className, text: token }));
    index = at + token.length;
  }
  if (index < text.length) pre.append(document.createTextNode(text.slice(index)));
  return pre;
}

function extractIds(value: unknown): string[] {
  const ids = new Set<string>();
  const visit = (entry: unknown): void => {
    if (typeof entry === "string" && Minted.owner(entry) !== undefined) {
      ids.add(entry);
      return;
    }
    if (Array.isArray(entry)) {
      for (const item of entry) visit(item);
      return;
    }
    if (entry && typeof entry === "object") {
      for (const item of Object.values(entry)) visit(item);
    }
  };
  visit(value);
  return [...ids];
}
