import Lake
open Lake DSL

package «embedded» where

@[default_target] lean_lib «Embedded» {}

lean_lib «Oracle» {}

lean_lib «Spec» {}

@[default_target] lean_exe oracle where
  root := `Main

lean_exe search where
  root := `Search
