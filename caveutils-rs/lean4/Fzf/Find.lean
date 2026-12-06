/-
  `find2` of fzf/src/scan.rs: the first byte equal to `a` or to `b`, sixteen at a time, the last sixteen overlapping
  what was looked at already. `block` stands for one `_mm_movemask_epi8` with `trailing_zeros`: the first hit among
  the bytes loaded. That the processor does this is trusted; the program is held to the model by `run`.
-/
namespace Fzf

variable {α : Type}

def block (p : α → Bool) (hay : List α) (at_ : Nat) : Option Nat :=
  (((hay.drop at_).take 16).findIdx? p).map (at_ + ·)

/-- The loop and what follows it. -/
def sweep (p : α → Bool) (hay : List α) (at_ : Nat) : Option Nat :=
  if at_ + 16 ≤ hay.length then
    match block p hay at_ with
    | some i => some i
    | none => sweep p hay (at_ + 16)
  else if at_ < hay.length then block p hay (hay.length - 16)
  else none
termination_by hay.length - at_

def find2 (p : α → Bool) (hay : List α) : Option Nat :=
  if hay.length < 16 then hay.findIdx? p else sweep p hay 0

/-- Nothing before `n` is a hit. -/
def Clear (p : α → Bool) (hay : List α) (n : Nat) : Prop := ∀ x ∈ hay.take n, p x = false

theorem findIdx_skip (p : α → Bool) (hay : List α) (n : Nat) (h : Clear p hay n) (hn : n ≤ hay.length) :
    hay.findIdx? p = ((hay.drop n).findIdx? p).map (n + ·) := by
  conv => lhs; rw [← List.take_append_drop n hay]
  rw [List.findIdx?_append, List.findIdx?_eq_none_iff.mpr h, Option.none_or, List.length_take, Nat.min_eq_left hn]
  congr 1
  funext i
  omega

theorem clear_more (p : α → Bool) (hay : List α) (n : Nat) (h : Clear p hay n)
    (hb : ((hay.drop n).take 16).findIdx? p = none) : Clear p hay (n + 16) := by
  intro x hx
  rw [List.take_add, List.mem_append] at hx
  cases hx with
  | inl hx => exact h x hx
  | inr hx => exact List.findIdx?_eq_none_iff.mp hb x hx

/-- A block that has a hit has the first one, when nothing before the block is a hit. -/
theorem block_first (p : α → Bool) (hay : List α) (n i : Nat) (h : Clear p hay n) (hn : n ≤ hay.length)
    (hb : ((hay.drop n).take 16).findIdx? p = some i) : hay.findIdx? p = some (n + i) := by
  have whole : (hay.drop n).findIdx? p = some i := by
    conv => lhs; rw [← List.take_append_drop 16 (hay.drop n)]
    rw [List.findIdx?_append, hb, Option.some_or]
  rw [findIdx_skip p hay n h hn, whole, Option.map_some]

theorem sweep_eq (p : α → Bool) (hay : List α) (long : 16 ≤ hay.length) (n : Nat) (hn : n ≤ hay.length)
    (h : Clear p hay n) : sweep p hay n = hay.findIdx? p := by
  induction hm : hay.length - n using Nat.strongRecOn generalizing n with
  | ind m ih =>
    rw [sweep]
    split
    · rename_i fits
      unfold block
      cases hb : ((hay.drop n).take 16).findIdx? p with
      | some i => rw [Option.map_some]; exact (block_first p hay n i h hn hb).symm
      | none =>
        rw [Option.map_none]
        exact ih (hay.length - (n + 16)) (by omega) (n + 16) fits (clear_more p hay n h hb) rfl
    · rename_i short
      split
      · rename_i rest
        have clearLast : Clear p hay (hay.length - 16) := by
          intro x hx
          exact h x ((List.take_sublist_take_left (by omega : hay.length - 16 ≤ n)).subset hx)
        have all : (hay.drop (hay.length - 16)).take 16 = hay.drop (hay.length - 16) :=
          List.take_of_length_le (by rw [List.length_drop]; omega)
        unfold block
        rw [all, ← findIdx_skip p hay _ clearLast (by omega)]
      · have : n = hay.length := by omega
        subst this
        rw [Clear, List.take_length] at h
        exact (List.findIdx?_eq_none_iff.mpr h).symm

/-- `find2` finds what the plain loop finds, at every length. -/
theorem find2_eq (p : α → Bool) (hay : List α) : find2 p hay = hay.findIdx? p := by
  unfold find2
  split
  · rfl
  · exact sweep_eq p hay (by omega) 0 (Nat.zero_le _) (by simp [Clear])

end Fzf
