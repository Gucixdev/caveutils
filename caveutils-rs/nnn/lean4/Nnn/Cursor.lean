/-!
Model of `Cursor::go` and the moves built on it in `nnn/src/cursor.rs`, over `Int` like the `isize` of the Rust. A state is
the cursor `cur` and the `first` entry on the screen. `go` puts the cursor on `target` (kept inside the list) and the screen
where `want` says (a step that comes within the margin of an edge scrolls by the step, a jump does not), then moves it to the
nearest position that shows the cursor and leaves no blank rows under the list when the list is longer than the screen.

Theorems (for a list with entries and a screen of at least one row): the cursor is always in the list; always on the
screen; the screen never starts so late that rows under the list stay blank; and the screen is the position nearest to
`want` among all those that show the cursor and leave no blank tail. The last is what `julia/run` finds with HiGHS, here
for every list, screen and state. Every move ends in `go`, so the first three hold after any key.
-/
namespace Nnn

/-- `isize >> 1` of the Rust is the floor of half. -/
theorem half (rows : Int) : rows >>> 1 = rows / 2 := by
  rw [Int.shiftRight_eq_div_pow]
  rfl

structure St where
  cur : Int
  first : Int
  deriving DecidableEq, Repr

/-- Where the screen would like to start: scrolled by the step when a step comes within the margin of an edge. -/
def want (s : St) (target rows : Int) (jump : Bool) : Int :=
  let margin := min (3 : Int) (rows >>> 1)
  let delta := target - s.cur
  if !jump && ((target < s.first + margin && delta < 0) || (target > s.first + rows - margin - 1 && delta > 0))
  then s.first + delta else s.first

def clampT (target entries : Int) : Int := max (min target (entries - 1)) 0

def go (s : St) (target entries rows : Int) (jump : Bool) : St :=
  let t := clampT target entries
  let f := want s t rows jump
  { cur := t, first := max (min f (min t (entries - rows))) (max (t - (rows - 1)) 0) }

def down (s : St) (entries rows : Int) (around : Bool) : St :=
  if 0 < entries && (around || s.cur + 1 < entries) then go s ((s.cur + 1) % entries) entries rows false else s

def up (s : St) (entries rows : Int) (around : Bool) : St :=
  if 0 < entries && (around || 0 < s.cur) then go s ((s.cur + entries - 1) % entries) entries rows false else s

def page (s : St) (isDown half : Bool) (entries rows : Int) : St :=
  if entries == 0 then s else
  let step := if half then rows >>> 1 else rows - 1
  let s1 := go s (if isDown then s.first + rows - 1 else s.first) entries rows true
  let s2 : St := { s1 with first := max (s1.first + (if isDown then step else -step)) 0 }
  go s2 s2.cur entries rows true

/-- The screen positions that show `target` and, when the list is longer than the screen, leave no blank row under it. -/
def Feasible (t entries rows e : Int) : Prop := 0 ≤ e ∧ t - (rows - 1) ≤ e ∧ e ≤ t ∧ e ≤ entries - rows

theorem go_in_list (s : St) (target entries rows : Int) (jump : Bool) (he : 0 < entries) :
    0 ≤ (go s target entries rows jump).cur ∧ (go s target entries rows jump).cur < entries := by
  simp only [go, clampT]
  omega

theorem go_on_screen (s : St) (target entries rows : Int) (jump : Bool) (hr : 0 < rows) :
    (go s target entries rows jump).first ≤ (go s target entries rows jump).cur ∧
    (go s target entries rows jump).cur < (go s target entries rows jump).first + rows := by
  simp only [go, clampT]
  omega

theorem go_no_blank_tail (s : St) (target entries rows : Int) (jump : Bool) (he : 0 < entries) :
    (go s target entries rows jump).first ≤ max (entries - rows) 0 := by
  simp only [go, clampT]
  omega

theorem go_first_nonneg (s : St) (target entries rows : Int) (jump : Bool) :
    0 ≤ (go s target entries rows jump).first := by
  simp only [go]
  omega

/-- No position that shows the cursor and leaves no blank tail is nearer to where the screen wanted to start. -/
theorem go_nearest (s : St) (target entries rows : Int) (jump : Bool) (hr : 0 < rows) (e : Int)
    (hf : Feasible (clampT target entries) entries rows e) :
    ((go s target entries rows jump).first - want s (clampT target entries) rows jump).natAbs
      ≤ (e - want s (clampT target entries) rows jump).natAbs := by
  obtain ⟨h1, h2, h3, h4⟩ := hf
  simp only [go]
  generalize want s (clampT target entries) rows jump = f
  generalize clampT target entries = t at *
  omega

/-- What holds of every state the cursor is left in: in the list, on the screen, no blank tail. -/
def Ok (entries rows : Int) (s : St) : Prop :=
  0 ≤ s.cur ∧ s.cur < entries ∧ 0 ≤ s.first ∧ s.first ≤ s.cur ∧ s.cur < s.first + rows ∧ s.first ≤ max (entries - rows) 0

theorem ok_go (s : St) (target entries rows : Int) (jump : Bool) (he : 0 < entries) (hr : 0 < rows) :
    Ok entries rows (go s target entries rows jump) := by
  simp only [Ok, go, clampT]
  omega

theorem ok_down (s : St) (entries rows : Int) (around : Bool) (he : 0 < entries) (hr : 0 < rows)
    (h : Ok entries rows s) : Ok entries rows (down s entries rows around) := by
  unfold down
  split
  · exact ok_go _ _ _ _ _ he hr
  · exact h

theorem ok_up (s : St) (entries rows : Int) (around : Bool) (he : 0 < entries) (hr : 0 < rows)
    (h : Ok entries rows s) : Ok entries rows (up s entries rows around) := by
  unfold up
  split
  · exact ok_go _ _ _ _ _ he hr
  · exact h

theorem ok_page (s : St) (isDown half : Bool) (entries rows : Int) (he : 0 < entries) (hr : 0 < rows)
    (h : Ok entries rows s) : Ok entries rows (page s isDown half entries rows) := by
  unfold page
  split
  · exact h
  · exact ok_go _ _ _ _ _ he hr

/-- One step down from a state that shows the cursor: the screen moves by at most one row, and the cursor ends as far from
the bottom edge as the margin allows, or as far as it was when that was less (a jump may have left it at the edge: the step
then scrolls with it), unless the list ends there. -/
theorem step_down (s : St) (entries rows : Int) (he : 0 < entries) (hr : 0 < rows) (h : Ok entries rows s)
    (hn : s.cur + 1 < entries) :
    let s' := go s (s.cur + 1) entries rows false
    s.first ≤ s'.first ∧ s'.first ≤ s.first + 1 ∧
    (min (min (3 : Int) (rows >>> 1)) (s.first + rows - 1 - s.cur) ≤ s'.first + rows - 1 - s'.cur ∨ entries ≤ s'.first + rows) := by
  obtain ⟨h1, h2, h3, h4, h5, h6⟩ := h
  have := half rows
  simp [go, clampT, want]
  omega

theorem step_up (s : St) (entries rows : Int) (he : 0 < entries) (hr : 0 < rows) (h : Ok entries rows s)
    (hn : 0 < s.cur) :
    let s' := go s (s.cur - 1) entries rows false
    s.first - 1 ≤ s'.first ∧ s'.first ≤ s.first ∧
    (min (min (3 : Int) (rows >>> 1)) (s.cur - s.first) ≤ s'.cur - s'.first ∨ s'.first = 0) := by
  obtain ⟨h1, h2, h3, h4, h5, h6⟩ := h
  have := half rows
  simp [go, clampT, want]
  omega

end Nnn
