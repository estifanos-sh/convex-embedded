import { FileText } from "lucide-react";
import { useMutation, usePaginatedQuery } from "convex/react";
import { useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";

import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Item, ItemActions, ItemContent, ItemDescription, ItemTitle } from "@/components/ui/item";

import { SPACES, spaceTitle, pageTitle, type Page, type Space } from "../../lib/workspace";
import { Group } from "./group";
import { clock, router } from "./lib/client";
import { useSignal } from "./lib/signal";
import { useShell } from "./shell";
import { unheld } from "../../lib/failure";
import { Banner, Empty, Loading, More, Region, when } from "./ui";
import { ago } from "../../lib/when";
import { PAGES } from "./space-list";

/** Every space's trashed pages, newest first, each restorable or deleted for good. */
export function Trash(): ReactElement {
  const now = useSignal(clock.now);
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: SPACES });
  const [purging, setPurging] = useState<Page | null>(null);
  const shell = useShell();
  const purge = useMutation(api.pages.purge);
  return (
    <div className="mx-auto flex max-w-2xl flex-col gap-6 px-6 pt-2 pb-24 max-md:px-3">
      <p className="px-1 text-sm text-muted-foreground">
        Pages stay in Trash for 30 days, then are deleted for good.
      </p>
      {spaces.status === "LoadingFirstPage" ? (
        <Loading />
      ) : (
        <>
          <Groups
            spaces={spaces.results}
            exhausted={spaces.status === "Exhausted"}
            now={now}
            onPurge={setPurging}
          />
          <More status={spaces.status} onMore={() => spaces.loadMore(SPACES)} />
        </>
      )}
      <AlertDialog
        open={purging !== null}
        onOpenChange={(open) => (open ? undefined : setPurging(null))}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              Delete “{purging === null ? "" : pageTitle(purging)}” for good?
            </AlertDialogTitle>
            <AlertDialogDescription>
              It and every page inside it are deleted on every device. This can't be undone.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() => {
                if (purging !== null) purge({ id: purging._id }).catch(shell.report);
                setPurging(null);
              }}
            >
              Delete
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

/**
 * Each space's trashed pages; the empty answer shows only once every space is listed and while no
 * space shows a page, has one ahead or loads, which `:has` reads from what the spaces rendered.
 */
function Groups(props: {
  spaces: Space[];
  exhausted: boolean;
  now: number;
  onPurge: (page: Page) => void;
}): ReactElement {
  return (
    <div className="group/trash flex flex-col gap-6">
      {props.spaces.map((space) => (
        <Region
          key={space.space._id}
          fallback={(failure) => (unheld(failure) ? null : <Banner failure={failure} />)}
        >
          <SpaceTrash space={space} now={props.now} onPurge={props.onPurge} />
        </Region>
      ))}
      {props.exhausted ? (
        <div className="group-has-[[data-trashed],[role=status]]/trash:hidden">
          <Empty title="Trash is empty" />
        </div>
      ) : null}
    </div>
  );
}

function SpaceTrash(props: {
  space: Space;
  now: number;
  onPurge: (page: Page) => void;
}): ReactElement | null {
  const shell = useShell();
  const trashed = usePaginatedQuery(
    api.pages.trashed,
    { space: props.space.space._id },
    { initialNumItems: PAGES },
  );
  const restore = useMutation(api.pages.restore);
  if (trashed.status === "LoadingFirstPage") return <Loading />;
  const more = <More status={trashed.status} onMore={() => trashed.loadMore(PAGES)} />;
  if (trashed.results.length === 0)
    return trashed.status === "Exhausted" ? null : <div data-trashed="">{more}</div>;
  return (
    <div data-trashed="">
      <Group
        label={spaceTitle(props.space)}
        rows={trashed.results.map((page) => (
          <Item key={page._id} size="sm">
            <ItemContent>
              <ItemTitle>
                <button
                  type="button"
                  className="flex items-center gap-2 rounded-sm text-left hover:underline focus-visible:ring-[3px] focus-visible:ring-ring/50 focus-visible:outline-none"
                  onClick={() => router.go({ kind: "page", id: page._id })}
                >
                  <span className="inline-flex w-4 justify-center">
                    {page.icon === undefined ? (
                      <FileText className="size-4 text-muted-foreground" />
                    ) : (
                      page.icon
                    )}
                  </span>
                  {pageTitle(page)}
                </button>
              </ItemTitle>
              {page.trashedAt === undefined ? null : (
                <ItemDescription className="pl-6" title={when(page.trashedAt)}>
                  Moved to Trash {ago(page.trashedAt, props.now)}
                </ItemDescription>
              )}
            </ItemContent>
            <ItemActions>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => restore({ id: page._id }).catch(shell.report)}
              >
                Restore
              </Button>
              <Button variant="destructive" size="sm" onClick={() => props.onPurge(page)}>
                Delete
              </Button>
            </ItemActions>
          </Item>
        ))}
      />
      {more}
    </div>
  );
}
