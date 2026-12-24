// Amp's entry to the per-edit conventions check (`tools/hooks/conventions.ts`), which holds every
// rule, generated files included: this hands it each edited file, as `.claude/settings.json` does
// for Claude Code, and adds its findings to the edit's result.
import { spawn } from "node:child_process";
import { join, resolve } from "node:path";
import type { PluginAPI } from "@ampcode/plugin";

export const description =
  "Runs tools/hooks/conventions.ts on each file an agent edits and adds its findings to the edit's result.";

const HOOK = join(resolve(import.meta.dirname, "../.."), "tools/hooks/conventions.ts");

// The hook exits 2 with findings. Any other end, a broken or hung hook among them, adds nothing.
const check = (file: string): Promise<string> =>
  new Promise((done) => {
    const child = spawn("node", [HOOK], { stdio: ["pipe", "ignore", "pipe"], timeout: 30_000 });
    let findings = "";
    child.stderr.setEncoding("utf8").on("data", (chunk: string) => (findings += chunk));
    child.on("error", () => done(""));
    child.on("close", (code) => done(code === 2 ? findings : ""));
    child.stdin.on("error", () => {});
    child.stdin.end(JSON.stringify({ tool_input: { file_path: file } }));
  });

export default function (amp: PluginAPI) {
  amp.on("tool.result", async (event) => {
    if (event.status !== "done") return;
    const files = amp.helpers.filesModifiedByToolCall(event) ?? [];
    const found = await Promise.all(files.map((file) => check(amp.helpers.filePathFromURI(file))));
    const conventions = found.join("");
    if (conventions === "") return;
    const { output } = event;
    return {
      status: "done",
      output:
        typeof output === "object" && output !== null
          ? { ...output, conventions }
          : `${String(output ?? "")}\n${conventions}`,
    };
  });
}
