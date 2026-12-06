/-
  The definitions the theorems are about, run: what `run` holds the program to.
  `oracle match` reads queries, one a line, and prints for each whether it has a `'word'` and which of the lines the
  model matches; `oracle find` reads texts and prints where `find2` finds the first `a` or `A`.
-/
import Fzf

open Fzf

/-- The tables on the letters `check.py` uses; the real ones agree on them or the comparison fails. -/
def tables : Chars where
  lower c := if c = 'A' then 'a' else if c = 'E' then 'e' else if c = 'É' then 'é' else c
  norm c := if c = 'é' then 'e' else if c = 'É' then 'E' else c
  space c := c == ' '
  lower_quote := by
    intro c h
    repeat' split at h
    all_goals first | exact h | exact absurd h (by decide)
  lower_norm := by
    intro c h
    by_cases a : c = 'é'
    · subst a; decide
    by_cases b : c = 'É'
    · subst b; exact absurd h (by decide)
    have n : (if c = 'é' then 'e' else if c = 'É' then 'E' else c) = c := by simp [a, b]
    simp only [n] at h ⊢
    simp only [h, n]

/-- `'word'` asks for something more than the piece; what, the model leaves open, so the most it matches is taken. -/
def anything : Edge := fun _ _ _ => True

instance (f : Char → Char) (w line : List Char) : Decidable (anything f w line) := isTrue trivial

def inside (w : List Char) : List Char → Bool
  | [] => w.isEmpty
  | c :: cs => w.isPrefixOf (c :: cs) || inside w cs

theorem inside_iff (w line : List Char) : inside w line = true ↔ w <:+: line := by
  induction line with
  | nil => simp [inside]
  | cons c cs ih => simp [inside, ih, List.infix_cons_iff]

instance (w line : List Char) : Decidable (w <:+: line) := decidable_of_iff _ (inside_iff w line)

instance (k : Kind) (f : Char → Char) (w line : List Char) : Decidable (sem tables anything k f w line) := by
  cases k <;> dsimp only [sem] <;> infer_instance

instance (o : Opts) (q line : List Char) : Decidable (Matches tables o anything q line) := by
  unfold Matches term plain holds
  infer_instance

/-- The same lines as `check.py` makes: every text of up to three of the letters, shorter ones first. -/
def texts (letters : List Char) : Nat → List (List Char)
  | 0 => [[]]
  | n + 1 => [] :: (texts letters n).flatMap fun t => letters.map (· :: t)

def options : String → Option Opts
  | "" => some ⟨.smart, true, true, true⟩
  | "-e" => some ⟨.smart, false, true, true⟩
  | "+x" => some ⟨.smart, true, true, false⟩
  | "-i" => some ⟨.ignore, true, true, true⟩
  | "+i" => some ⟨.respect, true, true, true⟩
  | _ => none

partial def eachLine (f : List Char → IO Unit) : IO Unit := do
  let line ← (← IO.getStdin).getLine
  if line.isEmpty then return
  f (line.toList.filter (· != '\n'))
  eachLine f

def main (args : List String) : IO UInt32 := do
  match args with
  | ["find"] =>
    eachLine fun hay =>
      IO.println (match find2 (fun c => c == 'a' || c == 'A') hay with | some i => toString i | none => "-")
    return 0
  | "match" :: file :: rest =>
    let some o := options (rest.headD "") | return 2
    let lines := (← IO.FS.lines file).toList.map String.toList
    eachLine fun q => do
      let word := o.extended && (words [] q).any isWord
      let bits := lines.map fun l => if decide (Matches tables o anything q l) then '1' else '0'
      IO.println s!"{if word then "w" else "-"} {String.ofList bits}"
    return 0
  | _ => return 2
