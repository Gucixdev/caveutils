import Lake
open Lake DSL

/- Core Lean only, so a build takes seconds. -/
package «fzf_rs_lean» where
  leanOptions := #[⟨`autoImplicit, false⟩]

@[default_target]
lean_lib «Fzf» where
  roots := #[`Fzf]

@[default_target]
lean_exe «oracle» where
  root := `Oracle
