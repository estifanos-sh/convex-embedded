import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import type { FunctionReturnType } from "convex/server";
import { useState } from "react";
import { StyleSheet, Text, View } from "react-native";

import { navigator } from "./client";
import { said } from "./failure";
import { Sheet } from "./screens";
import { palettes, space, type, usePalette, useScheme, type Palette } from "./theme";
import { Banner, Button, Chip, Empty, Group, Loading, Row } from "./ui";
import { ago, exactly } from "./when";

type Revision = FunctionReturnType<typeof api.rev.list>["page"][number];

/** What a revision is, as its badge names it. */
function kind(revision: Revision): { label: string; refused: boolean } {
  switch (revision.origin) {
    case "savepoint":
      return { label: "Savepoint", refused: false };
    case "rejected":
      return { label: "Refused", refused: true };
    case "displaced":
      return { label: "Replaced", refused: false };
    default:
      return { label: "Deleted", refused: false };
  }
}

/** Why the deployment refused a write, in one line, from the refusal its revision keeps. */
function why(revision: Revision): string {
  const data: unknown = revision.data;
  const code =
    typeof data === "object" && data !== null && "code" in data && typeof data.code === "string"
      ? data.code
      : revision.code;
  switch (code) {
    case "LOCKED":
      return "Someone locked the page before this edit arrived.";
    case "FORBIDDEN":
      return "Your role changed before this edit arrived.";
    case "NOT_FOUND":
      return "What it edited was deleted on another device.";
    case "EMBEDDED_INADMISSIBLE":
      return "It crossed a limit the deployment keeps.";
    default:
      return code === undefined ? "The deployment refused it." : `Refused: ${code}.`;
  }
}

/**
 * A page's history (§8.2 History): its savepoints and every write of it the deployment refused,
 * newest first, each restorable. A refused edit is kept here, never lost (Principle 5).
 */
export function HistorySheet({
  screen,
  space,
  page,
}: {
  screen: string;
  space: Id<"spaces">;
  page: Id<"pages">;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const held = useQuery(api.spaces.get, { id: space });
  const revisions = usePaginatedQuery(api.rev.list, { id: page }, { initialNumItems: 32 });
  const save = useMutation(api.rev.create);
  const restore = useMutation(api.rev.restore);
  const [chosen, setChosen] = useState<string | null>(null);
  const [step, setStep] = useState<{ kind: "idle" | "busy" } | { kind: "failed"; message: string }>(
    {
      kind: "idle",
    },
  );
  const editor = held !== undefined && held.member.role !== "viewer";
  const now = Date.now();
  const run = (work: Promise<unknown>) => {
    setStep({ kind: "busy" });
    work.then(
      () => setStep({ kind: "idle" }),
      (error: unknown) => setStep({ kind: "failed", message: said(error) }),
    );
  };
  return (
    <Sheet
      screen={screen}
      title="History"
      trailing={
        editor ? (
          <Button
            busy={step.kind === "busy"}
            kind="secondary"
            label="Savepoint"
            onPress={() => run(save({ id: page }))}
          />
        ) : null
      }
    >
      {step.kind === "failed" ? (
        <View style={styles.pad}>
          <Banner message={step.message} />
        </View>
      ) : null}
      {revisions.status === "LoadingFirstPage" ? (
        <Loading />
      ) : revisions.results.length === 0 ? (
        <Empty
          body="Savepoints you take, and any edit the deployment refused, appear here."
          glyph="history"
          title="No history yet"
        />
      ) : (
        <Group>
          {revisions.results.map((revision) => {
            const { label, refused } = kind(revision);
            const open = chosen === revision.revId;
            return (
              <View key={revision.revId}>
                <Row
                  detail={open ? exactly(revision.createdAt) : ago(revision.createdAt, now)}
                  glyph={refused ? "refused" : "history"}
                  onPress={() => setChosen(open ? null : revision.revId)}
                  selected={open}
                  tint={refused ? colors.status.rejected : undefined}
                  title={refused ? why(revision) : label}
                  trailing={
                    <Chip
                      color={refused ? colors.status.rejected : colors.content.secondary}
                      fill={refused ? colors.statusBackground.rejected : undefined}
                      label={label}
                    />
                  }
                />
                {open && editor ? (
                  <View style={styles.chosen}>
                    <Text style={styles.note}>
                      {refused
                        ? "Restoring writes this edit again, as you made it."
                        : "Restoring puts the page back as it was at this savepoint."}
                    </Text>
                    <Button
                      busy={step.kind === "busy"}
                      glyph="restore"
                      label="Restore"
                      onPress={() => {
                        run(restore({ id: page, revId: revision.revId }));
                        navigator.dismissed(screen);
                      }}
                    />
                  </View>
                ) : null}
              </View>
            );
          })}
        </Group>
      )}
    </Sheet>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    pad: { paddingHorizontal: space.lg },
    chosen: { gap: space.md, paddingHorizontal: space.lg, paddingBottom: space.lg },
    note: {
      fontFamily: type.family,
      fontSize: type.size.footnote,
      lineHeight: type.size.footnote * type.leading.body,
      color: colors.content.secondary,
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
