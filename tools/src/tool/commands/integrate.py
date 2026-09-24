import argparse
import re
from pathlib import Path

from tool.commands import bindings
from tool.core.command import Commands, command
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace

# Files a generator writes; a conflict in one is resolved by regenerating it, never by hand.
GENERATED = re.compile(
    r"^(crates/storage/src/contract\.rs|crates/mobile/src/dispatch\.rs"
    r"|packages/embedded/src/(contract/generated|expo/contract|storage/contract"
    r"|browser/coordinator/contract)\.ts|packages/embedded/src/component/_generated/.*"
    r"|Cargo\.lock|pnpm-lock\.yaml)$"
)
DIGEST = re.compile(
    r'(sha256:[0-9a-f]+|"[A-Za-z]*(Contract|Digest|Hash|Id|contract|digest|hash)[A-Za-z]*"\s*:)'
)
MARKERS = ("%%%%%%% ", "+++++++ ", "------- ", "\\\\\\\\\\\\\\ ")


def digest_only(path: Path) -> bool:
    """Whether every line inside the file's jj conflict markers is a contract digest or id line."""
    inside = seen = False
    for line in path.read_text().splitlines():
        if line.startswith("<<<<<<< "):
            inside = True
        elif line.startswith(">>>>>>> "):
            inside = False
        elif inside and not line.startswith(MARKERS):
            body = line[1:] if line[:1] in "+- " else line
            if body.strip() in {"", ",", "{", "}", "[", "]"}:
                continue
            if not DIGEST.search(body):
                return False
            seen = True
    return seen


def conflicts(shell: Shell) -> list[str]:
    listed = shell.read("jj", "resolve", "--list", check=False)
    return [line.split()[0] for line in listed.splitlines() if line.strip()]


def regenerate(workspace: Workspace, shell: Shell, source: str, files: list[str]) -> None:
    """Restores generated files from `source`, then regenerates them from this commit's sources."""
    if files:
        shell.run("jj", "restore", "--from", source, *files)
    if "pnpm-lock.yaml" in files:
        shell.run("pnpm", "install", "--offline", "--silent")
    if "Cargo.lock" in files:
        shell.read("cargo", "metadata", "--format-version", "1")
    bindings.bindings(workspace, shell)


def integrate(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    base = shell.read("jj", "log", "-r", "@", "--no-graph", "-T", "commit_id.short()").strip()
    shell.run("jj", "new", base, *args.tips, "-m", args.message)
    regen = [path for path in conflicts(shell) if GENERATED.match(path)]
    shell.say(f"regenerating {len(regen)} generated files")
    try:
        regenerate(workspace, shell, base, regen)
    except Failure as failure:
        shell.say(f"bindings failed (a hand-written conflict likely blocks codegen): {failure}")
    left = conflicts(shell)
    shell.say("conflicts left for judgment:\n" + ("\n".join(left) if left else "(none)"))


def resolve(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    """Resolves a rebased stack bottom-up, the way jj documents it, regenerating generated files."""
    shell = shell.at(args.workspace or workspace.root)
    shell.run("jj", "workspace", "update-stale", check=False)
    while True:
        change = shell.read(
            "jj",
            "log",
            "-r",
            f"roots(({args.base}..{args.top}) & conflicts())",
            "--no-graph",
            "-T",
            "change_id.short()",
        ).strip()
        if not change:
            shell.say("stack clean")
            return
        shell.run("jj", "new", change, "--quiet")
        regen, hand = [], []
        for path in conflicts(shell):
            protocol = re.match(r"^protocol/([^/]+/)?[^/]+\.json$", path)
            if GENERATED.match(path) or (protocol and digest_only(shell.cwd / path)):
                regen.append(path)
            else:
                hand.append(path)
        if hand:
            title = shell.read(
                "jj", "log", "-r", change, "--no-graph", "-T", "description.first_line()"
            )
            raise Failure(f"stopped at {change} ({title.strip()}): {' '.join(hand)}")
        # A merge commit has several parents; the choice does not matter, since the generated
        # files are regenerated from the commit's own sources.
        parents = shell.read(
            "jj",
            "log",
            "-r",
            change,
            "--no-graph",
            "-T",
            'parents.map(|p| p.commit_id()).join(" ")',
        ).split()
        try:
            regenerate(workspace, shell, parents[0], regen)
        except Failure as failure:
            raise Failure(f"bindings failed at {change}: {failure}") from None
        shell.run("jj", "squash", "--quiet")
        shell.say(f"resolved {change}: {len(regen)} generated files")


def register(commands: Commands) -> None:
    parser = command(
        commands,
        "integrate",
        "Merge lane tips onto @ and regenerate every generated-file conflict, leaving only "
        "hand-written conflicts for judgment.",
        integrate,
    )
    parser.add_argument("message")
    parser.add_argument("tips", nargs="+")
    parser = command(
        commands,
        "resolve",
        "Resolve a rebased stack bottom-up: regenerate generated files (and protocol fixtures whose "
        "conflicts are only contract digests) at each conflicted commit; stop at the first "
        "hand-written conflict and name it.",
        resolve,
    )
    parser.add_argument("base")
    parser.add_argument("top")
    parser.add_argument("--workspace", type=Path, help="the jj workspace (default: this checkout)")
