/-
  When may the interface search only what it found before? `narrows` of fzf/src/matcher.rs says so; here it is proved
  that every line the longer query matches, the shorter one matched too. The queries are those it can say yes to: in
  extended search without `!`, `|`, `$` and `\`, so a query is words between blanks that all have to match.

  Modelled: `split_terms` and the term part of `parse_extended` (fzf/src/pattern.rs), `smart_case`, `can_normalize`,
  `fold`, and what each kind of term asks of a line. The matchers themselves are not proved: that fuzzy means a
  subsequence, exact a piece and prefix a start is tested against the program by `run`. `'word'` is taken to ask for
  a piece and something more (`edge`, anything at all): nothing here depends on what.

  The character tables are anything with the two properties of `Chars`; the test `the_tables_are_as_the_proof_takes_them`
  in matcher.rs checks both on every character of the real ones.
-/
namespace Fzf

structure Chars where
  lower : Char → Char
  norm : Char → Char
  space : Char → Bool
  lower_quote : ∀ c, lower c = '\'' → c = '\''
  lower_norm : ∀ c, lower (norm c) = norm c → norm (lower c) = norm c

inductive Case | respect | ignore | smart

structure Opts where
  case : Case
  fuzzy : Bool
  normalize : Bool
  extended : Bool

inductive Kind | fuzzy | exact | start | word

def tab (c : Char) : Char := if c = '\t' then ' ' else c

/-- The words of a query without escapes; `cur` is the one being read. -/
def words (cur : List Char) : List Char → List (List Char)
  | [] => if cur = [] then [] else [cur]
  | c :: cs =>
    if c = ' ' then (if cur = [] then words [] cs else cur :: words [] cs)
    else words (cur ++ [tab c]) cs

/-- `'word'` -/
def isWord (t : List Char) : Bool := decide (2 < t.length) && t.head? == some '\'' && t.getLast? == some '\''

def parse (o : Opts) (u : List Char) : Kind × List Char :=
  if isWord u then (.word, u.tail.dropLast)
  else if u.head? = some '\'' then (if o.fuzzy then .exact else .fuzzy, u.tail)
  else if u.head? = some '^' then (.start, u.tail)
  else (if o.fuzzy then .fuzzy else .exact, u)

def sensitive (C : Chars) (o : Opts) (t : List Char) : Bool :=
  match o.case with
  | .respect => true
  | .ignore => false
  | .smart => t.any fun c => C.lower c != c

/-- The word as it is looked for. -/
def lowered (C : Chars) (o : Opts) (t : List Char) : List Char := if sensitive C o t then t else t.map C.lower

def canNormalize (C : Chars) (o : Opts) (w : List Char) : Bool := o.normalize && w.all fun c => C.norm c == c

/-- What a character of the line counts as. -/
def fold (C : Chars) (cs nz : Bool) (c : Char) : Char :=
  let c := if cs then c else C.lower c
  if nz then C.norm c else c

def trim (C : Chars) (w line : List Char) : List Char :=
  if w.head?.any C.space then line else line.dropWhile C.space

abbrev Edge := (Char → Char) → List Char → List Char → Prop

def sem (C : Chars) (edge : Edge) (k : Kind) (f : Char → Char) (w line : List Char) : Prop :=
  match k with
  | .fuzzy => w.Sublist (line.map f)
  | .exact => w <:+: line.map f
  | .start => w <+: (trim C w line).map f
  | .word => w <:+: line.map f ∧ edge f w line

def holds (C : Chars) (o : Opts) (edge : Edge) (cs : Bool) (kw : Kind × List Char) (line : List Char) : Prop :=
  kw.2 = [] ∨ sem C edge kw.1 (fold C cs (canNormalize C o kw.2)) kw.2 line

def term (C : Chars) (o : Opts) (edge : Edge) (t line : List Char) : Prop :=
  holds C o edge (sensitive C o t) (parse o (lowered C o t)) line

/-- Without extended search the whole query is one piece. -/
def plain (C : Chars) (o : Opts) (edge : Edge) (q line : List Char) : Prop :=
  holds C o edge (sensitive C o q) (if o.fuzzy then .fuzzy else .exact, lowered C o q) line

def Matches (C : Chars) (o : Opts) (edge : Edge) (q line : List Char) : Prop :=
  if o.extended then ∀ t ∈ words [] q, term C o edge t line else plain C o edge q line

def special (c : Char) : Bool := c == '!' || c == '|' || c == '$' || c == '\\'

def narrows (o : Opts) (old new : List Char) : Prop :=
  old ≠ [] ∧ old <+: new ∧ (o.extended = true → (∀ c ∈ new, special c = false) ∧ ∀ t ∈ words [] old, isWord t = false)

/- ------------------------------------------------------------------------------------------------------- words -/

theorem words_keeps (cur s : List Char) (h : cur ≠ []) : ∃ t ∈ words cur s, cur <+: t := by
  induction s generalizing cur with
  | nil => exact ⟨cur, by simp [words, h], List.prefix_refl _⟩
  | cons c cs ih =>
    unfold words
    split
    · exact ⟨cur, by simp, List.prefix_refl _⟩
    · obtain ⟨t, ht, pre⟩ := ih (cur ++ [tab c]) (by simp)
      exact ⟨t, ht, (List.prefix_append _ _).trans pre⟩

/-- Every word of a shorter query is the start of a word of the longer one. -/
theorem words_grow (cur old new : List Char) (h : old <+: new) :
    ∀ t ∈ words cur old, ∃ t' ∈ words cur new, t <+: t' := by
  induction old generalizing cur new with
  | nil =>
    intro t ht
    by_cases e : cur = []
    · simp [words, e] at ht
    · simp [words, e] at ht
      subst ht
      exact words_keeps t new e
  | cons c cs ih =>
    obtain ⟨rest, rfl⟩ := h
    intro t ht
    rw [List.cons_append]
    unfold words at ht ⊢
    by_cases b : c = ' '
    · by_cases e : cur = []
      · simp only [b, e, if_true] at ht ⊢
        exact ih [] _ (List.prefix_append _ _) t ht
      · simp only [b, e, if_true, if_false, List.mem_cons] at ht ⊢
        cases ht with
        | inl ht => exact ⟨cur, Or.inl rfl, ht ▸ List.prefix_refl _⟩
        | inr ht =>
          obtain ⟨t', m, pre⟩ := ih [] _ (List.prefix_append _ _) t ht
          exact ⟨t', Or.inr m, pre⟩
    · simp only [b, if_false] at ht ⊢
      exact ih _ _ (List.prefix_append _ _) t ht

/- ----------------------------------------------------------------------------------------------------- folding -/

theorem sensitive_grows (C : Chars) (o : Opts) (t t' : List Char) (h : t <+: t') (s : sensitive C o t = true) :
    sensitive C o t' = true := by
  unfold sensitive at s ⊢
  split <;> simp_all
  obtain ⟨c, m, ne⟩ := s
  exact ⟨c, h.subset m, ne⟩

theorem lowered_grows (C : Chars) (o : Opts) (t t' : List Char) (h : t <+: t') : lowered C o t <+: lowered C o t' := by
  unfold lowered
  cases hc : o.case with
  | respect => simp [sensitive, hc, h]
  | ignore => simp [sensitive, hc]; exact h.map _
  | smart =>
    have same : ∀ s : List Char, (if sensitive C o s = true then s else s.map C.lower) = s := by
      intro s
      split
      · rfl
      · rename_i n
        simp [sensitive, hc] at n
        conv => rhs; rw [← List.map_id s]
        exact List.map_congr_left n
    rw [same, same]
    exact h

/-- Where the longer word is looked for with more care, a character that counts as one of the shorter word's
    characters there counts as it for the shorter word too. -/
theorem fold_looser (C : Chars) (o : Opts) (t t' w w' : List Char) (ht : t <+: t')
    (hw : ∀ x ∈ w, x ∈ w')
    (low : sensitive C o t = false → sensitive C o t' = true → ∀ x ∈ w, C.lower x = x)
    (c x : Char) (mx : x ∈ w)
    (e : fold C (sensitive C o t') (canNormalize C o w') c = x) :
    fold C (sensitive C o t) (canNormalize C o w) c = x := by
  have nz : canNormalize C o w' = true → canNormalize C o w = true := by
    unfold canNormalize
    simp only [Bool.and_eq_true, List.all_eq_true]
    exact fun h => ⟨h.1, fun y m => h.2 y (hw y m)⟩
  have plainx : canNormalize C o w = true → C.norm x = x := by
    unfold canNormalize
    simp only [Bool.and_eq_true, List.all_eq_true, beq_iff_eq]
    exact fun h => h.2 x mx
  have grow := sensitive_grows C o t t' ht
  unfold fold at e ⊢
  cases s : sensitive C o t <;> cases s' : sensitive C o t' <;>
    cases n : canNormalize C o w <;> cases n' : canNormalize C o w' <;>
    simp [s, s', n, n'] at e nz grow plainx ⊢
  all_goals try exact e
  all_goals try (rw [e]; exact plainx)
  -- the longer word minds the case, the shorter one does not
  · rw [e]; exact low s s' x mx
  · rw [e, low s s' x mx]; exact plainx
  · have lx := low s s' x mx
    rw [C.lower_norm c (by rw [e]; exact lx)]
    exact e

/- ------------------------------------------------------------------------------------------------------- kinds -/

theorem map_looser (f f' : Char → Char) (w line : List Char)
    (h : ∀ c x, x ∈ w → f' c = x → f c = x) (m : line.map f' = w) : line.map f = w := by
  subst m
  exact List.map_congr_left fun c mc => h c (f' c) (List.mem_map_of_mem mc) rfl

theorem sublist_looser (f f' : Char → Char) (w line : List Char)
    (h : ∀ c x, x ∈ w → f' c = x → f c = x) (s : w.Sublist (line.map f')) : w.Sublist (line.map f) := by
  obtain ⟨l, sub, rfl⟩ := List.sublist_map_iff.mp s
  rw [← map_looser f f' _ l h rfl]
  exact sub.map f

theorem infix_looser (f f' : Char → Char) (w line : List Char)
    (h : ∀ c x, x ∈ w → f' c = x → f c = x) (s : w <:+: line.map f') : w <:+: line.map f := by
  obtain ⟨a, b, e⟩ := s
  obtain ⟨l₁, l₂, rfl, e₁, -⟩ := List.map_eq_append_iff.mp e.symm
  obtain ⟨l₀, l, rfl, -, e'⟩ := List.map_eq_append_iff.mp e₁
  have := map_looser f f' w l h e'
  exact ⟨l₀.map f, l₂.map f, by simp [this]⟩

theorem prefix_looser (f f' : Char → Char) (w line : List Char)
    (h : ∀ c x, x ∈ w → f' c = x → f c = x) (s : w <+: line.map f') : w <+: line.map f := by
  obtain ⟨b, e⟩ := s
  obtain ⟨l, l₂, rfl, e', -⟩ := List.map_eq_append_iff.mp e.symm
  have := map_looser f f' w l h e'
  exact ⟨l₂.map f, by simp [this]⟩

/-- A kind asks at least as much of a line as the kind it came from. -/
inductive Weaker : Kind → Kind → Prop
  | same (k) : k ≠ .word → Weaker k k
  | exactToFuzzy : Weaker .fuzzy .exact
  | wordToExact : Weaker .exact .word
  | wordToFuzzy : Weaker .fuzzy .word

theorem sem_grows (C : Chars) (edge : Edge) (k k' : Kind) (f f' : Char → Char) (w w' line : List Char)
    (wk : Weaker k k') (sub : w.Sublist w') (pre : k = .exact ∨ k = .start → w <+: w' ∨ w <:+: w')
    (pre' : k = .start → w <+: w') (ne : w ≠ [])
    (h : ∀ c x, x ∈ w → f' c = x → f c = x) (s : sem C edge k' f' w' line) : sem C edge k f w line := by
  cases wk with
  | same _ nw =>
    cases k with
    | fuzzy => exact sublist_looser f f' w line h (sub.trans s)
    | exact =>
      refine infix_looser f f' w line h (List.IsInfix.trans ?_ s)
      cases pre (Or.inl rfl) with
      | inl p => exact p.isInfix
      | inr p => exact p
    | start =>
      have p := pre' rfl
      have same : trim C w line = trim C w' line := by
        obtain ⟨r, rfl⟩ := p
        cases w with
        | nil => exact absurd rfl ne
        | cons a l => rfl
      show w <+: (trim C w line).map f
      rw [same]
      exact prefix_looser f f' w _ h (p.trans s)
    | word => exact absurd rfl nw
  | exactToFuzzy =>
    exact sublist_looser f f' w line h (sub.trans s.sublist)
  | wordToExact =>
    refine infix_looser f f' w line h (List.IsInfix.trans ?_ s.1)
    cases pre (Or.inl rfl) with
    | inl p => exact p.isInfix
    | inr p => exact p
  | wordToFuzzy => exact sublist_looser f f' w line h (sub.trans s.1.sublist)

/- -------------------------------------------------------------------------------------------------------- terms -/

/-- What a longer word asks for, seen from a shorter one that is not a `'word'`. -/
theorem parse_grows (o : Opts) (u u' : List Char) (h : u <+: u') (nw : isWord u = false) (ne : (parse o u).2 ≠ []) :
    Weaker (parse o u).1 (parse o u').1 ∧ (parse o u).2.Sublist (parse o u').2 ∧
      ((parse o u).1 = .start → (parse o u).2 <+: (parse o u').2) ∧
      ((parse o u).2 <+: (parse o u').2 ∨ (parse o u).2 <:+: (parse o u').2) := by
  have nonempty : u ≠ [] := by
    rintro rfl
    exact ne (by simp [parse, isWord])
  have head : u'.head? = u.head? := by
    obtain ⟨r, rfl⟩ := h
    cases u with
    | nil => exact absurd rfl nonempty
    | cons a l => rfl
  have tails : u.tail <+: u'.tail := by
    obtain ⟨r, rfl⟩ := h
    cases u with
    | nil => exact absurd rfl nonempty
    | cons a l => exact List.prefix_append _ _
  cases w' : isWord u' with
  | true =>
    have q : u'.head? = some '\'' := by
      simp [isWord] at w'; exact w'.1.2
    have qu : u.head? = some '\'' := head ▸ q
    -- the shorter word stops before the closing quote of the longer one
    have proper : u.length < u'.length := by
      refine Nat.lt_of_le_of_ne h.length_le fun e => ?_
      rw [h.eq_of_length e, w'] at nw
      exact Bool.noConfusion nw
    have inner : u.tail <+: u'.tail.dropLast := by
      refine List.prefix_of_prefix_length_le tails (List.dropLast_prefix _) ?_
      simp only [List.length_tail, List.length_dropLast]
      omega
    have a : parse o u = (if o.fuzzy then .exact else .fuzzy, u.tail) := by simp [parse, nw, qu]
    have b : parse o u' = (.word, u'.tail.dropLast) := by simp [parse, w']
    rw [a, b]
    refine ⟨?_, inner.sublist, ?_, Or.inl inner⟩
    · cases o.fuzzy
      · exact .wordToFuzzy
      · exact .wordToExact
    · cases o.fuzzy <;> simp
  | false =>
    unfold parse
    simp only [nw, w', head, Bool.false_eq_true, if_false]
    split
    · exact ⟨.same _ (by cases o.fuzzy <;> simp), tails.sublist, fun _ => tails, Or.inl tails⟩
    · split
      · exact ⟨.same _ (by simp), tails.sublist, fun _ => tails, Or.inl tails⟩
      · exact ⟨.same _ (by cases o.fuzzy <;> simp), h.sublist, fun _ => h, Or.inl h⟩

theorem parse_inside (o : Opts) (u : List Char) : ∀ x ∈ (parse o u).2, x ∈ u := by
  intro x m
  unfold parse at m
  split at m
  · exact List.mem_of_mem_tail (List.dropLast_subset _ m)
  · split at m
    · exact List.mem_of_mem_tail m
    · split at m
      · exact List.mem_of_mem_tail m
      · exact m

theorem holds_grows (C : Chars) (o : Opts) (edge : Edge) (t t' : List Char) (ht : t <+: t') (line : List Char)
    (kw kw' : Kind × List Char) (inside : ∀ x ∈ kw.2, x ∈ lowered C o t)
    (grows : kw.2 ≠ [] → Weaker kw.1 kw'.1 ∧ kw.2.Sublist kw'.2 ∧ (kw.1 = .start → kw.2 <+: kw'.2) ∧
      (kw.2 <+: kw'.2 ∨ kw.2 <:+: kw'.2))
    (s : holds C o edge (sensitive C o t') kw' line) : holds C o edge (sensitive C o t) kw line := by
  by_cases e : kw.2 = []
  · exact Or.inl e
  obtain ⟨wk, sub, st, pre⟩ := grows e
  have e' : kw'.2 ≠ [] := fun h => e (List.sublist_nil.mp (h ▸ sub))
  refine Or.inr (sem_grows C edge _ _ _ _ _ _ line wk sub (fun _ => pre) st e ?_ (s.resolve_left e'))
  intro c x mx
  refine fold_looser C o t t' _ _ ht (fun y m => sub.subset m) ?_ c x mx
  intro low _ y my
  have mine := inside y my
  unfold lowered at mine
  rw [low] at mine
  -- the shorter word minds no case: with smart case it then has no letter that lowering would change
  cases hc : o.case with
  | respect => simp [sensitive, hc] at low
  | ignore => rename_i high; simp [sensitive, hc] at high low
  | smart =>
    simp [sensitive, hc] at low
    simp only [Bool.false_eq_true, if_false, List.mem_map] at mine
    obtain ⟨z, mz, rfl⟩ := mine
    rw [low z mz]
    exact low z mz

theorem lowered_no_word (C : Chars) (o : Opts) (t : List Char) (h : isWord t = false) : isWord (lowered C o t) = false := by
  unfold lowered
  split
  · exact h
  · refine Bool.eq_false_iff.mpr fun w => ?_
    refine Bool.eq_false_iff.mp h ?_
    simp [isWord, List.head?_map, List.getLast?_map] at w ⊢
    obtain ⟨⟨len, a, ha, qa⟩, b, hb, qb⟩ := w
    exact ⟨⟨len, C.lower_quote a qa ▸ ha⟩, C.lower_quote b qb ▸ hb⟩

/-- Where the interface searches only what it found before, no other line can match. -/
theorem narrows_sound (C : Chars) (o : Opts) (edge : Edge) (old new line : List Char) (n : narrows o old new)
    (m : Matches C o edge new line) : Matches C o edge old line := by
  obtain ⟨-, grown, ext⟩ := n
  unfold Matches at m ⊢
  split
  · rename_i x
    rw [if_pos x] at m
    intro t mt
    obtain ⟨t', mt', pre⟩ := words_grow [] old new grown t mt
    have nw := lowered_no_word C o t ((ext x).2 t mt)
    exact holds_grows C o edge t t' pre line _ _ (parse_inside o _)
      (parse_grows o _ _ (lowered_grows C o t t' pre) nw) (m t' mt')
  · rename_i x
    rw [if_neg x] at m
    have p := lowered_grows C o old new grown
    exact holds_grows C o edge old new grown line (if o.fuzzy then .fuzzy else .exact, lowered C o old)
      (if o.fuzzy then .fuzzy else .exact, lowered C o new) (fun _ h => h)
      (fun _ => ⟨.same _ (by cases o.fuzzy <;> simp), p.sublist, fun _ => p, Or.inl p⟩) m

end Fzf
