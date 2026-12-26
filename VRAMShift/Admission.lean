import VRAMShift.Execution

/- A large private allocation is one reservation with one or more
   physical mappings. A driver success here includes both mapping and
   granting access to the device that owns this address. -/
namespace VRAMShift.Admission
open Execution

structure Extent where
  width : Nat
  host : Bool
  accessible : Bool

def advance (s : Ledger) (e : Extent) : Ledger :=
  ⟨s.logical + e.width, s.host + if e.host then e.width else 0⟩

def backed (e : Extent) : Prop := 0 < e.width ∧ e.accessible = true
instance (e : Extent) : Decidable (backed e) := by unfold backed; infer_instance

/-- One unpublished ledger for the reservation. A failed map aborts
    the whole transaction, regardless of the size of the prefix. -/
def prepare (cap : Nat) (s : Ledger) : List Extent → Option Ledger
  | [] => some s
  | e :: tail =>
    if backed e ∧ (e.host = true ∨ device s + e.width ≤ cap)
    then prepare cap (advance s e) tail else none

def width (xs : List Extent) := (xs.map Extent.width).sum
def hostBytes (xs : List Extent) :=
  (xs.map fun e => if e.host then e.width else 0).sum

def total (s : Ledger) (xs : List Extent) : Ledger :=
  ⟨s.logical + width xs, s.host + hostBytes xs⟩

theorem split (s : Ledger) (e : Extent) (xs : List Extent) :
    total s (e :: xs) = total (advance s e) xs := by
  simp [total, width, hostBytes, advance, Nat.add_assoc]

theorem monotone (s : Ledger) (xs : List Extent) :
    device s ≤ device (total s xs) := by
  have h : hostBytes xs ≤ width xs := by
    induction xs with
    | nil => simp [width,hostBytes]
    | cons x xs ih =>
      simp only [width, hostBytes, List.map_cons, List.sum_cons] at *
      split <;> omega
  simp only [device, total]
  omega

/-- A single total bound suffices for every intermediate prefix. This
    also covers interleaved device and host spans and ragged tails. -/
theorem exact_fit (cap : Nat) (xs : List Extent) (s out : Ledger) (ok : valid s cap) :
    prepare cap s xs = some out ↔
    (∀ e ∈ xs, backed e) ∧ valid (total s xs) cap ∧ out = total s xs := by
  induction xs generalizing s with
  | nil =>
    have empty : total s [] = s := by simp [total, width, hostBytes]
    simp [prepare, empty, ok]
    exact eq_comm
  | cons e xs ih =>
    have step : valid (advance s e) cap ↔ e.host = true ∨ device s + e.width ≤ cap := by
      simp only [valid, advance, device] at *
      cases e.host <;> simp <;> omega
    rw [prepare, split, List.forall_mem_cons]
    split
    next h =>
      rw [ih _ (step.mpr h.2)]
      simp only [h.1, true_and]
    next h =>
      simp only [reduceCtorEq, false_iff]
      rintro ⟨⟨ready, _⟩, room, _⟩
      apply h
      refine ⟨ready, ?_⟩
      have pre := Nat.le_trans (monotone (advance s e) xs) room.2
      simp only [device, advance, valid] at *
      cases e.host <;> simp_all <;> omega

/-- Removing all host and device extents of the same allocation undoes
    exactly its debit. This also applies to any failed partial prefix. -/
theorem rollback (s : Ledger) (xs : List Extent) :
    let staged := total s xs
    Ledger.mk (staged.logical - width xs) (staged.host - hostBytes xs) = s := by
  simp [total]

theorem committed (ok : valid s cap) (done : prepare cap s xs = some out) :
    valid out cap ∧ out.logical = s.logical + width xs ∧
    out.host = s.host + hostBytes xs ∧
    device out + hostBytes xs = device s + width xs := by
  obtain ⟨_, room, rfl⟩ := (exact_fit _ _ _ _ ok).mp done
  refine ⟨room, rfl, rfl, ?_⟩
  simp only [device, valid, total] at *
  omega

/-- Query reserve in bytes. The return window rounds device capacity
    down to whole MiB but retains the fractional tail in the reserve. -/
def reserve (bytes : Nat) : Nat :=
  let limit := ReturnWindow.limit (bytes / SmallAlloc.MiB)
  if limit = 0 then 0 else bytes - limit * SmallAlloc.MiB

def slack (target : Nat) : Nat := min (target/2) (1024 * SmallAlloc.MiB)

/-- A driver can account for a release late. When the budget is actually
    available, the measured loss fits the slack, and the caller threshold
    fits the reserve, exhausting the budget suffices. A failed fence or an
    exhausted candidate set does not imply that this premise holds. -/
theorem threshold (bytes initial observed need guard left moved : Nat)
    (low : initial < reserve bytes)
    (sized : need + guard ≤ reserve bytes)
    (trace : Budget (reserve bytes - initial + slack (reserve bytes)) left moved)
    (observedLoss : initial + moved ≤ observed + slack (reserve bytes))
    (done : left = 0 ∨ reserve bytes ≤ observed) :
    SmallAlloc.encoderAccepts observed need guard = true := by
  obtain ⟨enough, _⟩ := delayed_accounting trace (by omega) observedLoss done
  exact decide_eq_true (Nat.le_trans sized enough)

/-- Link the diagnostic's entire displayed size bucket to the CUDA byte
    count reported by the test card. No assumption about the first query
    except that it was low. -/
theorem vision (initial observed need left moved : Nat)
    (shown : need / SmallAlloc.MiB = 539)
    (low : initial < reserve 25756696576)
    (trace : Budget (reserve 25756696576 - initial + slack (reserve 25756696576)) left moved)
    (observedLoss : initial + moved ≤ observed + slack (reserve 25756696576))
    (done : left = 0 ∨ reserve 25756696576 ≤ observed) :
    SmallAlloc.encoderAccepts observed need (1536 * SmallAlloc.MiB) = true := by
  apply threshold _ _ _ _ _ _ _ low _ trace observedLoss done
  have : 2076 * SmallAlloc.MiB ≤ reserve 25756696576 := by decide
  unfold SmallAlloc.MiB at *
  omega

end VRAMShift.Admission
