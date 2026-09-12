/// <reference lib="dom" />

import { createEffect, createMemo, createSignal, For, Show } from "solid-js";

import { crdtTailCell, crdtTailDepth } from "../../core/crdt";
import type { EmbeddedDevtoolsCrdtField, EmbeddedDevtoolsSource } from "../../core/types";
import { copyButton } from "../components";
import { badge, size, time } from "../dom";
import { createViewSnapshot } from "../signal";

const COLUMNS = ["Table", "Row", "Field", "Kind", "Tail", "Pending", "Rejected"];

function key(field: EmbeddedDevtoolsCrdtField): string {
  return `${field.table}|${field.rowId}|${field.field}`;
}

function countText(field: EmbeddedDevtoolsCrdtField, value: number): string {
  return field.effectRead.status === "unavailable" ? "?" : String(value);
}

function hasCounts(field: EmbeddedDevtoolsCrdtField): boolean {
  return field.effectRead.status !== "unavailable";
}

export function CrdtTab(props: { source: EmbeddedDevtoolsSource }) {
  const snapshot = createViewSnapshot(props.source, "crdt");
  const [selected, setSelected] = createSignal("");
  const crdt = createMemo(() => snapshot().crdt);
  const fields = createMemo(() => crdt().fields);
  const field = createMemo(() => fields().find((entry) => key(entry) === selected()));

  createEffect(() => {
    if (!fields().some((entry) => key(entry) === selected())) {
      setSelected(fields()[0] === undefined ? "" : key(fields()[0]!));
    }
  });

  return (
    <section class="ce-page">
      <div class="ce-toolbar">
        <h3>Collaborative fields</h3>
        <span class="ce-status">{fields().length}</span>
        <div class="ce-toolbar-spacer" />
        <button class="ce-button" type="button" onClick={() => void props.source.refresh()}>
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
              <CrdtTable fields={fields()} selected={selected()} onSelect={setSelected} />
            </Show>
          </main>
          <Show when={field()}>
            {(entry) => (
              <aside class="ce-admin-detail">
                <CrdtDetail field={entry()} />
              </aside>
            )}
          </Show>
        </div>
      </div>
    </section>
  );
}

function CrdtTable(props: {
  fields: readonly EmbeddedDevtoolsCrdtField[];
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
                {crdtTailCell(field)}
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

function CrdtDetail(props: { field: EmbeddedDevtoolsCrdtField }) {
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
        <span>{crdtTailDepth(props.field)}</span>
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
