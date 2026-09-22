import {
  openBodyController as openPublishedBodyController,
  type BodyController,
} from "../../src/lib/body-controller";
import { openEditorBinding as openPublishedEditorBinding } from "../../src/lib/editor-binding";
import {
  initializeEditor,
  readEditor as readPublishedEditor,
  type EditorField,
  type EditorProjection,
} from "../../src/lib/editor";
import type { Field, MergeDocScope } from "../../../../../packages/embedded/src/runtime/field";

/** The field surface the editor uses, so a test can stand in one member at a time. */
export type SourceEditorField = Pick<
  Field<MergeDocScope<EditorProjection>, "map">,
  "root" | "author" | "group" | "container" | "change" | "status" | "flush" | "close"
>;

/**
 * The source field as the published surface the demo compiles against. The package's source and
 * its emitted declarations each brand `PlanSymbol` with their own symbol, so the one field is
 * typed twice; this is the only place the two meet.
 */
const published = (field: SourceEditorField): EditorField => field as never;

type EditorPort = Parameters<typeof openPublishedEditorBinding>[1];
type EditorInitialDocument = Parameters<typeof openPublishedEditorBinding>[2];

/**
 * Open a binding on a field that already holds `initialDocument`, the way a document reads once
 * someone has typed into it: a field with no blocks tree is seeded here first, so a test about
 * editing starts from content. `openEmptyEditorBinding` opens the field as it is.
 */
export async function openEditorBinding(
  field: SourceEditorField,
  port: EditorPort,
  initialDocument: EditorInitialDocument,
  options?: Parameters<typeof openPublishedEditorBinding>[3],
) {
  const editor = published(field);
  if (initialDocument.length > 0 && (await editor.root.get({ key: "blocks" })) === null) {
    await editor.author((group) => {
      initializeEditor(group, initialDocument);
      return null;
    });
  }
  return await openPublishedEditorBinding(editor, port, initialDocument, options);
}

export async function openEmptyEditorBinding(
  field: SourceEditorField,
  port: EditorPort,
  initialDocument: EditorInitialDocument,
  options?: Parameters<typeof openPublishedEditorBinding>[3],
) {
  return await openPublishedEditorBinding(published(field), port, initialDocument, options);
}

export async function readEditor(field: SourceEditorField) {
  return await readPublishedEditor(published(field));
}

type SourceBodyControllerOptions = Omit<
  Parameters<typeof openPublishedBodyController>[0],
  "open"
> & {
  open: () => Promise<SourceEditorField>;
};

export function openBodyController(options: SourceBodyControllerOptions): BodyController {
  return openPublishedBodyController({
    ...options,
    open: async () => published(await options.open()),
  });
}
