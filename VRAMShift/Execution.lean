import VRAMShift.Cover
import VRAMShift.ReturnWindow

/- The automatic path, composed in dependency order. Driver success,
   exclusive file locks, and observed capacity are external evidence.
   No probability distribution or timing guarantee is assumed. -/
namespace VRAMShift.Execution
open Automatic

/-- Live logical bytes are charged once, including a host-backed suffix. -/
structure Ledger where
  logical : Nat
  host : Nat
  deriving DecidableEq

def device (s : Ledger) := s.logical - s.host

def valid (s : Ledger) (cap : Nat) := s.host ≤ s.logical ∧ device s ≤ cap

def credit (cap host ram commit : Nat) := min (cap/2-host) (min ram commit/4)

theorem credit_bounds (cap host ram commit n : Nat) (ok : n ≤ credit cap host ram commit)
    (positive : 0 < n) : host+n ≤ cap/2 ∧ 4*n ≤ ram ∧ 4*n ≤ commit := by
  unfold credit at ok
  omega

theorem spill (s : Ledger) (cap n : Nat) (ok : valid s cap) (fits : n ≤ device s) :
    valid {s with host := s.host+n} cap ∧ device {s with host := s.host+n} + n = device s := by
  simp only [valid, device] at *
  omega

theorem promote (s : Ledger) (cap n free floor : Nat) (ok : valid s cap)
    (has : n ≤ s.host) (room : n ≤ cap-device s) (fresh : n+floor ≤ free) :
    valid {s with host := s.host-n} cap ∧ device {s with host := s.host-n} = device s+n ∧
    floor ≤ free-n := by
  simp only [valid, device] at *
  omega

/-- A hold is a real reservation. Partial joins never create credit. -/
def fund (growth recheck shared paid : Bool) : Bool :=
  (growth && !paid) || (recheck && shared)

theorem unbounded_growth (s r : Bool) : fund true r s false = true := by
  simp [fund]

theorem no_shared_debit_for_recheck (p : Bool) : fund false true true p = true := by
  simp [fund]

/-- Backing can change only when both capacity and ownership permit it. -/
def moveOK (privateSpan sameContext independent available : Bool) :=
  privateSpan && sameContext && independent && available

theorem movable (a b c d : Bool) (ok : moveOK a b c d = true) :
    a = true ∧ b = true ∧ c = true ∧ d = true := by
  simpa [moveOK, and_assoc] using ok

/-- Plan one stage. Values are disjoint bits, consumed in this order
    across platforms. Unsupported stages are absent from the input. -/
def next (low shared cached movable : Bool) : Nat :=
  if !low then 0 else if shared then 1 else if cached then 2 else if movable then 4 else 0

def stages (s c m : Bool) := s.toNat + 2*c.toNat + 4*m.toNat

theorem affordable (low s c m : Bool) :
    next low s c m ≤ stages s c m ∧
    (next low s c m = 0 ↔ low = false ∨ stages s c m = 0) := by
  cases low <;> cases s <;> cases c <;> cases m <;> decide

/-- Unknown readings and sufficient free capacity are zero-action paths. -/
theorem healthy (s c m : Bool) : next false s c m = 0 := rfl

def planTable := (List.range 16).map fun i =>
  next (i.testBit 0) (i.testBit 1) (i.testBit 2) (i.testBit 3)

theorem plan_encoding (l s c m : Bool) :
    planTable[l.toNat + 2 * stages s c m]? = some (next l s c m) := by
  cases l <;> cases s <;> cases c <;> cases m <;> rfl

/-- The adapter clears one bit before an action. This quantity decreases
    even when a sample is identical or drops. -/
theorem consume (s c m : Bool) (work : next true s c m ≠ 0) :
    ∃ a b d, stages a b d = stages s c m - next true s c m ∧
      a.toNat+b.toNat+d.toNat+1 = s.toNat+c.toNat+m.toNat := by
  cases s <;> cases c <;> cases m <;> first | contradiction | decide

/-- A sequence of physical moves consumes bytes, even when the driver
    lags. Every fresh reading replaces the old one, including errors. -/
inductive Budget : Nat → Nat → Nat → Prop where
  | start (b : Nat) : Budget b b 0
  | move : Budget b left moved → 0 < n → n ≤ left → Budget b (left-n) (moved+n)

theorem bounded {b left moved : Nat} (h : Budget b left moved) :
    left + moved = b ∧ moved ≤ b := by
  induction h <;> omega

/-- The physical outcome, plus the actual observed driver reading.
    A nominal transfer does not imply any particular amount of free VRAM. -/
theorem admitted_cover (xs : List Nat) (free target loss room q k observed : Nat)
    (result : Cover.scan xs (target+loss-free) room = some (q,k))
    (measured : free+q ≤ observed+loss) :
    target ≤ observed ∧ Cover.Reach xs q k ∧
    ∀ v c, target+loss ≤ free+v → v ≤ target+loss-free+room →
      Cover.Reach xs v c → k < c ∨ (k = c ∧ q ≤ v) := by
  obtain ⟨reach, enough, _, best⟩ := Cover.optimum _ _ _ _ _ result
  exact ⟨by omega, reach, fun v c fit lim can => best v c (by omega) lim can⟩

/-- Transition authority is based on evidence from this grant. Never
    change owner and open the application in the same transition. -/
def authority (owner parked restored uncertain : Bool) : Nat :=
  if uncertain || (parked && restored) then 0
  else if releaseOK owner parked then 1 else if openOK owner restored then 2 else 0

theorem release (o p r u : Bool) :
    authority o p r u = 1 ↔ o = true ∧ p = true ∧ r = false ∧ u = false := by
  cases o <;> cases p <;> cases r <;> cases u <;> decide

theorem admit (o p r u : Bool) :
    authority o p r u = 2 ↔ o = true ∧ p = false ∧ r = true ∧ u = false := by
  cases o <;> cases p <;> cases r <;> cases u <;> decide

def authorityTable := (List.range 16).map fun i =>
  authority (i.testBit 0) (i.testBit 1) (i.testBit 2) (i.testBit 3)

theorem authority_encoding (o p r u : Bool) :
    authorityTable[o.toNat+2*p.toNat+4*r.toNat+8*u.toNat]? =
      some (authority o p r u) := by
  cases o <;> cases p <;> cases r <;> cases u <;> rfl

/-- A real waiter has priority over all speculative probes. -/
def switchDue (regular speculative due draining : Bool) :=
  if regular then due || draining else speculative

theorem deadline (fast idle probe draining : Bool) (base restore age : Nat)
    (elapsed : base + base/2 ≤ age) :
    switchDue true probe
      (demandDue true false (decide (ReturnWindow.turnMs fast base restore ≤ age)) idle)
      draining = true := by
  rw [queue_keeps_deadline, ReturnWindow.deadline _ _ _ _ _ elapsed]
  simp [switchDue]

/-- Compose memory accounting with concurrent admission. Count host
    mappings exactly once. Scratch debits must fit measured allowances. -/
theorem joint (t r : Nat) (a b : Ledger) (h₁ : valid a t) (h₂ : valid b t)
    (hr : r ≤ t) (ha : room (t-r) (device a)) (hb : room (t-r) (device b))
    (ia : s₁ ≤ allowance (t-r) (device a)) (ib : s₂ ≤ allowance (t-r) (device b))
    (xa : ScratchHistory s₁ l₁ x) (yb : ScratchHistory s₂ l₂ y) :
    r + (a.logical+x) + (b.logical+y) + pairMargin ≤ t + a.host + b.host := by
  have bound := concurrent_histories hr ha hb ia ib xa yb
  simp only [valid, device] at *
  omega

/- A trace of moves. Failure is represented by the absence of a
   successful transition. The gate cannot reuse a failed candidate.
   A committed move requires both real byte equality and access. -/
inductive Visible {α : Type} : Pressure.Mapping α → Pressure.Mapping α → Prop where
  | start (m) : Visible m m
  | step {orig old new copy installed undo} :
    Visible orig old →
    (installed = true → copy = old.data) →
    Pressure.move old copy installed undo = some new → Visible orig new

theorem unchanged {α : Type} {x y : Pressure.Mapping α} (h : Visible x y) :
    y.addr = x.addr ∧ y.owner = x.owner ∧ y.data = x.data := by
  induction h with
  | start => exact ⟨rfl, rfl, rfl⟩
  | step _ equal transition ih =>
    obtain ⟨a, b, c⟩ := Pressure.reopened_preserves _ _ _ _ _ equal transition
    exact ⟨a.trans ih.1, b.trans ih.2.1, c.trans ih.2.2⟩

/-- A physical free-memory sample is authoritative even if intervening
    consumers make it smaller. Cover the deficit plus bounded loss, not
    an arbitrary single-step assumption about what the driver returns. -/
theorem delayed_accounting {budget left moved initial target observed loss : Nat}
    (trace : Budget budget left moved)
    (enough : target + loss ≤ initial + budget)
    (sample : initial + moved ≤ observed + loss)
    (stop : left = 0 ∨ target ≤ observed) :
    target ≤ observed ∧ moved ≤ budget := by
  have := bounded trace
  omega

/-- Compose the knowledge at reopen. No driver success, no content claim.
    The caller may use any threshold up to the recovered target. -/
theorem safe_reply {α : Type} {x y : Pressure.Mapping α}
    {budget left moved initial target observed loss need : Nat}
    {owned parked restored uncertain : Bool}
    (openGate : authority owned parked restored uncertain = 2)
    (identity : Visible x y)
    (trace : Budget budget left moved)
    (enough : target + loss ≤ initial + budget)
    (sample : initial + moved ≤ observed + loss)
    (stop : left = 0 ∨ target ≤ observed)
    (request : need ≤ target) :
    owned = true ∧ restored = true ∧ uncertain = false ∧ y.addr = x.addr ∧
    y.owner = x.owner ∧ y.data = x.data ∧ need ≤ observed ∧ moved ≤ budget := by
  obtain ⟨own, _, ready, known⟩ := (admit _ _ _ _).mp openGate
  obtain ⟨address, owner, bytes⟩ := unchanged identity
  obtain ⟨room, work⟩ := delayed_accounting trace enough sample stop
  exact ⟨own, ready, known, address, owner, bytes, Nat.le_trans request room, work⟩

end VRAMShift.Execution
