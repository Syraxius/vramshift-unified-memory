import Std

/- A placement hint changes no ownership. The driver decides which pages
   are resident. These obligations concern the evidence and request bounds
   for a single managed allocation between creation and retirement. -/
namespace VRAMShift.Recall

structure Coverage where
  cursor : Nat
  covered : Nat
deriving DecidableEq

def valid (s : Coverage) (span : Nat) : Prop :=
  s.covered ≤ s.cursor ∧ s.cursor ≤ span

/-- Credit only a suffix past the furthest previously witnessed end.
    Out-of-order transfers may be missed. A gap earns no credit. -/
def note (s : Coverage) (span offset bytes : Nat) : Coverage :=
  if bytes = 0 ∨ span ≤ offset ∨ span - offset < bytes ∨
     s.cursor < s.covered ∨ span < s.cursor ∨ offset + bytes ≤ s.cursor then s
  else ⟨offset + bytes, s.covered + (offset + bytes - max offset s.cursor)⟩

theorem preserves {s : Coverage} {span : Nat} (h : valid s span) (o n : Nat) :
    valid (note s span o n) span ∧ s.covered ≤ (note s span o n).covered ∧
    (note s span o n).covered ≤ s.covered + n := by
  unfold valid at *
  unfold note
  split
  · omega
  · simp only
    omega

theorem no_replay (s : Coverage) (span o n : Nat) :
    note (note s span o n) span o n = note s span o n := by
  unfold note
  split
  · simp
  · simp

theorem credit_is_fresh (s : Coverage) (span o n : Nat)
    (h : s.covered < (note s span o n).covered) :
    s.cursor ≤ (note s span o n).cursor - ((note s span o n).covered - s.covered) ∧
    o ≤ (note s span o n).cursor - ((note s span o n).covered - s.covered) ∧
    (note s span o n).cursor = o + n ∧ o + n ≤ span := by
  unfold note at *
  split at h <;> rename_i a
  · omega
  · simp only [ite_eq_right a] at *
    simp only [Nat.add_sub_cancel_left]
    have end_le : o + n ≤ span := by omega
    have reaches : max o s.cursor ≤ o + n := Nat.max_le.mpr ⟨by omega, by omega⟩
    rw [Nat.sub_sub_self reaches]
    exact ⟨Nat.le_max_right _ _, Nat.le_max_left _ _, trivial, end_le⟩

/-- Extend the guarantee over every observation in one allocation's lifetime. -/
def observe (s : Coverage) (span : Nat) (writes : List (Nat × Nat)) : Coverage :=
  writes.foldl (fun acc w => note acc span w.1 w.2) s

theorem lifetime {s : Coverage} {span : Nat} (h : valid s span)
    (writes : List (Nat × Nat)) :
    valid (observe s span writes) span ∧ s.cursor ≤ (observe s span writes).cursor ∧
    s.covered ≤ (observe s span writes).covered := by
  induction writes generalizing s with
  | nil => exact ⟨h, Nat.le_refl _, Nat.le_refl _⟩
  | cons w rest ih =>
    have h₁ := preserves h w.1 w.2
    obtain ⟨hv, hc, he⟩ := ih h₁.1
    have progress : s.cursor ≤ (note s span w.1 w.2).cursor := by
      unfold note
      split <;> first | exact Nat.le_refl _ | simp only <;> omega
    exact ⟨hv, Nat.le_trans progress hc, Nat.le_trans h₁.2.1 he⟩

/-- Intervening transfers cannot make a previous write earn new credit. -/
theorem delayed_replay {s : Coverage} {span : Nat} (h : valid s span)
    (o n : Nat) (writes : List (Nat × Nat)) :
    let later := observe (note s span o n) span writes
    note later span o n = later := by
  have mono := (lifetime (preserves h o n).1 writes).2.1
  let later : Coverage := observe (note s span o n) span writes
  change note later span o n = later
  have covered : n = 0 ∨ span ≤ o ∨ span - o < n ∨ o + n ≤ later.cursor := by
    change (note s span o n).cursor ≤ later.cursor at mono
    unfold valid at h
    unfold note at mono
    split at mono <;> (try simp only at mono) <;> omega
  unfold note
  split <;> first | rfl | omega

def dense (span covered capacity : Nat) : Bool :=
  decide (256 * 2^20 ≤ span ∧ span ≤ 4 * 2^30 ∧ span ≤ capacity / 2 ∧
    covered ≤ span ∧ span - span / 2 ≤ covered)

theorem bounded {span covered capacity : Nat} (h : dense span covered capacity = true) :
    0 < span ∧ span ≤ 4 * 2^30 ∧ 2 * span ≤ capacity ∧ span ≤ 2 * covered := by
  simp only [dense, decide_eq_true_eq] at h
  omega

def due (prior now : Nat) : Bool := decide (0 < prior ∧ prior + 750000 ≤ now)

theorem spaced {prior now : Nat} (h : due prior now = true) :
    0 < prior ∧ 750000 ≤ now - prior := by
  simp only [due, decide_eq_true_eq] at h
  omega

end VRAMShift.Recall
