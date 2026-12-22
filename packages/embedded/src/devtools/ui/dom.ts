import type { Panel } from "../../../../../docs/spec/runtime/client.yaml";
/// <reference lib="dom" />

export type Child = HTMLElement | Text | string | number | false | null | undefined;

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  options: {
    className?: string;
    dataset?: Record<string, string | number | boolean | undefined>;
    on?: Partial<Record<keyof HTMLElementEventMap, (event: Event) => void>>;
    text?: string | number;
  } = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (options.className) node.className = options.className;
  if (options.text !== undefined) node.textContent = String(options.text);
  for (const [key, value] of Object.entries(options.dataset ?? {})) {
    if (value !== undefined) node.dataset[key] = String(value);
  }
  for (const [event, handler] of Object.entries(options.on ?? {})) {
    if (handler !== undefined) node.addEventListener(event, handler);
  }
  node.append(...present(children));
  return node;
}

export function replace(parent: HTMLElement, ...children: Child[]): void {
  parent.replaceChildren(...present(children));
}

function present(children: Child[]): Array<HTMLElement | Text | string> {
  return children.flatMap((child) => {
    if (child === null || child === undefined || child === false) return [];
    return [typeof child === "object" ? child : String(child)];
  });
}

export function button(label: string, onClick: () => void, className = ""): HTMLButtonElement {
  return el("button", {
    className: `ce-button ${className}`.trim(),
    on: { click: onClick },
    text: label,
  });
}

export function badge(label: string, tone = "neutral"): HTMLElement {
  return el("span", { className: `ce-badge ce-badge-${tone}`, text: label });
}

export function empty(message: string): HTMLElement {
  return el("div", { className: "ce-empty", text: message });
}

export function segmented(
  items: readonly string[],
  active: string,
  select: (item: string) => void,
  label: (item: string) => string = (item) => item,
): HTMLElement {
  return el(
    "div",
    { className: "ce-segmented" },
    ...items.map((item) =>
      el("button", {
        className: "ce-segment",
        dataset: { active: item === active },
        on: { click: () => select(item) },
        text: label(item),
      }),
    ),
  );
}

/** {@link Panel} */
export function metrics(
  items: ReadonlyArray<{ label: string; value: string | number; warn?: boolean; alarm?: boolean }>,
): HTMLElement {
  return el(
    "div",
    { className: "ce-metrics" },
    ...items.map(({ label, value, warn, alarm }) =>
      el(
        "div",
        { className: "ce-metric", dataset: { warn, alarm } },
        el("span", { text: label }),
        el("strong", { text: value }),
      ),
    ),
  );
}

/** {@link Panel} */
export function table(
  headings: readonly string[],
  rows: ReadonlyArray<readonly Child[]>,
): HTMLElement {
  return headed(
    headings,
    el(
      "tbody",
      {},
      ...rows.map((cells) => el("tr", {}, ...cells.map((cell) => el("td", {}, cell)))),
    ),
  );
}

/** {@link Panel} */
export function headed(headings: readonly string[], body: HTMLElement): HTMLElement {
  return el(
    "table",
    { className: "ce-table" },
    el("thead", {}, el("tr", {}, ...headings.map((heading) => el("th", { text: heading })))),
    body,
  );
}

/** {@link Panel} */
export function section(title: string, ...children: Child[]): HTMLElement {
  return el("div", { className: "ce-section" }, el("h3", { text: title }), ...children);
}

/** {@link Panel} */
export function time(value: number | undefined): string {
  if (value === undefined || !Number.isFinite(value)) return "";
  return new Date(value).toISOString().slice(11, 23);
}

export function setStatus(node: HTMLElement, message: string, tone = "neutral"): void {
  node.textContent = message;
  node.dataset.tone = tone;
}

export function rowId(row: Record<string, unknown>): string {
  const id = row._id ?? row.localStorageId ?? row.localId ?? row.jobId;
  return typeof id === "string" ? id : "";
}

export const styleText = `
.ce-root{
  --ce-font-sans:"GT America","Inter Variable",Inter,ui-sans-serif,system-ui,-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;
  --ce-font-mono:"Berkeley Mono",ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;
  --ce-background-primary:#111111;--ce-background-secondary:#171717;--ce-background-tertiary:#202020;--ce-background-raised:#262626;
  --ce-background-accent:#5b5bd6;--ce-background-accent-secondary:#25254a;
  --ce-background-success-secondary:#132818;--ce-background-warning-secondary:#332611;--ce-background-error-secondary:#351718;
  --ce-foreground-primary:#f5f5f5;--ce-foreground-secondary:#c8c8c8;--ce-foreground-muted:#8f8f8f;--ce-foreground-disabled:#676767;
  --ce-foreground-accent:#8b8cff;--ce-foreground-success:#4ade80;--ce-foreground-warning:#fbbf24;--ce-foreground-error:#ff6b6b;
  --ce-border-primary:#303030;--ce-border-secondary:#242424;--ce-border-selected:#7474ff;--ce-border-error:#ef4444;
  --ce-row-hover:#1d1d1d;--ce-row-selected:#292943;--ce-input-background:#121212;
}
.ce-mount{width:100%;max-width:100%;height:100%;min-width:0;min-height:0;overflow:hidden}
.ce-root{width:100%;max-width:100%;height:100%;min-height:360px;max-height:100%;background:var(--ce-background-primary);color:var(--ce-foreground-primary);font:13px/1.42 var(--ce-font-sans);display:grid;grid-template-rows:auto minmax(0,1fr);overflow:hidden}
.ce-root *{box-sizing:border-box}
.ce-tabs{display:flex;align-items:center;gap:4px;border-bottom:1px solid var(--ce-border-primary);background:var(--ce-background-secondary);padding:0 12px;overflow-x:auto}
.ce-tab{border:0;border-bottom:2px solid transparent;background:transparent;color:var(--ce-foreground-muted);padding:11px 14px 10px;cursor:pointer;font:13px/1.2 var(--ce-font-sans);font-weight:600}
.ce-tab:hover{color:var(--ce-foreground-secondary)}
.ce-tab[data-active=true]{border-bottom-color:var(--ce-border-selected);color:var(--ce-foreground-primary)}
.ce-panel{width:100%;max-width:100%;min-width:0;min-height:0;overflow:hidden;background:var(--ce-background-primary)}
.ce-tab-panel{width:100%;max-width:100%;height:100%;min-width:0;min-height:0;overflow:hidden;display:none}
.ce-tab-panel[data-active=true]{display:block}
.ce-page{height:100%;min-height:0;display:flex;flex-direction:column;background:var(--ce-background-primary)}
.ce-page-body{flex:1;min-width:0;min-height:0;overflow:hidden}
.ce-admin-grid{height:100%;min-width:0;min-height:0;display:grid;grid-template-columns:minmax(0,1fr) minmax(320px,34%);background:var(--ce-background-primary)}
.ce-admin-grid[data-detail=false]{grid-template-columns:minmax(0,1fr)}
.ce-admin-main{min-width:0;min-height:0;overflow:auto}
.ce-admin-detail{min-width:0;min-height:0;overflow:auto;border-left:1px solid var(--ce-border-primary);background:var(--ce-background-secondary)}
.ce-toolbar{display:flex;align-items:center;gap:8px;padding:10px 12px;border-bottom:1px solid var(--ce-border-primary);background:var(--ce-background-secondary);min-height:48px}
.ce-toolbar-spacer{flex:1}
.ce-item{border:0;background:transparent;color:var(--ce-foreground-muted);text-align:left;border-radius:6px;padding:6px 8px;cursor:pointer;display:flex;justify-content:space-between;align-items:center;gap:8px;font:12px var(--ce-font-mono);width:100%}
.ce-item:hover,.ce-item[data-active=true]{background:var(--ce-background-tertiary);color:var(--ce-foreground-primary)}
.ce-table{width:100%;border-collapse:collapse;table-layout:auto;min-width:100%;font:12px var(--ce-font-mono)}
.ce-table th,.ce-table td{padding:7px 10px;border-bottom:1px solid var(--ce-border-secondary);text-align:left;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:320px}
.ce-table th{position:sticky;top:0;background:var(--ce-background-secondary);color:var(--ce-foreground-muted);font-size:11px;font-weight:700;text-transform:uppercase;letter-spacing:.02em;z-index:1}
.ce-row{cursor:pointer}
.ce-row:hover{background:var(--ce-row-hover)}
.ce-row[data-active=true]{background:var(--ce-row-selected)}
.ce-row[data-alarm=true]{box-shadow:inset 3px 0 0 var(--ce-foreground-error)}
.ce-section{padding:14px 16px;border-bottom:1px solid var(--ce-border-primary)}
.ce-section h3{margin:0 0 10px;font-size:13px;color:var(--ce-foreground-primary)}
.ce-button{min-height:32px;border:1px solid var(--ce-border-primary);background:var(--ce-background-tertiary);color:var(--ce-foreground-primary);border-radius:6px;padding:6px 11px;cursor:pointer;font:13px/1.2 var(--ce-font-sans);display:inline-flex;align-items:center;justify-content:center}
.ce-button:hover{border-color:var(--ce-border-selected);background:var(--ce-background-raised)}
.ce-button:focus-visible,.ce-state-details>summary:focus-visible{outline:2px solid var(--ce-background-accent-secondary);outline-offset:2px}
.ce-button:disabled{cursor:default;opacity:.58}
.ce-button-danger{border-color:var(--ce-border-error);color:var(--ce-foreground-error);background:var(--ce-background-error-secondary)}
.ce-badge{display:inline-flex;align-items:center;border:1px solid var(--ce-border-primary);border-radius:999px;padding:2px 7px;color:var(--ce-foreground-muted);background:var(--ce-background-tertiary);font:10px/1.4 var(--ce-font-mono);font-weight:700;text-transform:uppercase;letter-spacing:.04em}
.ce-badge-error{border-color:var(--ce-border-error);color:var(--ce-foreground-error);background:var(--ce-background-error-secondary)}
.ce-badge-success{border-color:#1f7a3b;color:var(--ce-foreground-success);background:var(--ce-background-success-secondary)}
.ce-badge-pending{border-color:#8a6519;color:var(--ce-foreground-warning);background:var(--ce-background-warning-secondary)}
.ce-input{box-sizing:border-box;width:240px;border:1px solid var(--ce-border-primary);background:var(--ce-input-background);color:var(--ce-foreground-primary);border-radius:6px;padding:8px 10px;font:12px/1.4 var(--ce-font-mono)}
.ce-input:focus{outline:2px solid var(--ce-background-accent-secondary);border-color:var(--ce-border-selected)}
.ce-json-viewer{border:1px solid var(--ce-border-primary);border-radius:7px;background:var(--ce-input-background);overflow:hidden}
.ce-json-toolbar{display:flex;justify-content:flex-end;gap:6px;padding:6px;border-bottom:1px solid var(--ce-border-secondary);background:var(--ce-background-primary)}
.ce-json-toolbar .ce-button{font-size:11px;padding:4px 8px;color:var(--ce-foreground-muted)}
.ce-json-editor{position:relative;border:1px solid var(--ce-border-primary);border-radius:7px;background:var(--ce-input-background);overflow:hidden}
.ce-json-editor:focus-within{outline:2px solid var(--ce-background-accent-secondary);border-color:var(--ce-border-selected)}
.ce-json-diagnostic{min-height:22px;border-top:1px solid var(--ce-border-secondary);padding:4px 9px;color:var(--ce-foreground-muted);font:11px/1.3 var(--ce-font-sans)}
.ce-json-diagnostic:empty{display:none}
.ce-json-diagnostic[data-tone=error]{color:var(--ce-foreground-error)}
.ce-json-highlight{font:12px/1.5 var(--ce-font-mono);white-space:pre-wrap;word-break:break-word;color:var(--ce-foreground-secondary);margin:0;padding:10px 12px}
.ce-json-token-key{color:#9cdcfe}
.ce-json-token-string{color:#ce9178}
.ce-json-token-number{color:#b5cea8}
.ce-json-token-boolean{color:#569cd6}
.ce-json-token-null{color:#c586c0}
.ce-json-token-punctuation{color:#858585}
.ce-empty{color:var(--ce-foreground-muted);padding:16px;overflow-wrap:anywhere}
.ce-state{min-width:0;display:flex;flex-direction:column;align-items:flex-start;gap:8px;padding:16px;color:var(--ce-foreground-muted);font-size:13px;overflow-wrap:anywhere;border-left:3px solid var(--ce-border-error);background:var(--ce-background-error-secondary)}
.ce-state-title{color:var(--ce-foreground-primary);font-size:13px;line-height:1.3}
.ce-state-details{width:100%;max-width:72ch;color:var(--ce-foreground-secondary)}
.ce-state-details>summary{width:max-content;max-width:100%;cursor:pointer;color:var(--ce-foreground-muted);font-size:12px}
.ce-state-detail{max-width:100%;max-height:180px;overflow:auto;margin:8px 0 0;padding:8px 10px;border:1px solid var(--ce-border-secondary);border-radius:5px;background:var(--ce-input-background);color:var(--ce-foreground-error);font:12px/1.45 var(--ce-font-mono);white-space:pre-wrap;overflow-wrap:anywhere}
.ce-state-actions{display:flex;align-items:center;gap:8px;flex-wrap:wrap;padding-top:2px}
.ce-status{color:var(--ce-foreground-muted);font-size:12px}
.ce-status[data-tone=success]{color:var(--ce-foreground-success)}
.ce-status[data-tone=error]{color:var(--ce-foreground-error)}
.ce-label{font-size:11px;font-weight:700;text-transform:uppercase;letter-spacing:.04em;color:var(--ce-foreground-muted);padding:5px 8px 7px}
.ce-segmented{display:inline-flex;align-items:center;gap:2px;border:1px solid var(--ce-border-primary);background:var(--ce-background-primary);border-radius:7px;padding:2px}
.ce-segment{border:0;border-radius:5px;background:transparent;color:var(--ce-foreground-muted);cursor:pointer;font:12px/1.2 var(--ce-font-sans);font-weight:600;padding:5px 9px}
.ce-segment:hover{color:var(--ce-foreground-primary)}
.ce-segment[data-active=true]{background:var(--ce-background-raised);color:var(--ce-foreground-primary);box-shadow:inset 0 0 0 1px var(--ce-border-primary)}
.ce-detail-head{display:flex;gap:8px;align-items:center;padding:10px 12px;border-bottom:1px solid var(--ce-border-primary);background:var(--ce-background-secondary)}
.ce-detail-head>span{color:var(--ce-foreground-muted);font-size:11px;text-transform:uppercase;font-weight:700;letter-spacing:.04em}
.ce-detail-head code{font:12px var(--ce-font-mono);overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:var(--ce-foreground-secondary)}
.ce-detail-head>div{margin-left:auto;display:flex;gap:6px}
.ce-actions{display:flex;gap:8px;align-items:center;margin-top:10px;flex-wrap:wrap}
.ce-error{color:var(--ce-foreground-error);font:12px/1.5 var(--ce-font-mono);margin-top:6px;white-space:pre-wrap}
.ce-kv{display:grid;grid-template-columns:minmax(110px,150px) minmax(0,1fr);gap:7px 14px;font:12px var(--ce-font-mono)}
.ce-kv span:nth-child(odd){color:var(--ce-foreground-muted)}
.ce-kv span:nth-child(even){color:var(--ce-foreground-secondary);overflow:hidden;text-overflow:ellipsis}
.ce-metrics{display:grid;grid-template-columns:repeat(auto-fit,minmax(160px,1fr));gap:10px;padding:12px 16px;border-bottom:1px solid var(--ce-border-primary);background:var(--ce-background-secondary)}
.ce-metric{border:1px solid var(--ce-border-primary);background:var(--ce-background-primary);border-radius:7px;padding:10px 12px;min-width:0}
.ce-metric span{display:block;color:var(--ce-foreground-muted);font-size:11px;font-weight:700;text-transform:uppercase;letter-spacing:.04em;margin-bottom:4px}
.ce-metric strong{display:block;color:var(--ce-foreground-primary);font:16px/1.3 var(--ce-font-mono);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.ce-metric[data-warn=true] strong{color:var(--ce-foreground-warning)}
.ce-metric[data-alarm=true]{border-color:var(--ce-border-error);background:var(--ce-background-error-secondary)}
.ce-metric[data-alarm=true] strong{color:var(--ce-foreground-error)}
.ce-data{width:100%;height:100%;display:grid;grid-template-columns:240px minmax(0,1fr);min-width:0;min-height:0;background:var(--ce-background-primary);overflow:hidden}
.ce-data[data-detail=true]{grid-template-columns:240px minmax(0,1fr) minmax(320px,34%)}
.ce-data-list{min-width:0;min-height:0;overflow:auto;background:var(--ce-background-secondary);padding:8px;border-right:1px solid var(--ce-border-primary)}
.ce-data-main{min-width:0;min-height:0;overflow:auto}
.ce-data-head{display:flex;align-items:baseline;gap:8px;padding:12px 14px 6px;flex-wrap:wrap}
.ce-data-head strong{font:14px var(--ce-font-mono);color:var(--ce-foreground-primary)}
.ce-data-head span{color:var(--ce-foreground-muted)}
.ce-data-head>.ce-button-danger{margin-left:auto}
.ce-indexes{padding:0 14px 10px}
.ce-indexes div{display:flex;gap:12px;padding:2px 0;font:12px var(--ce-font-mono)}
.ce-indexes code{min-width:160px;color:var(--ce-foreground-accent)}
.ce-indexes span{color:var(--ce-foreground-muted)}
.ce-cell{color:var(--ce-foreground-secondary)}
.ce-cell-dim{color:var(--ce-foreground-disabled)}
.ce-cell-alarm{color:var(--ce-foreground-error);font-weight:700}
.ce-cell-warn{color:var(--ce-foreground-warning)}
.ce-sentinel{height:1px;width:100%}
.ce-alerts{display:flex;flex-direction:column;gap:8px;padding:12px 16px;border-bottom:1px solid var(--ce-border-primary);background:var(--ce-background-secondary)}
.ce-alert{border:1px solid var(--ce-border-primary);border-left-width:4px;border-radius:7px;padding:9px 12px;background:var(--ce-background-primary)}
.ce-alert[data-severity=warn]{border-left-color:var(--ce-foreground-warning);background:var(--ce-background-warning-secondary)}
.ce-alert[data-severity=alarm]{border-left-color:var(--ce-foreground-error);background:var(--ce-background-error-secondary)}
.ce-alert-head{display:flex;align-items:baseline;justify-content:space-between;gap:10px}
.ce-alert-head strong{font-size:13px;color:var(--ce-foreground-primary)}
.ce-alert[data-severity=alarm] .ce-alert-head strong{color:var(--ce-foreground-error)}
.ce-alert-head span{color:var(--ce-foreground-muted);font:11px var(--ce-font-mono);flex-shrink:0}
.ce-alert-body{margin:6px 0 0;color:var(--ce-foreground-secondary);font:12px/1.5 var(--ce-font-sans)}
.ce-retained{max-height:200px;overflow:auto;border-top:1px solid var(--ce-border-primary);border-bottom:0}
`;
