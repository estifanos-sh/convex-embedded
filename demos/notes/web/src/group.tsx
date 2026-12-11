import { Fragment, type ReactElement, type ReactNode } from "react";

import { ItemGroup, ItemSeparator } from "@/components/ui/item";

/**
 * A settings group, as shadcn's settings screens: its label, its rows in one bordered list with a
 * hairline between them, and a footnote under it. Rows are `Item`s.
 */
export function Group(props: {
  label?: ReactNode;
  foot?: ReactNode;
  rows: readonly ReactElement[];
}): ReactElement {
  return (
    <section className="flex flex-col gap-2">
      {props.label === undefined ? null : (
        <h2 className="px-1 text-xs font-medium text-muted-foreground">{props.label}</h2>
      )}
      <ItemGroup className="gap-0 overflow-hidden rounded-lg border has-data-[size=sm]:gap-0 *:data-[slot=item]:rounded-none *:data-[slot=item]:focus-visible:ring-inset">
        {props.rows.map((row, at) => (
          <Fragment key={row.key ?? at}>
            {at === 0 ? null : <ItemSeparator className="my-0" />}
            {row}
          </Fragment>
        ))}
      </ItemGroup>
      {props.foot === undefined ? null : (
        <p className="px-1 text-xs text-muted-foreground">{props.foot}</p>
      )}
    </section>
  );
}
