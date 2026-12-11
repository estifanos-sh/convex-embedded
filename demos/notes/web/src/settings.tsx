import { useAuthActions } from "@convex-dev/auth/react";
import { ChevronRight } from "lucide-react";
import type { ReactElement } from "react";

import { Avatar, AvatarFallback } from "@/components/ui/avatar";
import { Item, ItemActions, ItemContent, ItemDescription, ItemTitle } from "@/components/ui/item";

import { Group } from "./group";
import { Devices } from "./keys";
import { router } from "./lib/client";
import { phrase, sentences, useSync } from "./status";
import { Region } from "./ui";

/**
 * Settings, as the mobile apps group it: who is signed in and Sign out, where sync stands, the
 * account's devices, and Trash, every row on one left edge.
 */
export function Settings(props: { name: string }): ReactElement {
  const { signOut } = useAuthActions();
  const sync = useSync();
  const said = sentences(sync);
  return (
    <div className="mx-auto flex max-w-2xl flex-col gap-6 px-6 pt-2 pb-24 max-md:px-3">
      <Group
        rows={[
          <Item key="who" size="sm">
            <Avatar>
              <AvatarFallback>
                {(Array.from(props.name.trim())[0] ?? "?").toUpperCase()}
              </AvatarFallback>
            </Avatar>
            <ItemContent>
              <ItemTitle>{props.name}</ItemTitle>
              <ItemDescription>Signed in on this browser</ItemDescription>
            </ItemContent>
          </Item>,
          <Item
            key="out"
            size="sm"
            render={<button type="button" />}
            onClick={() => void signOut()}
          >
            <ItemContent>
              <ItemTitle className="text-destructive">Sign out</ItemTitle>
            </ItemContent>
          </Item>,
        ]}
      />
      <Group
        {...(said === null ? {} : { foot: said })}
        rows={[
          <Item key="sync" size="sm">
            <ItemContent>
              <ItemTitle>Sync</ItemTitle>
            </ItemContent>
            <ItemActions className="text-sm text-muted-foreground">{phrase(sync)}</ItemActions>
          </Item>,
          ...(sync.link === "stopped" && sync.code !== null
            ? [
                <Item key="stopped" size="sm">
                  <ItemContent>
                    <ItemTitle>Code</ItemTitle>
                  </ItemContent>
                  <ItemActions className="font-mono text-xs text-muted-foreground">
                    {sync.code}
                  </ItemActions>
                </Item>,
              ]
            : []),
        ]}
      />
      <Region>
        <Devices name={props.name} />
      </Region>
      <Group
        rows={[
          <Item
            key="trash"
            size="sm"
            render={<button type="button" />}
            onClick={() => router.go({ kind: "trash" })}
          >
            <ItemContent>
              <ItemTitle>Trash</ItemTitle>
            </ItemContent>
            <ChevronRight className="size-4 text-muted-foreground" />
          </Item>,
        ]}
      />
    </div>
  );
}
