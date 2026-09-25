from tool.commands.mutants import Mutants

ROTATED = """diff --git a/crates/storage/src/contract.rs b/crates/storage/src/contract.rs
--- a/crates/storage/src/contract.rs
+++ b/crates/storage/src/contract.rs
@@ -1,3 +1,3 @@
 pub const CURRENT_WIRE_CONTRACT_ID: &str =
-    "sha256:aa";
+    "sha256:bb";
"""
DECLARED = """diff --git a/crates/storage/src/contract.rs b/crates/storage/src/contract.rs
--- a/crates/storage/src/contract.rs
+++ b/crates/storage/src/contract.rs
@@ -8,1 +8,1 @@
-pub const WIRE_REPLAY_WINDOW_MS: i64 = 60_000;
+pub const WIRE_REPLAY_WINDOW_MS: i64 = 30_000;
"""
SOURCE = """diff --git a/crates/merge/src/lib.rs b/crates/merge/src/lib.rs
--- a/crates/merge/src/lib.rs
+++ b/crates/merge/src/lib.rs
@@ -1,1 +1,1 @@
-fn a() {}
+fn b() {}
"""


def test_a_rotated_contract_id_selects_nothing() -> None:
    assert Mutants.relevant(ROTATED + SOURCE) == SOURCE


def test_a_changed_declared_value_is_still_a_change() -> None:
    assert Mutants.relevant(DECLARED) == DECLARED
