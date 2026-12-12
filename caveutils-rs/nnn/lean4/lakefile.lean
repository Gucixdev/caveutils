import Lake
open Lake DSL

/- Core Lean only, so a build takes seconds. -/
package «nnn_rs_lean» where
  leanOptions := #[⟨`autoImplicit, false⟩]

@[default_target]
lean_lib «Nnn» where
  roots := #[`Nnn]

@[default_target]
lean_exe «oracle» where
  root := `Oracle
