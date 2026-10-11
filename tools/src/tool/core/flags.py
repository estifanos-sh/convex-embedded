import re
import tomllib
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import FailureError

if TYPE_CHECKING:
    from collections.abc import Mapping
    from pathlib import Path


class Flags:
    """Proof from cargo's verbose log that a shipped artifact was built with its profile's settings.

    Cargo can silently drop a setting: it dropped `lto` for every artifact while the root crate
    also had an `rlib` crate type. So each setting the profile asks for is read back from the root
    rustc invocation, never inferred from the artifact's size.
    """

    # What the profile says, by key, and the `-C` flag rustc must receive for it.
    CODEGEN: ClassVar[tuple[tuple[str, str], ...]] = (
        ("opt-level", "opt-level"),
        ("codegen-units", "codegen-units"),
        ("strip", "strip"),
        ("panic", "panic"),
    )
    DEFAULTS: ClassVar[Mapping[str, Mapping[str, object]]] = {
        "release": {"opt-level": 3, "codegen-units": 16, "lto": False},
        "dev": {"opt-level": 0, "codegen-units": 256, "lto": False},
    }
    # A setting rustc takes by default, so cargo passes no flag for it.
    IMPLIED: ClassVar[Mapping[str, str]] = {"strip": "none", "panic": "unwind"}
    OPTION: ClassVar[re.Pattern[str]] = re.compile(r"(?:^|\s)-C\s*([a-z-]+)(?:=(\S+?))?(?=\s|`|$)")

    def __init__(self, log: Path, package: str, crate: str) -> None:
        self.log = log
        self.package = package
        self.crate = crate

    @classmethod
    def profile(cls, manifest: Path, name: str, env: Mapping[str, str]) -> dict[str, object]:
        """Return a profile's effective settings: its inheritance, then cargo's env overrides."""
        profiles = tomllib.loads(manifest.read_text()).get("profile", {})
        chain = []
        current: str | None = name
        while current is not None:
            chain.append(current)
            current = profiles.get(current, {}).get("inherits")
        settings: dict[str, object] = {}
        # Cargo merges a profile's environment over its manifest entry before a child inherits it.
        for link in reversed(chain):
            settings |= cls.DEFAULTS.get(link, {})
            settings |= profiles.get(link, {})
            prefix = f"CARGO_PROFILE_{link.upper().replace('-', '_')}_"
            for variable, value in env.items():
                if variable.startswith(prefix):
                    key = variable.removeprefix(prefix).lower().replace("_", "-")
                    settings[key] = {"true": True, "false": False}.get(value, value)
        return settings

    def verify(
        self,
        settings: Mapping[str, object],
        *,
        std: str | None = None,
        features: tuple[str, ...] = (),
    ) -> None:
        """Check the build against `settings`, its package overrides and the target `features`.

        The root invocation must carry the profile's settings, each overridden package its own,
        and the root and `std` (built with the `std` feature) every target feature.
        """
        invocations = self.invocations()
        root = invocations.get(self.crate)
        if root is None:
            if self.fresh(self.package):
                return
            raise FailureError(what=f"the {self.crate} build", detail=f"no rustc in {self.log}")
        overrides = settings.get("package")
        own = overrides.get(self.package, {}) if isinstance(overrides, dict) else {}
        missing = self.mismatched(root, {**settings, **own})
        lto = settings.get("lto", False)
        if lto not in {False, "off", "false"} and "lto" not in dict(self.OPTION.findall(root)):
            missing.append(f"lto={lto}")
        missing += self.overridden(overrides, invocations)
        core = invocations.get("core")
        if std is not None and (
            (core is None and not self.fresh("core"))
            or (core is not None and f'feature="{std}"' not in core)
        ):
            missing.append(f"build-std feature {std}")
        for crate, invocation in ((self.crate, root), ("core", core)):
            applied = self.OPTION.findall(invocation or "")
            missing += [
                f"{crate} target-feature={feature}"
                for feature in features
                if invocation is not None and ("target-feature", feature) not in applied
            ]
        if missing:
            raise FailureError(
                what=f"the {self.crate} build",
                detail=f"cargo did not apply {', '.join(missing)} (log: {self.log})",
            )

    def overridden(self, overrides: object, invocations: Mapping[str, str]) -> list[str]:
        """Return each package override setting its package's invocation did not receive.

        The root's own override is checked with the root; a package the build neither compiled nor
        kept fresh is outside its graph.
        """
        missing = []
        for package, override in overrides.items() if isinstance(overrides, dict) else ():
            invocation = invocations.get(package.replace("-", "_"))
            if invocation is not None and package != self.package:
                missing += [f"{package} {flag}" for flag in self.mismatched(invocation, override)]
        return missing

    def mismatched(self, invocation: str, settings: Mapping[str, object]) -> list[str]:
        """Return each codegen setting of `settings` that `invocation` did not receive."""
        applied = dict(self.OPTION.findall(invocation))
        return [
            f"{flag}={settings[key]}"
            for key, flag in self.CODEGEN
            if key in settings and applied.get(flag, self.IMPLIED.get(flag)) != str(settings[key])
        ]

    def invocations(self) -> dict[str, str]:
        """Return the rustc command line of every crate the build compiled, by crate name."""
        found = {}
        for line in self.log.read_text().splitlines():
            if "Running `" in line and (name := re.search(r"--crate-name (\S+)", line)):
                found[name.group(1)] = line
        return found

    def fresh(self, package: str) -> bool:
        """Whether cargo kept `package` fresh: the invocation that built it was checked then."""
        return any(f"Fresh {package} " in line for line in self.log.read_text().splitlines())
