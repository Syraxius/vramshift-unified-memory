import VRAMShift.Execution

/- Two live readers with different peaks. File-lock exclusion, a drained
   sample and driver accounting are hypotheses, not conclusions. -/
namespace VRAMShift.PairBudget
open Automatic

def eligible (stable nonempty fits clear : Bool) : Bool :=
  stable && nonempty && fits && clear

def limit (total : Nat) := total - pairMargin
def credit (total peak : Nat) := min scratchCap (limit total - peak)
def bill (total peak : Nat) := peak + credit total peak

theorem funded (t p : Nat) (fit : p ≤ limit t) :
    p ≤ bill t p ∧ bill t p ≤ limit t ∧ credit t p ≤ scratchCap := by
  unfold bill credit
  omega

/-- OS intervals are half open. The prefix is [0,a) and the suffix
    is [cap-b,cap). A successful pair of locks rules out intersection. -/
def compatible (cap a b : Nat) :=
  ∀ x, x < a → cap - b ≤ x → x < cap → False

theorem interval_iff (cap a b : Nat) (positive : 0 < b) (fit : b ≤ cap) :
    compatible cap a b ↔ a + b ≤ cap := by
  constructor
  · intro h
    apply Classical.byContradiction
    intro bad
    exact h (cap-b) (by omega) (by omega) (by omega)
  · intro h x ha hb hc
    omega

/-- Opposite orientations on separate files protect the smaller limit
    even if the two observations disagree. Releasing either file before
    parking invalidates this argument. -/
theorem mirrored {ta tb a b : Nat}
    (pa : 0 < a) (pb : 0 < b) (fa : a ≤ limit ta) (fb : b ≤ limit tb)
    (left : compatible (limit tb) a b) (right : compatible (limit ta) b a) :
    a + b + pairMargin ≤ min ta tb := by
  have l := (interval_iff _ _ _ pb fb).mp left
  have r := (interval_iff _ _ _ pa fa).mp right
  unfold limit at *
  omega

/-- This is an exact packing test for the two specified bills. It does
    not assume equal shares or predict future device usage. -/
theorem complete {ta tb a b : Nat}
    (fits : a+b+pairMargin ≤ min ta tb) :
    compatible (limit tb) a b ∧ compatible (limit ta) b a := by
  unfold compatible limit
  constructor <;> intro x hx hy hz <;> omega

theorem with_allocations {ta tb pa pb ca cb ra rb sa sb : Nat}
    (caBound : ca ≤ credit ta pa) (cbBound : cb ≤ credit tb pb)
    (a : ScratchHistory ca ra sa) (b : ScratchHistory cb rb sb)
    (packed : pa + ca + (pb + cb) + pairMargin ≤ min ta tb) :
    pa + sa + ra + pb + sb + rb + pairMargin ≤ min ta tb := by
  unfold credit at *
  have := cumulative_bound (by omega) a
  have := cumulative_bound (by omega) b
  omega

/-- Compose admission with the active-process ledgers. The device part
    may move between backing types, but must stay within the observed
    peak plus successful debits. Neither unused credit nor the reserve
    is available to the peer. -/
theorem simultaneous {ta tb pa pb ca cb ra rb sa sb : Nat}
    {x y : Execution.Ledger} (xp : 0 < pa) (yp : 0 < pb)
    (xf : pa ≤ limit ta) (yf : pb ≤ limit tb)
    (cx : ca ≤ credit ta pa) (cy : cb ≤ credit tb pb)
    (left : compatible (limit tb) (pa+ca) (pb+cb))
    (right : compatible (limit ta) (pb+cb) (pa+ca))
    (a : ScratchHistory ca ra sa) (b : ScratchHistory cb rb sb)
    (ax : Execution.device x ≤ pa + sa) (by' : Execution.device y ≤ pb + sb) :
    Execution.device x + Execution.device y + ra + rb + pairMargin ≤ min ta tb := by
  have xBound := (funded ta pa xf).2.1
  have yBound := (funded tb pb yf).2.1
  unfold bill at xBound yBound
  have packed := mirrored (by omega) (by omega) (by omega) (by omega) left right
  have := with_allocations cx cy a b packed
  omega

/-- Suppress one speculative retry on a conflict, then two, then four.
    Only successful exclusive grants consume this counter. -/
def penalty (misses : Nat) := if misses = 0 then 1 else if misses = 1 then 2 else 4
theorem bounded (misses : Nat) : 1 ≤ penalty misses ∧ penalty misses ≤ 4 := by
  unfold penalty
  split
  · omega
  · split <;> omega

/-- A failed acquisition cannot consume a deferral. Saturation at
    two prior misses has the same semantics as an unbounded counter. -/
theorem saturated (n : Nat) : penalty (min n 2) = penalty n := by
  unfold penalty
  by_cases zero : n = 0
  · simp [zero]
  by_cases one : n = 1
  · simp [one]
  have h : min n 2 = 2 := by omega
  simp [h, zero, one]

def remaining (misses grants : Nat) := penalty misses - grants
theorem resume (misses grants : Nat) :
    remaining misses grants = 0 ↔ penalty misses ≤ grants := by
  unfold remaining
  omega

theorem eligible_iff (stable nonempty fits clear : Bool) :
    eligible stable nonempty fits clear = true ↔
    stable = true ∧ nonempty = true ∧ fits = true ∧ clear = true := by
  simp [eligible, and_assoc]

/-- An optional pool route for a *previously admitted* allocation.
    This bounds the requested payload against a current pool sample.
    It does not turn the sample into device-wide capacity or a lease. -/
def poolLimit := pairMargin / 2
def poolRequest := poolLimit / 4
def poolFits (used request : Nat) : Prop :=
  asyncMin ≤ request ∧ request < poolRequest ∧ used ≤ poolLimit - request

theorem pool_sample (used request : Nat) (h : poolFits used request) :
    used + request ≤ poolLimit ∧ 0 < request ∧ request < poolRequest := by
  unfold poolFits at h
  have h₁ : poolRequest ≤ poolLimit := by decide
  have h₂ : 0 < asyncMin := by decide
  omega

theorem two_pool_samples {a b x y : Nat} (left : poolFits a x) (right : poolFits b y) :
    a + x + (b + y) ≤ pairMargin := by
  have h := (pool_sample _ _ left).1
  have k := (pool_sample _ _ right).1
  unfold poolLimit at *
  omega

end VRAMShift.PairBudget
