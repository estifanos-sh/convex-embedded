import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { useMutation, usePaginatedQuery } from "convex/react";
import { useState } from "react";

import { menus } from "./client";
import { decodeFailure, type Failure } from "./failure";
import { Pushed } from "./screens";
import { SpaceBoundary, useSpaceName } from "./space-name";
import { named } from "./commands";
import { Report, useTally, type Answer } from "./tally";
import { Banner, Empty, Group, IconButton, Loading, Row, Section } from "./ui";
import { ago } from "./when";

import { type Space } from "../../lib/workspace";

/**
 * Trash (§8.2): every space's trashed pages, newest first, each restorable to where it was or
 * deleted for good; the deployment deletes what stays 30 days.
 */
export function TrashScreen({ screen }: { screen: string }) {
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 32 });
  const { tally, report } = useTally(
    spaces.status === "LoadingFirstPage" ? undefined : spaces.results.map((each) => each.space._id),
  );
  const [failure, setFailure] = useState<Failure | null>(null);
  return (
    <Pushed screen={screen} title="Trash">
      {failure === null ? null : (
        <Banner action="Dismiss" failure={failure} onPress={() => setFailure(null)} />
      )}
      {tally.kind === "loading" ? <Loading /> : null}
      {tally.kind === "empty" ? (
        <Empty
          body="Pages you move to Trash stay here for 30 days, then are deleted for good."
          title="Trash is empty"
        />
      ) : null}
      {spaces.results.map((space) => (
        <SpaceBoundary
          key={space.space._id}
          sealed={<Report answer={SEALED} report={report} space={space.space._id} />}
        >
          <Trashed
            onFailed={(error) => setFailure(decodeFailure(error))}
            report={report}
            space={space}
          />
        </SpaceBoundary>
      ))}
    </Pushed>
  );
}

const SEALED: Answer = { kind: "sealed" };

function Trashed({
  space,
  report,
  onFailed,
}: {
  space: Space;
  report: (space: Id<"spaces">, answer: Answer) => void;
  onFailed: (error: unknown) => void;
}) {
  const id = space.space._id;
  const pages = usePaginatedQuery(api.pages.trashed, { space: id }, { initialNumItems: 32 });
  const restore = useMutation(api.pages.restore);
  const purge = useMutation(api.pages.purge);
  const name = useSpaceName(space);
  if (pages.status === "LoadingFirstPage") return null;
  const answer = (
    <Report answer={{ kind: "counted", count: pages.results.length }} report={report} space={id} />
  );
  if (pages.results.length === 0) return answer;
  const editor = space.member.role !== "viewer";
  const now = Date.now();
  return (
    <>
      {answer}
      <Section title={name ?? ""} />
      <Group>
        {pages.results.map((page) => (
          <Row
            detail={`Moved here ${ago(page.trashedAt ?? page.updatedAt, now)}`}
            emoji={page.icon}
            key={page._id}
            onLongPress={
              editor
                ? () =>
                    menus.show(named(page), [
                      {
                        label: "Restore",
                        glyph: "restore",
                        run: () => void restore({ id: page._id }).catch(onFailed),
                      },
                      {
                        label: "Delete forever",
                        glyph: "trash",
                        destructive: true,
                        run: () =>
                          menus.confirm(
                            "Delete forever?",
                            `“${named(page)}” and its subpages are deleted on every device. This cannot be undone.`,
                            "Delete forever",
                            () => void purge({ id: page._id }).catch(onFailed),
                          ),
                      },
                    ])
                : undefined
            }
            title={named(page)}
            trailing={
              editor ? (
                <IconButton
                  glyph="restore"
                  label={`Restore ${named(page)}`}
                  onPress={() => void restore({ id: page._id }).catch(onFailed)}
                />
              ) : null
            }
          />
        ))}
      </Group>
    </>
  );
}
