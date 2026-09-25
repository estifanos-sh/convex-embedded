"""The JavaScript each package entry puts in an application: minified, and by source module."""

from collections import Counter
import json
from pathlib import Path
import re
from typing import TYPE_CHECKING, Any, ClassVar

from tool.size.entry import Entry
from tool.size.report import Sizes

if TYPE_CHECKING:
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


class Bundles:
    SCRIPT: ClassVar[Path] = Path(__file__).parents[1] / "node/bundle.mts"
    REGION: ClassVar[re.Pattern[str]] = re.compile(
        r"^//#region (.+?)\n(.*?)^//#endregion",
        re.MULTILINE | re.DOTALL,
    )
    PACKAGE: ClassVar[re.Pattern[str]] = re.compile(r".*node_modules/((?:@[^/]+/)?[^/]+)/")
    MODULES: ClassVar[int] = 25

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell

    def entries(self) -> dict[str, str]:
        """Return each export's ESM file, by export name."""
        manifest = json.loads((self.workspace.package / "package.json").read_text())
        entries = {}
        for name, target in manifest["exports"].items():
            if not name.startswith("./") or name.endswith((".json", ".js")):
                continue
            path = target if isinstance(target, str) else target.get("import", target)
            if isinstance(path, dict):
                path = path.get("default")
            if isinstance(path, str) and path.endswith((".mjs", ".js")):
                entries[name.removeprefix("./")] = path.removeprefix("./")
        return entries

    def read(self) -> dict[str, Any]:
        package = self.workspace.package.resolve()
        entries = self.entries()
        bundles = json.loads(
            self.shell.read("node", self.SCRIPT, package, json.dumps(entries), cwd=package),
        )
        shipped = {
            entry.path: entry for entry in Sizes(self.workspace, self.shell).entries(package)
        }
        result = {}
        for name, path in entries.items():
            bundle = bundles[name]
            outputs = [self.sized(output["name"], output["code"]) for output in bundle["outputs"]]
            closure = Sizes(self.workspace, self.shell).closure(package, [path], shipped)
            result[name] = {
                "entry": path,
                "externals": bundle["externals"],
                "minified": self.total(outputs),
                "outputs": [self.flat(output) for output in outputs],
                "dist": self.flat(Entry.total(closure, name)),
                "sources": self.sources(package, [entry.path for entry in closure]),
            }
        return result

    @staticmethod
    def sized(name: str, code: str) -> Entry:
        return Entry.measure(name, code.encode())

    @staticmethod
    def flat(entry: Entry) -> dict[str, Any]:
        return {"path": entry.path, "raw": entry.raw, "gzip": entry.gzip, "brotli": entry.brotli}

    @classmethod
    def total(cls, outputs: list[Entry]) -> dict[str, Any]:
        return cls.flat(Entry.total(outputs, "minified"))

    def sources(self, package: Path, files: list[str]) -> dict[str, list[dict[str, Any]]]:
        """Return the unminified bytes each source module and npm package puts in `files`."""
        modules: Counter[str] = Counter()
        packages: Counter[str] = Counter()
        for file in files:
            if not file.endswith((".mjs", ".js")):
                continue
            text = (package / file).read_text()
            for match in self.REGION.finditer(text):
                size = len(match.group(2).encode())
                source = match.group(1)
                found = self.PACKAGE.search(source)
                owner = found.group(1) if found else "<package>"
                modules[source if not found else owner] += size
                packages[owner] += size
        return {
            "modules": [
                {"name": name, "raw": size} for name, size in modules.most_common(self.MODULES)
            ],
            "packages": [{"name": name, "raw": size} for name, size in packages.most_common()],
        }
