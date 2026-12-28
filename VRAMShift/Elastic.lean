import VRAMShift.PairBudget
import VRAMShift.ReturnWindow

/- Windows and Linux automatic sharing. The OS owns the lifetime of both range
   locks. The worker owns the submission gate and observes device memory.
   A sample does not reserve a page against unrelated CUDA processes. -/
namespace VRAMShift.Elastic
open Automatic PairBudget

def permit (valid ledger inBudget available : Bool) :=
  valid && ledger && inBudget && available

theorem permit_iff (f i b a : Bool) :
    permit f i b a = true ↔ f = true ∧ i = true ∧ b = true ∧ a = true := by
  simp [permit, and_assoc]

def room (t first : Nat) := limit t - first

/-- Largest possible second reservation for the measured bill. A stale
    observation must still pass the mirrored lock test below. -/
theorem maximal {t first : Nat} (hp : 0 < first) (hf : 2 * first ≤ limit t) :
    first ≤ room t first ∧ first + room t first + pairMargin = t ∧
    ∀ n, first + n + pairMargin ≤ t → n ≤ room t first := by
  unfold room limit at *
  refine ⟨by omega, by omega, ?_⟩
  intro n hn
  omega

def fits (second tracked pool free n gran : Nat) : Prop :=
  0 < n ∧ 0 < gran ∧
  tracked + pool + chargedBytes n gran ≤ second ∧
  chargedBytes n gran + pairMargin ≤ free

/-- Subtractions in the implementation are guarded. A debit which passes
    the four generated checks is safe under natural-number accounting. -/
theorem permit_fits {second tracked pool free n gran : Nat}
    (ok : permit (decide (0 < n ∧ 0 < gran))
      (decide (tracked ≤ second ∧ pool ≤ second - tracked))
      (decide (chargedBytes n gran ≤ second - tracked - pool))
      (decide (pairMargin ≤ free ∧ chargedBytes n gran ≤ free - pairMargin)) = true) :
    fits second tracked pool free n gran := by
  simp [permit] at ok
  unfold fits
  omega

/-- Hold both actual grants, not just the result of the prefix probe.
    The observed payload fits both boards' reported limits and the fresh
    free-space sample leaves the reserve intact after the rounded debit. -/
theorem debit {ta tb a b tracked pool free n gran : Nat}
    (pa : 0 < a) (pb : 0 < b) (fa : a ≤ limit ta) (fb : b ≤ limit tb)
    (left : compatible (limit tb) a b) (right : compatible (limit ta) b a)
    (ok : fits b tracked pool free n gran) :
    let span := ((n + gran - 1) / gran) * gran
    n ≤ span ∧ a + tracked + pool + span + pairMargin ≤ min ta tb ∧
      span + pairMargin ≤ free := by
  have packed := mirrored pa pb fa fb left right
  obtain ⟨_, hg, h, k⟩ := ok
  have lower : n ≤ chargedBytes n gran := by unfold chargedBytes; split <;> omega
  rw [debit_rounds_up _ _ hg] at lower h k
  omega

/-- The optional retention rule rounds down, even for a tiny remainder.
    As in ReturnWindow.partition_sound, it only retains whole mappings. -/
def keep (capacity mine other : Nat) :=
  min mine (ReturnWindow.keepLimit (capacity - other))

theorem retention {capacity mine other : Nat} (h : other < capacity) :
    keep capacity mine other ≤ mine ∧
    8 * keep capacity mine other ≤ 7 * (capacity - other) ∧
    keep capacity mine other + other ≤ capacity := by
  have := ReturnWindow.keep_limit (capacity - other)
  unfold keep
  omega

/-- Non-remappable mappings remain at the end. A recall moves exactly
    the elective range into the saved prefix, keeping the protected range
    unchanged, including the case where the old prefix was empty. -/
theorem recall_partition {saved held extra : Nat} (subset : extra ≤ held) :
    saved + extra + (held - extra) = saved + held ∧
    ∀ i, saved ≤ i → i < saved + extra → i < saved + held := by
  refine ⟨by omega, ?_⟩
  intro i lo hi
  omega

theorem protected_charge {capacity mine other forced optional : Nat}
    (fit : other < capacity) (within : forced ≤ keep capacity mine other)
    (bounded : optional ≤ keep capacity mine other - forced) :
    forced + optional + other ≤ capacity ∧ forced + optional ≤ mine := by
  have := retention (mine := mine) fit
  omega

def deferPause (claim : Bool) (since now quantum : Nat) : Bool :=
  claim && decide (since ≤ now ∧ now - since < quantum)

theorem pressure_progress (a b : Bool) (sa sb now qa qb : Nat)
    (exclusive : ¬ (a = true ∧ b = true)) :
    deferPause a sa now qa = false ∨ deferPause b sb now qb = false := by
  cases a <;> cases b <;> simp_all [deferPause]

theorem pressure_deadline (a : Bool) (s t q : Nat) (late : s + q ≤ t) :
    deferPause a s t q = false := by
  have : ¬ (s ≤ t ∧ t - s < q) := by omega
  simp [deferPause, this]

def grace (restore : Nat) := min restore (ReturnWindow.startMs * ReturnWindow.gapDivisor)

theorem grace_bound (restore : Nat) :
    grace restore ≤ restore ∧
    grace restore / ReturnWindow.gapDivisor ≤ ReturnWindow.startMs := by
  unfold grace ReturnWindow.gapDivisor
  omega

theorem start_preserved (r : Bool) (age elapsed restore : Nat)
    (early : age < ReturnWindow.startMs) :
    ReturnWindow.quietAfterRestore true r age elapsed (grace restore) = false := by
  simp [ReturnWindow.quietAfterRestore, ReturnWindow.protected_start r age elapsed early]

/-- A return advertisement covers the measured heap plus scratch.
    It is a hint only. A later debit must still pass the live checks. -/
def hint (capacity peak current : Nat) :=
  let extra := scratchCap / 1048576
  if capacity ≤ ReturnWindow.maxMiB ∧ 0 < peak ∧ peak ≤ capacity / 3 ∧
      peak - peak / 2 ≤ current ∧ current ≤ peak ∧ extra < capacity - peak then
    peak + extra
  else 0

theorem hint_sound {capacity peak current : Nat} (valid : 0 < hint capacity peak current) :
    current + scratchCap / 1048576 ≤ hint capacity peak current ∧
    hint capacity peak current < capacity ∧ peak ≤ current * 2 := by
  simp only [hint] at *
  split at valid <;> rename_i h
  · rw [ite_eq_left h]
    omega
  · omega

def poolDivisor := 12
def poolScale := 4
def poolCap (capacity : Nat) := min (capacity / poolDivisor) (poolScale * poolLimit)
theorem pool_sample {capacity used n : Nat} (size : n ≤ poolCap capacity)
    (ok : used ≤ poolCap capacity - n) :
    (used + n) * poolDivisor ≤ capacity ∧ used + n ≤ poolScale * poolLimit := by
  unfold poolCap poolDivisor at *
  omega

/-- On Linux a contiguous pair of mirror extents suggests a cold seat.
    The observation is not authority. Successful locks and the current
    free-space sample are still independent hypotheses. After a debit the
    remaining credit covers only bytes not yet charged, including rounding. -/
theorem remaining_credit {ta tb a b spent left free n gran : Nat}
    (pa : 0 < a) (pb : 0 < b) (fa : a ≤ limit ta) (fb : b ≤ limit tb)
    (forward : compatible (limit tb) a b) (reverse : compatible (limit ta) b a)
    (ledger : spent + left = b) (ok : fits left 0 0 free n gran) :
    let span := ((n + gran - 1) / gran) * gran
    n ≤ span ∧ spent + span + (left - span) = b ∧ left - span < left ∧
      a + spent + span + pairMargin ≤ min ta tb ∧ span + pairMargin ≤ free := by
  obtain ⟨hn, hg, funds, live⟩ := ok
  have fitsFull : fits b spent 0 free n gran :=
    ⟨hn, hg, by omega, live⟩
  have bound := debit pa pb fa fb forward reverse fitsFull
  rw [debit_rounds_up _ _ hg] at funds
  dsimp at bound ⊢
  omega

/-- The first turn on Linux retains the platform's idle threshold. A real
    restore protects a high priority turn regardless of its previous rest.
    Short CPU gaps do not force another full checkpoint. -/
def linuxQuiet (base restore age elapsed : Nat) (rested expedited : Bool) :=
  if 0 < restore ∧ ReturnWindow.protectStart true base restore = true then
    ReturnWindow.quietAfterRestore true rested age elapsed
      (if expedited && base == quantum 2 then grace restore else restore)
  else decide (idleMs true rested ≤ elapsed)

theorem linux_first_turn (base age elapsed : Nat) (r e : Bool) :
    linuxQuiet base 0 age elapsed r e = decide (idleMs true r ≤ elapsed) := by
  simp [linuxQuiet]

theorem linux_protected {restore age elapsed : Nat} (r e : Bool)
    (saved : 0 < restore) (early : age < 280 ∨ elapsed < 150) :
    linuxQuiet (quantum 2) restore age elapsed r e = false := by
  simp [linuxQuiet, saved, ReturnWindow.protectStart, ReturnWindow.quietAfterRestore,
        ReturnWindow.quiet, ReturnWindow.startMs, idleMs]
  intro h
  have := of_decide_eq_true h
  omega

theorem linux_release {base restore age elapsed : Nat} (r e : Bool)
    (started : 280 ≤ age) (quiet : 1000 ≤ elapsed) :
    linuxQuiet base restore age elapsed r e = true := by
  unfold linuxQuiet
  split
  · simp [ReturnWindow.quietAfterRestore, ReturnWindow.quiet, ReturnWindow.startMs,
          ReturnWindow.gapCapMs, started, idleMs]
    omega
  · cases r <;> simp [idleMs, quietMs] <;> omega

end VRAMShift.Elastic
