import type { LucideIcon } from "lucide-react";
import type { ReactElement, ReactNode } from "react";

import { Item, ItemContent, ItemMedia } from "@/components/ui/item";
import { cn } from "@/lib/utils";

import { brief, when } from "./ui";

/**
 * One dense line of a list, as Linear's: a glyph where it has one, the title, its secondary text,
 * which gives way first, and the time on the right. A line that opens something is a button; the
 * open one is `current`. A refused line puts its secondary text, why and what to do, whole under
 * the title.
 */
export function Line(props: {
  title: ReactNode;
  sub?: ReactNode;
  /** A refused line's page, on its own line under the title; `""` keeps the line's height. */
  context?: string;
  glyph?: LucideIcon;
  tone?: "plain" | "refused";
  at?: { readonly at: number; readonly now: number };
  current?: boolean;
  onOpen?: () => void;
}): ReactElement {
  const Glyph = props.glyph;
  const refused = props.tone === "refused";
  return (
    <Item
      size="xs"
      className={cn(
        "flex-nowrap gap-2 rounded-md px-2",
        refused ? "items-start py-1.5 text-left" : "h-8 py-0",
      )}
      aria-current={props.current === true ? "page" : undefined}
      render={
        props.onOpen === undefined ? undefined : <button type="button" onClick={props.onOpen} />
      }
    >
      {Glyph === undefined ? null : (
        <ItemMedia variant="icon">
          <Glyph className={cn("size-4", refused ? "text-destructive" : "text-muted-foreground")} />
        </ItemMedia>
      )}
      <ItemContent
        className={cn(
          "min-w-0 group-data-[size=xs]/item:gap-2",
          refused
            ? "flex-col gap-0.5 group-data-[size=xs]/item:gap-0.5"
            : "flex-row items-baseline gap-2",
        )}
      >
        <span className={cn("text-[0.8125rem] font-medium", refused ? "" : "shrink truncate")}>
          {props.title}
        </span>
        {props.context === undefined ? null : (
          <span className="block h-4 truncate text-xs text-foreground">
            {props.context === "" ? "\u00a0" : props.context}
          </span>
        )}
        {props.sub === undefined ? null : (
          <span
            className={cn(
              "min-w-0 text-xs text-muted-foreground",
              refused ? "" : "shrink-[1000] truncate",
            )}
          >
            {props.sub}
          </span>
        )}
      </ItemContent>
      {props.at === undefined ? null : (
        <time
          className="shrink-0 text-xs text-muted-foreground tabular-nums"
          dateTime={new Date(props.at.at).toISOString()}
          title={when(props.at.at)}
        >
          {brief(props.at.at, props.at.now)}
        </time>
      )}
    </Item>
  );
}
