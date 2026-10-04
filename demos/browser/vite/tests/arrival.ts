import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { BlockNoteEditor } from "@blocknote/core";
import { afterEach, expect, test, vi } from "vitest";

import type { Id } from "../../../app/convex/_generated/dataModel";
import type { BlockRow } from "../src/lib/blocks";
import { Body, type BodyClient } from "../src/lib/body";

/** A query's watch whose answer the property sets: a value, or an error the read throws. */
class Answer {
  state: { value: unknown } | { error: Error } | undefined;
  readonly #listeners = new Set<() => void>();

  watch() {
    return {
      onUpdate: (listener: () => void) => {
        this.#listeners.add(listener);
        return () => this.#listeners.delete(listener);
      },
      localQueryResult: () => {
        if (this.state === undefined) return undefined;
        if ("error" in this.state) throw this.state.error;
        return this.state.value;
      },
    };
  }

  set(state: { value: unknown } | { error: Error }): void {
    this.state = state;
    for (const listener of this.#listeners) listener();
  }
}

const ROW: BlockRow = {
  _id: "blocks|1",
  type: "paragraph",
  props: {},
  content: { text: "before ", marks: [] },
  children: {},
};

type Step = "outline" | "blocks" | "edit" | "tick";

afterEach(() => {
  vi.useRealTimers();
});

/**
 * A device that moves to another identity's partition holds a document's rows only once its pull
 * lands: the outline first refuses the document, the blocks answer empty, and a save the editor
 * makes meanwhile is refused. Whatever order those answers, the real rows and the editor's own
 * changes arrive in, and whatever timers run between them, the body ends showing the real rows,
 * with no error left from the window before them.
 */
test("a body shows a document's rows once they arrive after an error and an empty answer", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  await hegel.testAsync(
    async (tc) => {
      const outline = new Answer();
      const blocks = new Answer();
      let held = false;
      // The body watches its outline first, then each page of its blocks.
      let opened = 0;
      const client: BodyClient = {
        watch: (() => (opened++ === 0 ? outline : blocks).watch()) as never,
        mutation: (async () => {
          if (!held) throw new Error("Document not found.");
          return {};
        }) as never,
      };
      const editor = BlockNoteEditor.create({
        initialContent: [{ type: "paragraph", content: "" }],
      });
      const body = new Body(client, editor, "documents|1" as Id<"documents">);
      outline.set({ error: new Error("Document not found.") });
      body.open();
      blocks.set({ value: { page: [], isDone: true, continueCursor: "end" } });
      const steps = tc.draw(
        gs.arrays(gs.sampledFrom<Step>(["outline", "blocks", "edit", "tick"]), { maxSize: 12 }),
      );
      let outlined = false;
      let rowed = false;
      const arrive = (step: Step): void => {
        if (step === "outline" && !outlined) {
          outlined = true;
          held = true;
          outline.set({ value: [ROW._id] });
        }
        if (step === "blocks" && !rowed) {
          rowed = true;
          held = true;
          blocks.set({ value: { page: [ROW], isDone: true, continueCursor: "end" } });
        }
        if (step === "edit" && !(outlined && rowed)) {
          // BlockNote normalizes its document on its own; the body hears it as a change.
          editor.updateBlock(editor.document[0] ?? "", { props: { textAlignment: "center" } });
        }
      };
      for (const step of steps) {
        if (step === "tick") await vi.advanceTimersToNextTimerAsync();
        else arrive(step);
        await Promise.resolve();
      }
      arrive("outline");
      arrive("blocks");
      for (let guard = 0; guard < 100 && vi.getTimerCount() > 0; guard += 1) {
        await vi.runOnlyPendingTimersAsync();
      }
      await body.flush();
      for (let guard = 0; guard < 100 && vi.getTimerCount() > 0; guard += 1) {
        await vi.runOnlyPendingTimersAsync();
      }
      const text = editor.document
        .map((block) =>
          Array.isArray(block.content)
            ? block.content.map((run) => ("text" in run ? run.text : "")).join("")
            : "",
        )
        .join("");
      expect(text).toBe("before ");
      expect(body.status.error).toBeNull();
      await body.close();
    },
    { testCases: 100 },
  );
});
