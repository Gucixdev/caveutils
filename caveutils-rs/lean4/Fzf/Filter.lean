/-
  `has_subsequence` of fzf/src/algo.rs, the filter every fuzzy match passes first: it takes the first place of each
  character of the pattern after the place of the one before. And the pair of bytes a line of plain ASCII is searched
  for with `find2` when case is not minded.
-/
import Fzf.Find

namespace Fzf

variable {α β : Type} [BEq β] [LawfulBEq β]

def greedy (f : α → β) : List β → List α → Bool
  | [], _ => true
  | p :: ps, t =>
    match t.findIdx? (fun c => f c == p) with
    | some i => greedy f ps (t.drop (i + 1))
    | none => false

/-- Taking the first place each time misses nothing: it says yes exactly when the characters are there in order. -/
theorem greedy_iff (f : α → β) (ps : List β) (t : List α) : greedy f ps t = true ↔ ps.Sublist (t.map f) := by
  induction ps generalizing t with
  | nil => simp [greedy]
  | cons p ps ih =>
    induction t with
    | nil => simp [greedy]
    | cons c cs iht =>
      by_cases e : f c = p
      · subst e
        simp [greedy, List.findIdx?_cons, ih]
      · have e' : (f c == p) = false := by simpa using e
        have step : greedy f (p :: ps) (c :: cs) = greedy f (p :: ps) cs := by
          simp only [greedy, List.findIdx?_cons, e', Bool.false_eq_true, if_false]
          cases cs.findIdx? (fun c => f c == p) <;> simp
        rw [step, iht, List.map_cons]
        constructor
        · exact fun h => h.cons _
        · intro h
          cases h with
          | cons _ h => exact h
          | cons₂ => exact absurd rfl e

def asciiLower (b : Nat) : Nat := if 65 ≤ b ∧ b ≤ 90 then b + 32 else b
def asciiUpper (b : Nat) : Nat := if 97 ≤ b ∧ b ≤ 122 then b - 32 else b

/-- A byte is one of the pair exactly when it lowers to the character, for a character that is not upper case. -/
theorem pair_iff (c p : Nat) (h : ¬(65 ≤ p ∧ p ≤ 90)) : (c = p ∨ c = asciiUpper p) ↔ asciiLower c = p := by
  unfold asciiLower asciiUpper
  split <;> split <;> omega

end Fzf
