/// <reference lib="dom" />

import type { EmbeddedConnectionState } from "../../../runtime/connection";
import { wait } from "../../../lib/time";
import { SYSTEM_TABLES } from "../../../runtime/rows";
import { handle } from "../../../runtime/handle";
import type { Span } from "../../../runtime/trace";
import type { TableDef } from "../../../storage/types";
import type { PanelClient } from "../../panel";
import { strings } from "../../spans";
import { button, el, empty, replace, rowId, setStatus } from "../dom";
import { JsonEditor, jsonViewer, parseObject, stringify } from "../json";
import type { Tab } from "../app";

const CELL_MAX = 80;

interface Loaded {
  cursor: string | null;
  error: string | null;
  loading: boolean;
  rows: Record<string, unknown>[];
  stale: boolean;
  table: string;
}

/** The rows table as drawn: its columns, its body, and each row's line by id. */
interface Grid {
  fields: string[];
  body: HTMLTableSectionElement;
  lines: Map<string, HTMLTableRowElement>;
}

/** The store's tables, one page at a time, with one document open to read, edit, or erase. */
export class DataTab implements Tab {
  readonly id = "data";
  readonly label = "Data";
  private tables: TableDef[] | undefined;
  private loaded: Loaded | undefined;
  private selected: string | null = null;
  private editing = false;
  private active = false;
  private editError = "";
  private editor: JsonEditor | undefined;
  private generation = 0;
  private reload: (() => void) | undefined;
  private stops: Array<() => void> = [];
  private readonly list = el("aside", { className: "ce-data-list" });
  private readonly main = el("main", { className: "ce-data-main" });
  private readonly head = el("div", { className: "ce-data-head" });
  private readonly sentinel = el("div", { className: "ce-sentinel" });
  private grid: Grid | undefined;
  private readonly detail = el("aside", { className: "ce-admin-detail" });
  private readonly root = el("div", { className: "ce-data" }, this.list, this.main, this.detail);
  private readonly sentinels = new IntersectionObserver(
    (entries) => {
      const { loaded } = this;
      if (entries.some((entry) => entry.isIntersecting) && loaded?.cursor && !loaded.loading) {
        void this.load(loaded.table, loaded.cursor);
      }
    },
    { root: this.main, rootMargin: "220px" },
  );

  constructor(private readonly client: PanelClient) {}

  open(host: HTMLElement): void {
    host.replaceChildren(this.root);
    this.stops = [
      this.client.connection.subscribe((state) => this.connected(state)),
      this.client.trace.subscribe((span) => this.committed(span)),
    ];
    this.connected(this.client.connection.get());
  }

  close(): void {
    this.generation += 1;
    this.reload?.();
    this.editor?.close();
    this.editor = undefined;
    this.sentinels.disconnect();
    for (const stop of this.stops) stop();
    this.stops = [];
  }

  /** A table whose rows a commit changed while the tab was hidden is read again when it shows. */
  show(active: boolean): void {
    this.active = active;
    if (active && this.loaded?.stale) this.refresh();
  }

  /** The runtime's tables are read once it is ready; a failed open shows its error and the reset. */
  private connected(state: EmbeddedConnectionState): void {
    if (state.local.status === "ready" && this.tables === undefined) {
      const generation = this.generation;
      this.client[handle].store.schema().then(
        (tables) => {
          if (generation !== this.generation) return;
          this.tables = tables;
          this.render();
          if (this.loaded === undefined) void this.load(tables[0]?.name ?? SYSTEM_TABLES[0]);
        },
        () => undefined,
      );
    }
    if (state.local.status !== "ready" && state.local.status !== "starting") {
      this.tables = undefined;
      this.loaded = undefined;
    }
    this.render();
  }

  private committed(span: Span): void {
    const { loaded } = this;
    if (span.name !== "store.commit" || span.end === undefined || loaded === undefined) return;
    if (!strings(span.attributes, "tables").includes(loaded.table)) return;
    loaded.stale = true;
    if (!this.active) return;
    this.reload?.();
    this.reload = wait(100, () => this.refresh());
  }

  /**
   * Every way out of edit mode: a commit that reached the table while it was edited deferred its
   * refresh, which runs now.
   */
  private leave(): void {
    this.editing = false;
    this.editError = "";
    this.renderDetail();
    if (this.loaded?.stale) this.refresh();
  }

  private refresh(): void {
    const { loaded } = this;
    if (loaded === undefined || loaded.loading || this.editing) return;
    loaded.stale = false;
    void this.load(loaded.table);
  }

  /** A next page appends its rows to the table drawn; anything else draws the tab again. */
  private async load(table: string, cursor: string | null = null): Promise<void> {
    const generation = this.generation;
    const previous = this.loaded;
    const appending = cursor !== null && previous?.table === table && this.grid !== undefined;
    const loaded: Loaded = {
      cursor,
      error: null,
      loading: true,
      rows: cursor === null || previous?.table !== table ? [] : previous.rows,
      stale: false,
      table,
    };
    this.loaded = loaded;
    if (previous?.table !== table) {
      this.selected = null;
      this.editing = false;
      this.editError = "";
    }
    if (appending) this.renderHead();
    else this.render();
    let rows: Record<string, unknown>[] = [];
    try {
      const page = await this.client[handle].store.rows(table, cursor);
      if (generation !== this.generation || this.loaded !== loaded) return;
      rows = page.rows;
      for (const row of rows) loaded.rows.push(row);
      loaded.cursor = page.cursor;
    } catch (error) {
      if (generation !== this.generation || this.loaded !== loaded) return;
      loaded.error = message(error);
      loaded.cursor = null;
    }
    loaded.loading = false;
    if (appending && loaded.error === null) this.append(rows);
    else this.render();
    if (loaded.stale) this.refresh();
  }

  /** Appends a page's rows to the table, drawing it again only when they bring a new column. */
  private append(rows: Record<string, unknown>[]): void {
    const { grid, loaded } = this;
    if (grid === undefined || loaded === undefined) return;
    if (rows.some((row) => Object.keys(row).some((key) => !grid.fields.includes(key)))) {
      this.renderMain();
      return;
    }
    this.renderHead();
    grid.body.append(...rows.map((row) => this.line(grid, row)));
    this.observe(loaded);
  }

  /**
   * Watches the sentinel below the table while another page follows; a fresh observation reports
   * at once, so a page too short to scroll still loads the next.
   */
  private observe(loaded: Loaded): void {
    this.sentinels.disconnect();
    if (loaded.cursor === null || loaded.error !== null) {
      this.sentinel.remove();
      return;
    }
    this.main.append(this.sentinel);
    this.sentinels.observe(this.sentinel);
  }

  private select(id: string | null): void {
    const lines = this.grid?.lines;
    const previous = this.selected === null ? undefined : lines?.get(this.selected);
    if (previous !== undefined) previous.dataset.active = "false";
    const next = id === null ? undefined : lines?.get(id);
    if (next !== undefined) next.dataset.active = "true";
    this.selected = id;
    this.leave();
  }

  private render(): void {
    this.renderList();
    this.renderMain();
    this.renderDetail();
  }

  private renderList(): void {
    const { local } = this.client.connection.get();
    const names = [...(this.tables ?? []).map((table) => table.name), ...SYSTEM_TABLES];
    replace(
      this.list,
      el("div", { className: "ce-label", text: "Tables" }),
      ...(this.tables === undefined
        ? [empty(local.status === "failed" ? "Local store failed." : "Waiting for the client.")]
        : names.map((name) =>
            el("button", {
              className: "ce-item",
              dataset: { active: name === this.loaded?.table },
              on: { click: () => void this.load(name) },
              text: name,
            }),
          )),
    );
  }

  private renderMain(): void {
    const { loaded } = this;
    const { local } = this.client.connection.get();
    this.sentinels.disconnect();
    this.grid = undefined;
    if (local.status === "failed") {
      replace(
        this.main,
        el(
          "div",
          { className: "ce-state" },
          el("strong", { className: "ce-state-title", text: "Local store failed to open" }),
          el(
            "details",
            { className: "ce-state-details" },
            el("summary", { text: "Show error details" }),
            el("pre", { className: "ce-state-detail", text: local.error.message }),
          ),
          el(
            "div",
            { className: "ce-state-actions" },
            button("Delete local store and reopen", () => void this.reset(), "ce-button-danger"),
          ),
        ),
      );
      return;
    }
    if (loaded === undefined) {
      replace(
        this.main,
        empty(local.status === "ready" ? "Loading tables..." : "Waiting for the client."),
      );
      return;
    }
    const schema = this.tables?.find((table) => table.name === loaded.table);
    this.renderHead();
    replace(
      this.main,
      this.head,
      schema?.indexes.length
        ? el(
            "div",
            { className: "ce-indexes" },
            ...schema.indexes.map((index) =>
              el(
                "div",
                {},
                el("code", { text: index.name }),
                el("span", { text: index.fields.join(", ") }),
              ),
            ),
          )
        : null,
      loaded.error !== null
        ? el(
            "div",
            { className: "ce-state" },
            el("strong", { className: "ce-state-title", text: "Rows unavailable" }),
            el("pre", { className: "ce-state-detail", text: loaded.error }),
            el(
              "div",
              { className: "ce-state-actions" },
              button("Retry", () => void this.load(loaded.table)),
            ),
          )
        : loaded.rows.length === 0
          ? empty(loaded.loading ? "Loading rows..." : "No rows.")
          : this.table(loaded.rows),
    );
    this.observe(loaded);
  }

  private renderHead(): void {
    const { loaded } = this;
    const { local } = this.client.connection.get();
    if (loaded === undefined) return;
    replace(
      this.head,
      el("strong", { text: loaded.table }),
      el("span", { text: `${loaded.rows.length} loaded` }),
      local.status === "ready" && !local.durable
        ? el("span", {
            className: "ce-status",
            dataset: { tone: "error" },
            text: "In memory: lost on reload (see runtime.open)",
          })
        : null,
      loaded.loading ? el("span", { text: "loading" }) : null,
      button("Clear local data", () => void this.clear(), "ce-button-danger"),
    );
  }

  private table(rows: Record<string, unknown>[]): HTMLElement {
    const grid: Grid = { fields: columns(rows), body: el("tbody"), lines: new Map() };
    this.grid = grid;
    grid.body.append(...rows.map((row) => this.line(grid, row)));
    return el(
      "table",
      { className: "ce-table" },
      el("thead", {}, el("tr", {}, ...grid.fields.map((column) => el("th", { text: column })))),
      grid.body,
    );
  }

  private line(grid: Grid, row: Record<string, unknown>): HTMLTableRowElement {
    const id = rowId(row);
    const line = el(
      "tr",
      {
        className: "ce-row",
        dataset: { active: id === this.selected },
        on: { click: () => this.select(id) },
      },
      ...grid.fields.map((column) => el("td", {}, cell(row[column]))),
    );
    grid.lines.set(id, line);
    return line;
  }

  private renderDetail(): void {
    const { loaded, selected } = this;
    this.editor?.close();
    this.editor = undefined;
    const row = loaded?.rows.find((entry) => rowId(entry) === selected);
    this.root.dataset.detail = String(row !== undefined);
    if (loaded === undefined || row === undefined || selected === null) {
      this.detail.replaceChildren();
      return;
    }
    const editable = this.tables?.some((table) => table.name === loaded.table) ?? false;
    const status = el("span", { className: "ce-status" });
    replace(
      this.detail,
      el(
        "div",
        { className: "ce-detail-head" },
        el("span", { text: "Document" }),
        el("code", { text: selected }),
        el(
          "div",
          {},
          editable && !this.editing
            ? button("Edit", () => {
                this.editing = true;
                this.renderDetail();
              })
            : null,
          button("Copy ID", () => void navigator.clipboard?.writeText(selected)),
          button("Close", () => this.select(null)),
        ),
      ),
      this.editing && editable
        ? this.editorBlock(loaded, selected, row, status)
        : el("div", { className: "ce-section" }, jsonViewer(row)),
      status,
    );
  }

  private editorBlock(
    loaded: Loaded,
    id: string,
    row: Record<string, unknown>,
    status: HTMLElement,
  ): HTMLElement {
    const { _id, _creationTime, ...fields } = row;
    const editor = new JsonEditor(stringify(fields));
    this.editor = editor;
    return el(
      "div",
      { className: "ce-section" },
      editor.element,
      el(
        "div",
        { className: "ce-actions" },
        button("Save", () => {
          Promise.resolve()
            .then(() =>
              this.client[handle].store.write(loaded.table, id, parseObject(editor.value)),
            )
            .then(
              () => {
                this.leave();
                setStatus(status, "Saved", "success");
              },
              (error: unknown) => {
                this.editError = message(error);
                this.renderDetail();
              },
            );
        }),
        button("Cancel", () => this.leave()),
        button(
          "Delete",
          () => {
            if (!confirm(`Delete ${id} from ${loaded.table}?`)) return;
            this.client[handle].store.remove(loaded.table, id).then(
              () => {
                this.select(null);
                setStatus(status, "Deleted", "success");
              },
              (error: unknown) => setStatus(status, message(error), "error"),
            );
          },
          "ce-button-danger",
        ),
      ),
      this.editError ? el("div", { className: "ce-error", text: this.editError }) : null,
    );
  }

  private async clear(): Promise<void> {
    if (
      !confirm(
        "Clear all local embedded data for this browser origin? This removes OPFS-backed local rows and cannot be undone.",
      )
    ) {
      return;
    }
    await this.client[handle].store.clear();
    if (this.loaded) void this.load(this.loaded.table);
  }

  private async reset(): Promise<void> {
    if (
      !confirm(
        "Delete this browser's local embedded store and reopen it fresh? Hosted Convex data is retained.",
      )
    )
      return;
    await this.client.reset().catch(() => undefined);
  }
}

function columns(rows: Record<string, unknown>[]): string[] {
  const set = new Set<string>();
  for (const row of rows) for (const key of Object.keys(row)) set.add(key);
  const rank = (key: string) => (key === "_id" ? 0 : key === "_creationTime" ? 1 : 2);
  return [...set].sort((left, right) => rank(left) - rank(right) || left.localeCompare(right));
}

function cell(value: unknown): HTMLElement {
  const preview =
    value === undefined ? "" : typeof value === "string" ? value : stringify(value, 0);
  return el("span", {
    className: value === null || value === undefined ? "ce-cell-dim" : "ce-cell",
    text: preview.length > CELL_MAX ? `${preview.slice(0, CELL_MAX)}...` : preview,
  });
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
