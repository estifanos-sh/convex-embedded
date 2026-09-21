/// <reference lib="dom" />

import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { render } from "solid-js/web";

import type { DevtoolsSource } from "../../core/source";

import { mergeTailCell, mergeTailDepth } from "../../core/merge";
import type { EmbeddedDevtoolsMergeField } from "../../core/types";
import { copyButton } from "../components";
import { badge, size, time } from "../dom";
import { accessor } from "../solid";
import type { Tab } from "../tab";

const COLUMNS = ["Table", "Row", "Field", "Kind", "Tail", "Pending", "Rejected"];

function key(field: EmbeddedDevtoolsMergeField): string {
  return `${field.table}|${field.rowId}|${field.field}`;
}

function countText(field: EmbeddedDevtoolsMergeField, value: number): string {
  return field.effectRead.status === "unavailable" ? "?" : String(value);
}

function hasCounts(field: EmbeddedDevtoolsMergeField): boolean {
  return field.effectRead.status !== "unavailable";
}

export class MergeTab implements Tab {
  readonly id = "merge";
  readonly label = "merge";
  private stop: (() => void) | undefined;

  constructor(private readonly source: DevtoolsSource) {}

  open(host: HTMLElement): void {
    this.stop = render(() => this.view(), host);
  }

  close(): void {
    this.stop?.();
    this.stop = undefined;
  }

  private view() {
    const { source } = this;
    const snapshot = accessor(source.views.merge);
    const [selected, setSelected] = createSignal("");
    const merge = createMemo(() => snapshot().merge);
    const fields = createMemo(() => merge().fields);
    const field = createMemo(() => fields().find((entry) => key(entry) === selected()));

    createEffect(() => {
      if (!fields().some((entry) => key(entry) === selected())) {
        const [first] = fields();
        setSelected(first === undefined ? "" : key(first));
      }
    });

    return (
      <section class="ce-page">
        <div class="ce-toolbar">
          <h3>Collaborative fields</h3>
          <span class="ce-status">{fields().length}</span>
          <div class="ce-toolbar-spacer" />
          <button class="ce-button" type="button" onClick={() => void source.refresh()}>
            Refresh
          </button>
        </div>
        <div class="ce-page-body">
          <div class="ce-admin-grid" data-detail={Boolean(field())}>
            <main class="ce-admin-main">
              <Show
                when={fields().length > 0}
                fallback={<div class="ce-empty-state">No collaborative fields yet.</div>}
              >
                <MergeTable fields={fields()} selected={selected()} onSelect={setSelected} />
              </Show>
            </main>
            <Show when={field()}>
              {(entry) => (
                <aside class="ce-admin-detail">
                  <MergeDetail field={entry()} />
                </aside>
              )}
            </Show>
          </div>
        </div>
      </section>
    );
  }
}

function MergeTable(props: {
  fields: readonly EmbeddedDevtoolsMergeField[];
  onSelect: (id: string) => void;
  selected: string;
}) {
  return (
    <table class="ce-table ce-data-table">
      <thead>
        <tr>
          <For each={COLUMNS}>{(heading) => <th>{heading}</th>}</For>
        </tr>
      </thead>
      <tbody>
        <For each={props.fields}>
          {(field) => (
            <tr
              class="ce-row"
              data-active={key(field) === props.selected}
              onClick={() => props.onSelect(key(field))}
            >
              <td>{field.table}</td>
              <td>{field.rowId}</td>
              <td>{field.field}</td>
              <td>{badge(field.kind)}</td>
              <td class={hasCounts(field) && field.tail > 0 ? "ce-cell-warn" : "ce-cell-dim"}>
                {mergeTailCell(field)}
              </td>
              <td class={hasCounts(field) && field.pending > 0 ? "ce-cell-warn" : "ce-cell-dim"}>
                {countText(field, field.pending)}
              </td>
              <td class={hasCounts(field) && field.rejected > 0 ? "ce-cell-alarm" : "ce-cell-dim"}>
                {countText(field, field.rejected)}
              </td>
            </tr>
          )}
        </For>
      </tbody>
    </table>
  );
}

function MergeDetail(props: { field: EmbeddedDevtoolsMergeField }) {
  return (
    <div>
      <div class="ce-detail-head">
        <span>{props.field.kind}</span>
        <code>{`${props.field.table}.${props.field.field}`}</code>
        <div>{copyButton("Copy Row ID", props.field.rowId)}</div>
      </div>
      <div class="ce-section ce-kv">
        <span>Row</span>
        <span>{props.field.rowId}</span>
        <span>Epoch</span>
        <span>{props.field.epoch}</span>
        <span>Version</span>
        <span>{props.field.version}</span>
        <span>Accepted cursor</span>
        <span>{props.field.acceptedCursor ?? "none"}</span>
        <span>Checkpoint hash</span>
        <span>{props.field.checkpoint?.hash ?? "none"}</span>
        <span>Through cursor</span>
        <span>{props.field.checkpoint?.throughCursor ?? "(origin)"}</span>
        <span>Checkpoint bytes</span>
        <span>{size(props.field.checkpoint?.bytes)}</span>
        <span>Checkpoint written</span>
        <span>{time(props.field.checkpoint?.createdTime)}</span>
        <span>Tail depth</span>
        <span>{mergeTailDepth(props.field)}</span>
        <span>Tail bytes</span>
        <span>
          {props.field.effectRead.status === "unavailable" ? "?" : size(props.field.tailBytes)}
        </span>
        <span>Pending local</span>
        <span>{countText(props.field, props.field.pending)}</span>
        <span>Rejected</span>
        <span>{countText(props.field, props.field.rejected)}</span>
      </div>
    </div>
  );
}
