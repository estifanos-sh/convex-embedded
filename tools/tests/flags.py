from typing import TYPE_CHECKING

import pytest

from tool.core.error import FailureError
from tool.core.flags import Flags

if TYPE_CHECKING:
    from pathlib import Path

RUSTC = "     Running `rustc --crate-name node crates/node/src/lib.rs --crate-type cdylib"
SHIPPED = {"opt-level": "z", "codegen-units": 1, "lto": "fat", "strip": "symbols"}
CORE = "     Running `rustc --crate-name core --cfg 'feature=\"optimize_for_size\"' -C opt-level=z`"


def log(tmp_path: Path, *lines: str) -> Path:
    path = tmp_path / "cargo.log"
    path.write_text("\n".join(lines) + "\n")
    return path


def test_a_root_invocation_with_every_setting_passes(tmp_path: Path) -> None:
    applied = f"{RUSTC} -C opt-level=z -C lto=fat -C codegen-units=1 -C strip=symbols`"
    Flags(log(tmp_path, CORE, applied), "node", "node").verify(SHIPPED, std="optimize_for_size")


def test_an_rlib_beside_the_cdylib_dropping_lto_fails(tmp_path: Path) -> None:
    dropped = f"{RUSTC} --crate-type rlib -C opt-level=z -C codegen-units=1 -C strip=symbols`"
    with pytest.raises(FailureError, match="lto=fat"):
        Flags(log(tmp_path, dropped), "node", "node").verify(SHIPPED)


@pytest.mark.parametrize(
    ("flags", "missing"),
    [
        ("-C opt-level=3 -C lto=fat -C codegen-units=1 -C strip=symbols", "opt-level=z"),
        ("-C opt-level=z -C lto=fat -C codegen-units=16 -C strip=symbols", "codegen-units=1"),
        ("-C opt-level=z -C lto=fat -C codegen-units=1", "strip=symbols"),
    ],
)
def test_any_setting_cargo_did_not_apply_fails(tmp_path: Path, flags: str, missing: str) -> None:
    with pytest.raises(FailureError, match=missing):
        Flags(log(tmp_path, f"{RUSTC} {flags}`"), "node", "node").verify(SHIPPED)


def test_std_built_without_the_size_feature_fails(tmp_path: Path) -> None:
    applied = f"{RUSTC} -C opt-level=z -C lto=fat -C codegen-units=1 -C strip=symbols`"
    plain = "     Running `rustc --crate-name core -C opt-level=z`"
    with pytest.raises(FailureError, match="optimize_for_size"):
        Flags(log(tmp_path, plain, applied), "node", "node").verify(
            SHIPPED,
            std="optimize_for_size",
        )


def test_a_fresh_root_was_checked_when_it_was_built(tmp_path: Path) -> None:
    fresh = "       Fresh node v0.0.0 (/crates/node)"
    Flags(log(tmp_path, "       Fresh core v0.0.0", fresh), "node", "node").verify(
        SHIPPED,
        std="optimize_for_size",
    )


def test_a_profile_resolves_inheritance_then_environment(tmp_path: Path) -> None:
    manifest = tmp_path / "Cargo.toml"
    manifest.write_text(
        '[profile.release]\nstrip = "symbols"\ncodegen-units = 1\n'
        '[profile.release-wasm]\ninherits = "release"\nlto = "fat"\nopt-level = "z"\n',
    )
    settings = Flags.profile(manifest, "release-wasm", {"CARGO_PROFILE_RELEASE_WASM_STRIP": "none"})
    assert settings["opt-level"] == "z"
    assert settings["lto"] == "fat"
    assert settings["codegen-units"] == 1
    assert settings["strip"] == "none"


def test_a_parent_profile_override_reaches_the_profile_inheriting_it(tmp_path: Path) -> None:
    manifest = tmp_path / "Cargo.toml"
    manifest.write_text(
        '[profile.release]\ncodegen-units = 1\n[profile.release-native]\ninherits = "release"\n',
    )
    env = {"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16"}
    assert Flags.profile(manifest, "release-native", env)["codegen-units"] == "16"
