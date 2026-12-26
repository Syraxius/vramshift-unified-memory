import Init

/- Finite resource planner. A unit is one driver mapping granule.
   A row is one eligible physical mapping. Equal-sized rows are still
   distinct and each can be used at most once. -/
namespace VRAMShift.Cover

/-- Exactly k mappings of xs can free exactly q units. -/
inductive Reach : List Nat → Nat → Nat → Prop where
  | empty : Reach [] 0 0
  | skip : Reach xs q k → Reach (n :: xs) q k
  | take : Reach xs q k → Reach (n :: xs) (q+n) (k+1)

def cheaper : Option Nat → Option Nat → Option Nat
  | none, b => b
  | a, none => a
  | some a, some b => some (min a b)

/-- The native descending row loop stores this recurrence in-place.
    The subtraction is guarded. Otherwise a larger item could satisfy a
    smaller column and the coverage claim would be false. -/
def cost : List Nat → Nat → Option Nat
  | [], q => if q = 0 then some 0 else none
  | n :: xs, q => cheaper (cost xs q)
      (if n ≤ q then (cost xs (q-n)).map Nat.succ else none)

theorem attainable (xs : List Nat) (q k : Nat) (h : cost xs q = some k) :
    Reach xs q k := by
  induction xs generalizing q k with
  | nil =>
    simp only [cost] at h
    split at h <;> simp_all
    subst_vars
    exact .empty
  | cons n xs ih =>
    rw [cost] at h
    by_cases fits : n ≤ q
    · rw [ite_eq_left fits] at h
      cases prev : cost xs (q-n) with
      | none =>
        simp [prev] at h
        cases old : cost xs q <;> simp [old, cheaper] at h
        exact .skip (ih _ _ (old.trans (congrArg some h)))
      | some x =>
        have take := Reach.take (n:=n) (ih _ _ prev)
        rw [Nat.sub_add_cancel fits] at take
        cases old : cost xs q with
        | none =>
          simp [old, prev, cheaper] at h
          exact h ▸ take
        | some y =>
          simp [old, prev, cheaper] at h
          by_cases le : y ≤ x+1
          · rw [Nat.min_eq_left le] at h
            exact h ▸ Reach.skip (ih _ _ old)
          · rw [Nat.min_eq_right (by omega)] at h
            exact h ▸ take
    · rw [ite_eq_right fits] at h
      cases old : cost xs q <;> simp [old, cheaper] at h
      exact h ▸ Reach.skip (ih _ _ old)

theorem lower_bound (h : Reach xs q k) :
    ∃ best ≤ k, cost xs q = some best := by
  induction h with
  | empty => exact ⟨0, Nat.le_refl _, rfl⟩
  | @skip xs q k n _ ih =>
    obtain ⟨b, le, old⟩ := ih
    rw [cost, old]
    cases (if n ≤ q then (cost xs (q-n)).map Nat.succ else none) with
    | none => exact ⟨b, le, rfl⟩
    | some t => exact ⟨min b t, Nat.le_trans (Nat.min_le_left _ _) le, rfl⟩
  | @take xs q k n _ ih =>
    obtain ⟨b, le, old⟩ := ih
    rw [cost, ite_eq_left (by omega), Nat.add_sub_cancel, old]
    cases cost xs (q+n) with
    | none => exact ⟨b+1, by omega, rfl⟩
    | some t => exact ⟨min t (b+1), Nat.le_trans (Nat.min_le_right _ _) (Nat.succ_le_succ le), rfl⟩

/-- The scan chooses the fewest moves and then least volume among all
    reachable whole-mapping totals between the target and credit. -/
structure Winner (xs : List Nat) (need credit q k : Nat) : Prop where
  enough : need ≤ q
  fits : q ≤ credit
  found : cost xs q = some k
  scan : ∀ v c, need ≤ v → v ≤ credit → cost xs v = some c →
    k < c ∨ (k = c ∧ q ≤ v)

theorem optimal (p : Winner xs need credit q k) :
    Reach xs q k ∧ ∀ v c, need ≤ v → v ≤ credit → Reach xs v c →
      k < c ∨ (k = c ∧ q ≤ v) := by
  refine ⟨attainable _ _ _ p.found, ?_⟩
  intro v c ok fits can
  obtain ⟨best, le, found⟩ := lower_bound can
  have := p.scan v best ok fits found
  omega

theorem no_cover (empty : ∀ v, need ≤ v → v ≤ credit → cost xs v = none)
    (v c : Nat) (h : need ≤ v) (b : v ≤ credit) : ¬ Reach xs v c := by
  intro can
  obtain ⟨_, _, eq⟩ := lower_bound can
  rw [empty v h b] at eq
  contradiction

/-- If a minimum-cardinality cover overshoots by a whole item, that
    item could be removed. The scan can stop at need+width-1. -/
theorem shrink (h : Reach xs q (k+1)) (sizes : ∀ n ∈ xs, n ≤ width) :
    ∃ v, Reach xs v k ∧ v ≤ q ∧ q ≤ v+width := by
  generalize hc : k+1 = m at h
  induction h generalizing k with
  | empty => omega
  | @skip xs q k n _ ih =>
    obtain ⟨v, reach, le, bound⟩ := ih (fun a ha => sizes a (by simp [ha])) hc
    exact ⟨v, .skip reach, le, bound⟩
  | @take xs q k n h =>
    have small := sizes n (by simp)
    have := Nat.succ.inj hc
    subst_vars
    exact ⟨q, .skip h, by omega, by omega⟩

/-- Scan a closed interval in ascending order. Keep the old answer on
    a tie, so the tie-break never needs an extra pass. -/
def scan (xs : List Nat) (lo : Nat) : Nat → Option (Nat × Nat)
  | 0 => (cost xs lo).map (lo, ·)
  | n+1 =>
    let q := lo + (n+1)
    match scan xs lo n, cost xs q with
    | best, none => best
    | none, some k => some (q,k)
    | some (v,c), some k => if k < c then some (q,k) else some (v,c)

def Checked (xs : List Nat) (lo hi : Nat) : Option (Nat × Nat) → Prop
  | none => ∀ v, lo ≤ v → v ≤ hi → cost xs v = none
  | some (q,k) => Winner xs lo hi q k

theorem scan_correct (xs : List Nat) (lo n : Nat) :
    Checked xs lo (lo+n) (scan xs lo n) := by
  induction n with
  | zero =>
    simp only [scan]
    cases h : cost xs lo with
    | none =>
      intro v lower upper
      rwa [show v = lo by omega]
    | some k =>
      refine ⟨by omega, by omega, h, ?_⟩
      intro v c lower upper hv
      rw [show v = lo by omega, h] at hv
      simp only [Option.some.injEq] at hv
      omega
  | succ n ih =>
    simp only [scan]
    cases h : scan xs lo n with
    | none =>
      rw [h] at ih
      simp only [Checked] at ih
      cases hn : cost xs (lo+(n+1)) with
      | none =>
        intro v lower upper
        by_cases a : v ≤ lo+n
        · exact ih v lower a
        rwa [show v = lo+(n+1) by omega]
      | some k =>
        refine ⟨by omega, by omega, hn, ?_⟩
        intro v c lower upper hv
        by_cases a : v ≤ lo+n
        · rw [ih v lower a] at hv; contradiction
        rw [show v = lo+(n+1) by omega, hn] at hv
        simp only [Option.some.injEq] at hv
        omega
    | some p =>
      obtain ⟨q,k⟩ := p
      rw [h] at ih
      obtain ⟨low, high, eq, best⟩ := ih
      cases hn : cost xs (lo+(n+1)) with
      | none =>
        refine ⟨low, by omega, eq, ?_⟩
        intro v c lower upper hv
        by_cases a : v ≤ lo+n
        · exact best v c lower a hv
        rw [show v = lo+(n+1) by omega, hn] at hv
        contradiction
      | some j =>
        simp only
        split
        · refine ⟨by omega, by omega, hn, ?_⟩
          intro v c lower upper hv
          by_cases a : v ≤ lo+n
          · have := best v c lower a hv
            omega
          rw [show v = lo+(n+1) by omega, hn] at hv
          simp only [Option.some.injEq] at hv
          omega
        · refine ⟨low, by omega, eq, ?_⟩
          intro v c lower upper hv
          by_cases a : v ≤ lo+n
          · exact best v c lower a hv
          rw [show v = lo+(n+1) by omega, hn] at hv
          simp only [Option.some.injEq] at hv
          omega

theorem optimum (xs : List Nat) (need room q k : Nat)
    (result : scan xs need room = some (q,k)) :
    Reach xs q k ∧ need ≤ q ∧ q ≤ need+room ∧
    ∀ v c, need ≤ v → v ≤ need+room → Reach xs v c →
      k < c ∨ (k = c ∧ q ≤ v) := by
  have h := scan_correct xs need room
  rw [result] at h
  simp only [Checked] at h
  exact ⟨(optimal h).1, h.enough, h.fits, (optimal h).2⟩

/-- If the chosen volume overshot by a whole mapping we could remove
    one transaction while meeting the target. -/
theorem excess (result : scan xs need room = some (q,k))
    (positive : 0 < need) (sizes : ∀ n ∈ xs, n ≤ width) : q < need + width := by
  obtain ⟨reach, _, fits, best⟩ := optimum _ _ _ _ _ result
  cases k with
  | zero =>
    have zero : ∀ {ys v}, Reach ys v 0 → v = 0 := by
      intro ys v h
      generalize hz : 0 = m at h
      induction h with
      | empty => rfl
      | skip _ ih => exact ih hz
      | take => omega
    have := zero reach
    omega
  | succ i =>
    obtain ⟨v, can, le, bound⟩ := shrink reach sizes
    apply Nat.lt_of_not_ge
    intro h
    have := best v i (by omega) (by omega) can
    omega

/-- Fixed overhead per transaction and linear cost per granule, in
    common integer units. Every feasible plan must pay for at least
    k transactions and at least need granules. -/
def work (fixed rate q k : Nat) := k * fixed + q * rate

theorem work_bounds (result : scan xs need room = some (q,k))
    (fixed rate : Nat) (can : Reach xs v c) (lo : need ≤ v) (hi : v ≤ need+room) :
    work fixed rate need k ≤ work fixed rate v c ∧
    work fixed rate q k ≤ work fixed rate v c + (q-need)*rate := by
  obtain ⟨_, ok, _, best⟩ := optimum _ _ _ _ _ result
  have hk := best _ _ lo hi can
  have lower := Nat.add_le_add (Nat.mul_le_mul_right fixed (show k ≤ c by omega))
    (Nat.mul_le_mul_right rate lo)
  unfold work
  rw [Nat.sub_mul]
  have := Nat.mul_le_mul_right rate ok
  omega

/-- If one extra transaction costs at least as much as the excess
    volume, the chosen cover also minimizes serial work. -/
theorem least_work (result : scan xs need room = some (q,k))
    (priced : (q-need)*rate ≤ fixed) (can : Reach xs v c)
    (lo : need ≤ v) (hi : v ≤ need+room) :
    work fixed rate q k ≤ work fixed rate v c := by
  obtain ⟨_, _, _, best⟩ := optimum _ _ _ _ _ result
  unfold work
  rcases best _ _ lo hi can with fewer | ⟨rfl, le⟩
  · have hk := Nat.mul_le_mul_right fixed (show k+1 ≤ c by omega)
    rw [Nat.succ_mul] at hk
    rw [Nat.sub_mul] at priced
    have := Nat.mul_le_mul_right rate lo
    omega
  · exact Nat.add_le_add_left (Nat.mul_le_mul_right rate le) _

end VRAMShift.Cover
