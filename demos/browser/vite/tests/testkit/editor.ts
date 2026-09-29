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
import { Script, type Resolved, type ScriptWrite } from "../../src/lib/script";
import type { Field, MergeDocScope } from "../../../../../packages/embedded/src/runtime/field";

/**
 * The field surface the editor uses, so a test can stand in one member at a time, beside the
 * body's edit mutation: `write` runs a script as `documents.editBody` does, and `author` builds
 * and runs one as another writer would.
 */
export type SourceEditorField = Pick<
  Field<MergeDocScope<EditorProjection>, "map">,
  "root" | "container" | "change" | "status" | "flush" | "close"
> & {
  write: ScriptWrite;
  author<T>(build: (script: Script) => T): Promise<Resolved<T>>;
};

/**
 * The source field as the published surface the demo compiles against. The package's source and
 * its emitted declarations each brand their types with their own symbols, so the one field is
 * typed twice; this is the only place the two meet.
 */
const published = (field: SourceEditorField): EditorField => field as never;

type EditorPort = Parameters<typeof openPublishedEditorBinding>[2];
type EditorInitialDocument = Parameters<typeof openPublishedEditorBinding>[3];

/**
 * Open a binding on a field that already holds `initialDocument`, the way a document reads once
 * someone has typed into it: a field with no blocks tree is seeded here first, so a test about
 * editing starts from content. `openEmptyEditorBinding` opens the field as it is.
 */
export async function openEditorBinding(
  field: SourceEditorField,
  port: EditorPort,
  initialDocument: EditorInitialDocument,
  options?: Parameters<typeof openPublishedEditorBinding>[4],
) {
  const editor = published(field);
  if (initialDocument.length > 0 && (await editor.root.get({ key: "blocks" })) === null) {
    const script = new Script();
    initializeEditor(script, initialDocument);
    await field.write(script.edits);
  }
  return await openPublishedEditorBinding(editor, field.write, port, initialDocument, options);
}

export async function openEmptyEditorBinding(
  field: SourceEditorField,
  port: EditorPort,
  initialDocument: EditorInitialDocument,
  options?: Parameters<typeof openPublishedEditorBinding>[4],
) {
  return await openPublishedEditorBinding(
    published(field),
    field.write,
    port,
    initialDocument,
    options,
  );
}

export async function readEditor(field: SourceEditorField) {
  return await readPublishedEditor(published(field));
}

type SourceBodyControllerOptions = Omit<
  Parameters<typeof openPublishedBodyController>[0],
  "open" | "write"
> & {
  open: () => Promise<SourceEditorField>;
};

export function openBodyController(options: SourceBodyControllerOptions): BodyController {
  let opened: SourceEditorField | undefined;
  return openPublishedBodyController({
    ...options,
    open: async () => {
      opened = await options.open();
      return published(opened);
    },
    write: async (edits) => {
      if (opened === undefined) throw new Error("The body is not open.");
      return await opened.write(edits);
    },
  });
}
