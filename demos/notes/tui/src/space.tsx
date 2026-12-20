import type { KeyEvent } from "@opentui/core";
import { useKeyboard } from "@opentui/react";
import { usePaginatedQuery } from "convex/react";
import { useState, type ReactNode } from "react";

import { api } from "../../convex/_generated/api.ts";
import type { Id } from "../../convex/_generated/dataModel.ts";
import { pageTitle, title, type Space } from "../../lib/workspace.ts";
import { client } from "./lib/client.ts";
import { Note } from "./note.tsx";
import { Further, Quiet, Row, tone } from "./ui.tsx";

/** Which pane the keys drive. */
export type Focus = "spaces" | "pages" | "note";

/** How many pages of a space's list the pane asks for at a time; moving past the last asks for more. */
const PAGES = 50;

/** Which row a pane shows: the first, or the one chosen by id. */
export type Selection<I> = { readonly kind: "first" } | { readonly kind: "chosen"; readonly id: I };

export const FIRST = { kind: "first" } as const;

/**
 * The open space: its pages, the last edited first, and the selected one open beside them. It
 * takes the keys while its pages or its note have focus.
 */
export function SpaceView(props: {
  space: Space;
  focus: Focus;
  onFocus: (focus: Focus) => void;
  report: (error: unknown) => void;
  pagesWidth: number;
}): ReactNode {
  const { space, onFocus, report } = props;
  const id = space.space._id;
  const editable = space.member.role !== "viewer";
  const pages = usePaginatedQuery(api.pages.list, { space: id }, { initialNumItems: PAGES });
  const [selection, setSelection] = useState<Selection<Id<"pages">>>(FIRST);
  const loaded = pages.status !== "LoadingFirstPage";
  const rows = pages.results;
  const page = selection.kind === "first" ? rows[0] : rows.find((row) => row._id === selection.id);
  // The note pane holds the keys only while a page is open in it.
  const focus: Focus = props.focus === "note" && page === undefined ? "pages" : props.focus;

  const write = (): void => {
    if (!editable) return;
    client
      .mutation(api.pages.create, {
        space: id,
        parent: null,
        after: null,
        title: "",
      })
      .then((created) => {
        setSelection({ kind: "chosen", id: created });
        onFocus("note");
      }, report);
  };

  useKeyboard((key: KeyEvent) => {
    if (focus !== "pages") return;
    const at = rows.findIndex((row) => row === page);
    const go = (by: number): void => {
      if (at + by >= rows.length && pages.status === "CanLoadMore") pages.loadMore(PAGES);
      const next = rows[Math.max(0, Math.min(rows.length - 1, at + by))];
      if (next !== undefined) setSelection({ kind: "chosen", id: next._id });
    };
    switch (key.name) {
      case "up":
      case "k":
        return go(-1);
      case "down":
      case "j":
        return go(1);
      case "left":
      case "h":
        return onFocus("spaces");
      case "right":
      case "l":
      case "tab":
      case "return":
        if (page !== undefined) onFocus("note");
        return;
      case "n":
        return write();
      case "x":
        if (page !== undefined && editable) {
          const next = rows[at + 1] ?? rows[at - 1];
          setSelection(next === undefined ? FIRST : { kind: "chosen", id: next._id });
          client.mutation(api.pages.trash, { id: page._id }).catch(report);
        }
        return;
    }
  });

  return (
    <>
      <box
        width={props.pagesWidth}
        flexShrink={0}
        flexDirection="column"
        paddingTop={1}
        border={["right"]}
        borderColor={focus === "pages" ? tone.muted : tone.faint}
      >
        {!loaded ? (
          <Quiet> …</Quiet>
        ) : rows.length === 0 && pages.status === "Exhausted" ? (
          <Quiet>{editable ? " n new page" : " No pages"}</Quiet>
        ) : (
          <>
            {rows.map((row) => (
              <Row
                key={row._id}
                text={pageTitle(row)}
                muted={title(row) === ""}
                current={row === page}
                focused={focus === "pages"}
              />
            ))}
            <Further status={pages.status} />
          </>
        )}
      </box>
      <box flexGrow={1} flexDirection="column">
        {page === undefined ? null : (
          <Note
            space={space}
            page={page._id}
            active={focus === "note"}
            onLeave={() => onFocus("pages")}
          />
        )}
      </box>
    </>
  );
}
