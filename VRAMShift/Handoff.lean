import VRAMShift.Admission

/- One automatic owner, one control thread. Each receipt witnesses a
   completed adapter operation. Failed effects supply no receipt, except
   a failed restore, which consumes its epoch without opening the gate. -/
namespace VRAMShift.Handoff
open Automatic Execution

inductive Phase where
  | idle | held | retry | restored | active | drained | copied | parked | native
  deriving DecidableEq, Repr

inductive Receipt where
  | acquired | restored | pressure | opened | drained | copied | unmapped
  | released | cancelled | withdrawn
  deriving DecidableEq, Repr

inductive Action where
  | acquire | restore | admit | monitor | copy | unmap | release | stop
  deriving DecidableEq, Repr

def action : Phase → Action
  | .idle => .acquire
  | .held | .retry => .restore
  | .restored => .admit
  | .active => .monitor
  | .drained => .copy
  | .copied => .unmap
  | .parked => .release
  | .native => .stop

def advance : Phase → Receipt → Option Phase
  | .idle, .acquired => some .held
  | .held, .cancelled => some .native
  | .held, .restored | .retry, .restored => some .restored
  | .held, .pressure | .retry, .pressure => some .retry
  | .restored, .opened => some .active
  | .active, .drained => some .drained
  | .active, .withdrawn => some .native
  | .drained, .copied => some .copied
  | .copied, .unmapped => some .parked
  | .parked, .released => some .idle
  | _, _ => none

def owns (p : Phase) : Bool := p != .idle && p != .native

structure State where
  phase : Phase
  serial : Nat
  epoch : Nat
  deriving DecidableEq, Repr

def ticket (s : State) := s.epoch + (decide (action s.phase = .restore)).toNat

def step (s : State) (serial epoch : Nat) (r : Receipt) : Option State := do
  guard (serial = s.serial ∧ epoch = ticket s)
  return ⟨← advance s.phase r, s.serial + 1, epoch⟩

theorem accepted (h : step s i e r = some t) :
    i = s.serial ∧ e = ticket s ∧ advance s.phase r = some t.phase ∧
    t.serial = i+1 ∧ t.epoch = e := by
  unfold step at h
  by_cases ok : i = s.serial ∧ e = ticket s
  · cases a : advance s.phase r <;> simp [ok, a, guard] at h
    subst t
    exact ⟨ok.1, ok.2, rfl, by rw [ok.1], ok.2.symm⟩
  · simp [ok, guard, failure, Alternative.failure, Option.bind] at h

theorem never_replay (h : step s i e r = some t) (r' : Receipt) :
    step t i e r' = none := by
  have a := (accepted h).2.2.2.1
  simp [step, guard, a]

theorem only_open (p : Phase) (r : Receipt) :
    advance p r = some .active ↔ p = .restored ∧ r = .opened := by
  cases p <;> cases r <;> decide

theorem only_restore (p : Phase) (r : Receipt) :
    advance p r = some .restored ↔ (p = .held ∨ p = .retry) ∧ r = .restored := by
  cases p <;> cases r <;> decide

theorem gate_evidence (a : step s i e r = some t) (b : step t j f v = some u)
    (active : u.phase = .active) :
    r = .restored ∧ v = .opened ∧ f = e ∧ e = s.epoch + 1 ∧ owns t.phase = true := by
  obtain ⟨_, he, ha, _, het⟩ := accepted a
  obtain ⟨_, hf, hb, _⟩ := accepted b
  rw [active, only_open] at hb
  rw [hb.1, only_restore] at ha
  refine ⟨ha.2, hb.2, by simp [hf,ticket,hb.1,action,het], ?_, by rw [hb.1]; rfl⟩
  rcases ha.1 with h | h <;> simp [he, ticket, h, action]

theorem owner_change (p q : Phase) (r : Receipt)
    (h : advance p r = some q) (changed : owns p ≠ owns q) :
    (p = .idle ∧ r = .acquired) ∨ (p = .parked ∧ r = .released) ∨
    (p = .held ∧ r = .cancelled) ∨ (p = .active ∧ r = .withdrawn) := by
  cases p <;> cases r <;> simp [advance] at h <;> subst q <;> first | contradiction | simp

theorem exclusive (p : Phase) (h : owns p = true) :
    advance p .acquired = none := by
  cases p <;> first | rfl | contradiction

/-- With successful effects, no probes and a due handoff, a complete
    cycle has seven commits. Waiting for a fence has no wall-clock bound. -/
theorem cycle (i e : Nat) :
    (do
      let a ← step ⟨.idle,i,e⟩ i e .acquired
      let b ← step a (i+1) (e+1) .restored
      let c ← step b (i+2) (e+1) .opened
      let d ← step c (i+3) (e+1) .drained
      let f ← step d (i+4) (e+1) .copied
      let g ← step f (i+5) (e+1) .unmapped
      step g (i+6) (e+1) .released) = some ⟨.idle,i+7,e+1⟩ := by
  simp [step, guard, ticket, action, advance]

/-- Restoration evidence composes with the allocation transaction,
    relocation trace, serialized scratch debits and recovery budget. -/
theorem published {α : Type} {x y : Pressure.Mapping α}
    (a : step s i e r = some t) (b : step t j f v = some u) (active : u.phase = .active)
    (initial : valid l cap) (done : Admission.prepare cap l xs = some out)
    (identity : Visible x y) (limit : credit₀ ≤ scratchCap)
    (spent : ScratchHistory credit₀ unused used) (moves : Budget budget left moved) :
    f = e ∧ r = .restored ∧ (∀ z ∈ xs, Admission.backed z) ∧
    out = Admission.total l xs ∧ y.addr = x.addr ∧ y.owner = x.owner ∧
    y.data = x.data ∧ unused + used ≤ credit₀ ∧ moved ≤ budget := by
  obtain ⟨restored, _, same, _⟩ := gate_evidence a b active
  obtain ⟨all, _, entire⟩ := (Admission.exact_fit _ _ _ _ initial).mp done
  obtain ⟨addr, owner, bytes⟩ := unchanged identity
  exact ⟨same, restored, all, entire, addr, owner, bytes,
         cumulative_bound limit spent, (bounded moves).2⟩

def phases : List Phase :=
  [.idle,.held,.retry,.restored,.active,.drained,.copied,.parked,.native]
def receipts : List Receipt :=
  [.acquired,.restored,.pressure,.opened,.drained,.copied,.unmapped,.released,.cancelled,.withdrawn]
def actions : List Action := [.acquire,.restore,.admit,.monitor,.copy,.unmap,.release,.stop]
def operations := phases.map fun p => actions.idxOf (action p)
def transitions := phases.flatMap fun p => receipts.map fun r =>
  ((advance p r).map (fun q => phases.idxOf q + 1)).getD 0

theorem encoding (p : Phase) (r : Receipt) :
    operations[phases.idxOf p]? = some (actions.idxOf (action p)) ∧
    transitions[10 * phases.idxOf p + receipts.idxOf r]? =
      some (((advance p r).map (fun q => phases.idxOf q + 1)).getD 0) := by
  cases p <;> cases r <;> decide

end VRAMShift.Handoff
