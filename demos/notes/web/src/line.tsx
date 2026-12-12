import type { LucideIcon } from "lucide-react";
import type { ReactElement, ReactNode } from "react";

import { Item, ItemContent, ItemMedia } from "@/components/ui/item";
import { cn } from "@/lib/utils";

import { brief, when } from "./ui";

/**
 * One dense line of a list, as Linear's: a glyph where it has one, the title, its secondary text,
 * which gives way first, and the time on the right. A line that opens something is a button; the
 * open one is `current`.
 */
export function Line(props: {
  title: ReactNode;
  sub?: ReactNode;
  glyph?: LucideIcon;
  tone?: "plain" | "refused";
  at?: { readonly at: number; readonly now: number };
  current?: boolean;
  onOpen?: () => void;
}): ReactElement {
  const Glyph = props.glyph;
  return (
    <Item
      size="xs"
      className="h-8 flex-nowrap gap-2 rounded-md px-2 py-0"
      aria-current={props.current === true ? "page" : undefined}
      render={
        props.onOpen === undefined ? undefined : <button type="button" onClick={props.onOpen} />
      }
    >
      {Glyph === undefined ? null : (
        <ItemMedia variant="icon">
          <Glyph
            className={cn(
              "size-4",
              props.tone === "refused" ? "text-destructive" : "text-muted-foreground",
            )}
          />
        </ItemMedia>
      )}
      <ItemContent className="min-w-0 flex-row items-baseline gap-2 group-data-[size=xs]/item:gap-2">
        <span className="shrink truncate text-[0.8125rem] font-medium">{props.title}</span>
        {props.sub === undefined ? null : (
          <span className="min-w-0 shrink-[1000] truncate text-xs text-muted-foreground">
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
