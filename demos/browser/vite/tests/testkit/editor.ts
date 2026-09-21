import {
  openBodyController as openPublishedBodyController,
  type BodyController,
} from "../../src/lib/body-controller";
import { openEditorBinding as openPublishedEditorBinding } from "../../src/lib/editor-binding";
import { readEditor as readPublishedEditor, type EditorProjection } from "../../src/lib/editor";
import type { Field } from "../../../../../packages/embedded/src/merge/binding";
import type { MergeDocScope } from "../../../../../packages/embedded/src/runtime/field";

/** The field surface the editor uses, so a test can stand in one member at a time. */
export type SourceEditorField = Pick<
  Field<MergeDocScope<EditorProjection>, "map">,
  "root" | "author" | "group" | "container" | "change" | "status" | "flush" | "close"
>;

type EditorPort = Parameters<typeof openPublishedEditorBinding>[1];
type EditorInitialDocument = Parameters<typeof openPublishedEditorBinding>[2];

export async function openEditorBinding(
  field: SourceEditorField,
  port: EditorPort,
  initialDocument: EditorInitialDocument,
  options?: Parameters<typeof openPublishedEditorBinding>[3],
) {
  return await openPublishedEditorBinding(field as never, port, initialDocument, options);
}

export async function readEditor(field: SourceEditorField) {
  return await readPublishedEditor(field as never);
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
    open: async () => (await options.open()) as never,
  });
}
