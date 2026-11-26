import { mkdir, writeFile } from "node:fs/promises";
import { dirname } from "node:path";

/** The bench's node-side command: writes a report anywhere the tool names, which the browser's own file command refuses. */
export const linearCommands = {
  linearReportWrite: async (
    _commandContext: unknown,
    path: string,
    text: string,
  ): Promise<void> => {
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, text);
  },
};
