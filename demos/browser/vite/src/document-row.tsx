import { memo, type ReactElement } from "react";
import { FileText, Pin } from "lucide-react";

import type { Id } from "../../../app/convex/_generated/dataModel";

const timeFormatter = new Intl.DateTimeFormat(undefined, {
  day: "numeric",
  hour: "numeric",
  minute: "2-digit",
  month: "short",
});

export type DocumentRowDocument = {
  _id: Id<"documents">;
  title: string;
  updatedAt: number;
};

export const DocumentRow = memo(
  function DocumentRow(props: {
    active: boolean;
    document: DocumentRowDocument;
    pinned: boolean;
    onSelect(documentId: Id<"documents">): void;
    onTogglePin(documentId: Id<"documents">): void;
  }): ReactElement {
    return (
      <div className={["documentRow", props.active ? "active" : ""].join(" ")}>
        <button
          className="documentRowSelect"
          type="button"
          onClick={() => props.onSelect(props.document._id)}
          title={props.document.title}
        >
          <FileText className="shrink-0 text-content-tertiary" size={15} />
          <span className="min-w-0 flex-1">
            <span className="block truncate">{props.document.title}</span>
            <span className="block truncate text-xs text-content-tertiary">
              {formatTime(props.document.updatedAt)}
            </span>
          </span>
        </button>
        <button
          className={["documentRowPin", props.pinned ? "active" : ""].join(" ")}
          type="button"
          aria-label={props.pinned ? "Unpin document" : "Pin document"}
          aria-pressed={props.pinned}
          title={props.pinned ? "Unpin from this device" : "Pin to this device"}
          onClick={() => props.onTogglePin(props.document._id)}
        >
          <Pin size={14} />
        </button>
      </div>
    );
  },
  (left, right) =>
    left.active === right.active &&
    left.document._id === right.document._id &&
    left.document.title === right.document.title &&
    left.document.updatedAt === right.document.updatedAt &&
    left.pinned === right.pinned &&
    left.onSelect === right.onSelect &&
    left.onTogglePin === right.onTogglePin,
);

function formatTime(value: number): string {
  return timeFormatter.format(value);
}
