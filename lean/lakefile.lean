import Lake
open Lake DSL

package «embedded» where

@[default_target] lean_lib «Embedded» {}

lean_exe register where
  root := `Main

lean_exe staging where
  root := `Staged
