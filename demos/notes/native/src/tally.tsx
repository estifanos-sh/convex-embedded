import type { Id } from "$convex/_generated/dataModel";
import { useCallback, useEffect, useState } from "react";

/** What one space's region answered: the rows it shows, or that its space is sealed to this device. */
export type Answer = { kind: "counted"; count: number } | { kind: "sealed" };

/**
 * A screen of one region per space, as a whole: `loading` until every space answered or one shows
 * rows, `empty` once each answered with none or is sealed, `shown` once one has rows.
 */
export type Tally = { kind: "loading" } | { kind: "empty" } | { kind: "shown" };

type Answers = { readonly key: string; readonly bySpace: ReadonlyMap<Id<"spaces">, Answer> };

/**
 * Every space's answer to the one read `key` names, which each region reports with `report`; an
 * answer to an earlier key is not this read's, so a new key starts from none.
 */
export function useTally(
  spaces: readonly Id<"spaces">[] | undefined,
  key = "",
): { tally: Tally; report: (space: Id<"spaces">, answer: Answer) => void } {
  const [answers, setAnswers] = useState<Answers>({ key, bySpace: new Map() });
  const report = useCallback(
    (space: Id<"spaces">, answer: Answer) =>
      setAnswers((was) => {
        const held = was.key === key ? was.bySpace : new Map<Id<"spaces">, Answer>();
        const before = held.get(space);
        if (
          before?.kind === answer.kind &&
          (before.kind === "sealed" || (answer.kind === "counted" && before.count === answer.count))
        )
          return was;
        return { key, bySpace: new Map(held).set(space, answer) };
      }),
    [key],
  );
  const bySpace = answers.key === key ? answers.bySpace : new Map<Id<"spaces">, Answer>();
  const counted = (space: Id<"spaces">) => {
    const answer = bySpace.get(space);
    return answer?.kind === "counted" && answer.count > 0;
  };
  const tally: Tally =
    spaces === undefined
      ? { kind: "loading" }
      : spaces.some(counted)
        ? { kind: "shown" }
        : spaces.every((space) => bySpace.has(space))
          ? { kind: "empty" }
          : { kind: "loading" };
  return { tally, report };
}

/**
 * A region's answer, reported each time it renders: `report` keeps the answers it already holds,
 * so an unchanged one renders nothing again.
 */
export function Report({
  space,
  answer,
  report,
}: {
  space: Id<"spaces">;
  answer: Answer;
  report: (space: Id<"spaces">, answer: Answer) => void;
}) {
  useEffect(() => report(space, answer), [space, answer, report]);
  return null;
}
