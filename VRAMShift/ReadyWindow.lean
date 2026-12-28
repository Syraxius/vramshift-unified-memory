import Std

/-!
A credit lets a producer submit one operation to a single ordered resource.
The first `1 + spare` operations can be submitted immediately. After that,
each credit returns `refill` ticks after the corresponding completion.
The resource serves one operation at a time in `cost` ticks. Replacement
submissions may overlap one another. Demand is continuous.

This is an ideal model of one queue, not an assertion that a GPU is one
server, that kernels have constant duration or that a CUDA event measures
a hardware ready queue. All times are in the same units.
-/
namespace VRAMShift.ReadyWindow

/-- For one population of submissions, count cumulative transitions.
    An operation waiting on a dependency has not yet become eligible.
    This is a specification. CUDA stream queries do not expose these counts. -/
structure Activity where
  issued : Nat
  eligible : Nat
  started : Nat
  completed : Nat
  observed : Nat
  order : observed ≤ completed ∧ completed ≤ started ∧ started ≤ eligible ∧ eligible ≤ issued

def Activity.ready (s : Activity) := s.eligible - s.started
def Activity.pending (s : Activity) := s.issued - s.observed

theorem pending_parts (s : Activity) :
    s.pending = (s.issued - s.eligible) + s.ready +
      (s.started - s.completed) + (s.completed - s.observed) := by
  have := s.order
  unfold Activity.pending Activity.ready
  omega

theorem ready_upper_bound (s : Activity) : s.ready ≤ s.pending := by
  rw [pending_parts]
  omega

/-- Even with exact completions and the same running count, the number
    eligible to start can be anywhere between zero and the remaining work. -/
theorem indistinguishable (n : Nat) :
    ∀ r ≤ n, ∃ s : Activity, s.pending = n + 1 ∧ s.started - s.completed = 1 ∧
      s.observed = s.completed ∧ s.ready = r := by
  intro r hr
  exact ⟨⟨n + 1, r + 1, 1, 0, 0, by omega⟩, rfl, rfl, rfl, by simp [Activity.ready]⟩

/-- Probe only a lower-priority stream with enough local submissions.
    A current interactive request takes the ordinary priority path.
    Copy ownership is handled separately. -/
def probe (lower active copying enough : Bool) : Bool :=
  lower && !active && !copying && enough

theorem probe_iff (l a c e : Bool) :
    probe l a c e = true ↔ l = true ∧ a = false ∧ c = false ∧ e = true := by
  simp [probe, and_assoc]

/-- Debt is in 125ths of a microsecond. These are requests to the host
    timer. Scheduling jitter can make actual elapsed time longer.
    Quiet probes can only spend the first 12 ms of a full balance. -/
structure Charge where
  elapsed : Nat
  request : Nat
  quiet : Bool

def capacity := 446464 * 125
def quietCap := 12000 * 125

def remaining (debt : Nat) (c : Charge) := debt - 109 * c.elapsed

def payment (debt : Nat) (c : Charge) :=
  min c.request (((if c.quiet then quietCap else capacity) - remaining debt c) / 125)

def nextDebt (debt : Nat) (c : Charge) := remaining debt c + 125 * payment debt c

theorem bounded_debt {d : Nat} (h : d ≤ capacity) (c : Charge) :
    nextDebt d c ≤ capacity ∧ payment d c ≤ c.request ∧
    d + 125 * payment d c ≤ nextDebt d c + 109 * c.elapsed := by
  unfold nextDebt payment remaining
  unfold capacity quietCap at *
  split <;> omega

/-- A quiet probe can never eat into an interactive reserve. If debt is
    already above the quiet cap, the only possible change is repayment. -/
theorem reserve (d : Nat) (c : Charge) (q : c.quiet = true) :
    nextDebt d c ≤ max (remaining d c) quietCap ∧
    (quietCap ≤ remaining d c → payment d c = 0) := by
  unfold nextDebt payment
  simp only [q, ite_true]
  omega

def bill (d : Nat) : List Charge → Nat
  | [] => 0
  | c :: cs => payment d c + bill (nextDebt d c) cs

/-- No window reset. Every finite sequence has the same burst allowance
    and a sustained ceiling of 109/125, even with interleaved requests. -/
theorem sustained (cs : List Charge) (d : Nat) (hd : d ≤ capacity) :
    d + 125 * bill d cs ≤ capacity + 109 * (cs.map Charge.elapsed).sum := by
  induction cs generalizing d with
  | nil => simpa [bill]
  | cons c cs ih =>
    obtain ⟨h, _, bound⟩ := bounded_debt hd c
    have rest := ih (nextDebt d c) h
    simp only [bill, List.map_cons, List.sum_cons]
    omega

/-- A probe charges before each sleep. Elapsed time and the sum already
    charged both limit the next slice, even if the timer returns early. -/
def probeSlice (debt dt charged elapsed : Nat) : Nat :=
  payment debt ⟨dt, min 170 (2800 - max charged elapsed), true⟩

theorem probe_slice_bounds (debt dt charged elapsed : Nat) (h : charged ≤ 2800) :
    let amount := probeSlice debt dt charged elapsed
    charged + amount ≤ 2800 ∧ amount ≤ 170 ∧ (2800 ≤ elapsed → amount = 0) ∧
      (0 < amount → 2800 - (charged + amount) < 2800 - charged) := by
  simp only [probeSlice, payment]
  omega

/-- Count only observed completions. A lagging observation can waste a
    credit but cannot put extra work into the queue. The caller must never
    count an event from another stream or a previous reuse of its slot. -/
def target (jobs observed window : Nat) := min jobs (observed + window)

theorem safe_refill {jobs observed completed window : Nat} (sound : observed ≤ completed) :
    target jobs observed window ≤ jobs ∧
    target jobs observed window - completed ≤ window ∧
    target jobs (observed + 1) window ≤ target jobs observed window + 1 := by
  unfold target
  omega

/-- A priority notification stops new background submissions only. Even
    perfect notification cannot recall already admitted work. -/
def grant (ready memory urgent : Bool) (jobs observed window issued : Nat) :=
  ready && memory && !urgent && decide (issued < target jobs observed window)

theorem grant_iff (ready memory urgent : Bool) (jobs observed window issued : Nat) :
    grant ready memory urgent jobs observed window issued = true ↔
      ready = true ∧ memory = true ∧ urgent = false ∧
      issued < jobs ∧ issued < observed + window := by
  simp [grant, target, Nat.lt_min, and_assoc]

-- Incorrectly counting a completion twice breaks the bound.
example : target 64 2 2 - 1 > 2 := by decide

/-- finish 0 is the start. finish i is the time of the i-th completion.
    Credit i can next fund operation i + spare + 1. -/
structure Schedule (cost refill spare : Nat) (finish : Nat → Nat) : Prop where
  origin : finish 0 = 0
  serial : ∀ i, finish i + cost ≤ finish (i + 1)
  credit : ∀ i, finish (i + 1) + refill + cost ≤ finish (i + 1 + spare + 1)

/-- Without any gaps, k operations take k times the service time. -/
def busy (cost k : Nat) := k * cost

theorem lower_bound {cost refill spare : Nat} {finish : Nat → Nat}
    (s : Schedule cost refill spare finish) (k : Nat) :
    busy cost k ≤ finish k := by
  induction k with
  | zero => simp [busy, s.origin]
  | succ i ih =>
    have step := s.serial i
    unfold busy at *
    rw [Nat.succ_mul]
    omega

/-- A gap-free schedule is attainable exactly when the spare work covers
    the time to recycle a credit. -/
theorem saturation_iff (cost refill spare : Nat) :
    Schedule cost refill spare (busy cost) ↔ refill ≤ spare * cost := by
  constructor
  · intro h
    have first := h.credit 0
    simp only [busy, Nat.add_mul, Nat.zero_mul, Nat.one_mul] at first
    omega
  · intro h
    constructor
    · simp [busy]
    · intro i
      simp [busy, Nat.add_mul]
    · intro i
      simp only [busy, Nat.add_mul, Nat.one_mul]
      omega

/-- Number waiting in addition to the one being served. -/
def queued (cost refill : Nat) := (refill + cost - 1) / cost

theorem minimal_iff {cost : Nat} (pos : 0 < cost) (refill spare : Nat) :
    Schedule cost refill spare (busy cost) ↔ queued cost refill ≤ spare := by
  rw [saturation_iff]
  unfold queued
  conv => rhs; rw [← Nat.lt_succ_iff, Nat.div_lt_iff_lt_mul pos, Nat.succ_mul]
  omega

theorem one_waiting_iff (cost refill : Nat) :
    Schedule cost refill 1 (busy cost) ↔ refill ≤ cost := by
  simp [saturation_iff]

/-- If higher priority work is served immediately after all previously
    submitted work, its queueing delay is at most the sum of the residual
    service times. Include the operation currently running. -/
theorem outstanding_bound (residual : List Nat) {cap spare : Nat}
    (room : residual.length ≤ spare + 1)
    (bounded : ∀ t ∈ residual, t ≤ cap) :
    residual.sum ≤ (spare + 1) * cap := by
  suffices h : residual.sum ≤ residual.length * cap from
    Nat.le_trans h (Nat.mul_le_mul_right cap room)
  clear room
  induction residual with
  | nil => simp
  | cons t rest ih =>
    have first := bounded t (by simp)
    have tail := ih (fun x hx => bounded x (by simp [hx]))
    simp only [List.sum_cons, List.length_cons, Nat.succ_mul]
    omega

/-- At the minimum window we minimize the worst-case charge for work ahead.
    If this fails, no fixed window meets both this charge budget and the
    ideal schedule. The charge is conservative when work can overlap. -/
theorem feasible_iff {cost : Nat} (pos : 0 < cost) (refill cap budget : Nat) :
    (∃ spare, Schedule cost refill spare (busy cost) ∧ (spare+1)*cap ≤ budget) ↔
    (queued cost refill + 1) * cap ≤ budget := by
  constructor
  · rintro ⟨spare, h, fits⟩
    have min := (minimal_iff pos refill spare).mp h
    exact Nat.le_trans (Nat.mul_le_mul_right cap (Nat.succ_le_succ min)) fits
  · intro h
    exact ⟨_, (minimal_iff pos refill _).mpr (Nat.le_refl _), h⟩

-- One spare is sufficient, insufficient, or unnecessary respectively.
example : queued 40 15 = 1 := by decide
example : ¬ Schedule 10 21 1 (busy 10) := by rw [saturation_iff]; decide
example : queued 40 0 = 0 := by decide
example : ¬ (∃ spare, Schedule 10 21 spare (busy 10) ∧ (spare+1)*10 ≤ 30) := by
  rw [feasible_iff (by decide : 0 < 10)]
  decide

/-! When should we actually fill an available credit?

Express useful work in ticks of solo service. In a fixed interval, two
strategies can retire different amounts of each kind of work. Price the
remaining work at its solo cost, plus a separate cost for switching.
This assumes additive tails. A workload with changing service rates or
continued overlap needs new bounds. A CUDA launch count is not a rate.
-/
structure Progress where
  elapsed : Nat
  interactive : Nat
  background : Nat
  transition : Nat

def Progress.valid (p : Progress) (i b : Nat) : Prop :=
  p.interactive ≤ i ∧ p.background ≤ b

def Progress.finish (p : Progress) (i b : Nat) :=
  p.elapsed + (i - p.interactive) + (b - p.background) + p.transition

/-- Compare a protected interval with a mixed one. This remains valid
    when an earlier answer costs some progress on the background job. -/
theorem payback_iff {p m : Progress} {i b : Nat}
    (hp : p.valid i b) (hm : m.valid i b) :
    p.finish i b < m.finish i b ↔
    p.elapsed + p.transition + m.interactive + m.background <
    m.elapsed + m.transition + p.interactive + p.background := by
  unfold Progress.valid at hp hm
  unfold Progress.finish
  omega

/-- For equal intervals and a fully busy protected foreground, switch
    only if mixed service loses more work than the switch costs. -/
theorem exclusive_iff {m : Progress} {i b fee : Nat}
    (hm : m.valid i b) (room : m.elapsed ≤ i) (free : m.transition = 0) :
    (Progress.mk m.elapsed m.elapsed 0 fee).finish i b < m.finish i b ↔
    m.interactive + m.background + fee < m.elapsed := by
  rw [payback_iff (p := ⟨m.elapsed, m.elapsed, 0, fee⟩) ⟨room, Nat.zero_le _⟩ hm]
  dsimp
  omega

-- The same two operations can favor opposite decisions. At equality
-- exclusive execution can change the response but cannot beat total time.
example : (Progress.mk 100 100 0 5).finish 120 150 <
    (Progress.mk 100 40 45 0).finish 120 150 := by decide
example : (Progress.mk 100 100 0 5).finish 120 150 >
    (Progress.mk 100 70 60 0).finish 120 150 := by decide

end VRAMShift.ReadyWindow
