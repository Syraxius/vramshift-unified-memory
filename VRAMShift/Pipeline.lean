import Std
import VRAMShift.Execution

/-!
Two independent workers alternate. Every stage uploads one input and then
computes on that input. The model has one transfer resource and one compute
resource. A resource handles one operation at a time. The two resources
can run together with unchanged durations. The workers start ready and use
one buffer each. Durations are in whole ticks, with zero dispatch cost.

This models a scheduling choice. It makes no claim about which CUDA calls
can safely be deferred, physical memory residency or actual driver timings.
-/
namespace VRAMShift.Pipeline

/-- One decision at an independent submission boundary. No output from
    this table grants an allocation, changes a mapping or opens a gate. -/
def pace (eligible fresh conflict funded : Bool) : Bool :=
  eligible && fresh && conflict && funded

theorem pace_iff (e f c b : Bool) :
    pace e f c b = true ↔ e = true ∧ f = true ∧ c = true ∧ b = true := by
  simp [pace, and_assoc]

/-- A transfer uses the single winning claim to break ties. For compute
    there is no tie breaker. Both sides cannot yield to one another. -/
def lower (mine peer : Nat) (upload : Bool) : Bool :=
  decide (1 ≤ mine ∧ mine ≤ 3 ∧ peer ≤ 3 ∧
    (mine < peer ∨ (upload = true ∧ peer = mine)))

theorem never_delay_higher {mine peer : Nat} (upload : Bool)
    (h : lower mine peer upload = true) : mine ≤ peer := by
  simp only [lower, decide_eq_true_eq] at h
  omega

theorem no_compute_cycle {a b : Nat} (h : lower a b false = true) :
    lower b a false = false := by
  simp [lower] at h ⊢
  omega

def priorityTable : List Nat := (List.range 32).map fun i =>
  (lower (i % 4) ((i / 4) % 4) (decide (16 ≤ i))).toNat

/-- Only parked, fully funded mappings can enter an early upload.
    The application is still closed until the normal verified restore. -/
def stage (parked exclusiveBudget complete safe : Bool) : Bool :=
  parked && exclusiveBudget && complete && safe

theorem stage_iff (p b c s : Bool) :
    stage p b c s = true ↔ p = true ∧ b = true ∧ c = true ∧ s = true := by
  simp [stage, and_assoc]

def charge (limit spent request : Nat) := min (limit - spent) request

def slice (limit spent period elapsed request : Nat) :=
  charge limit spent (min (period - elapsed) request)

theorem slice_bounds {limit spent period elapsed : Nat}
    (budget : spent ≤ limit) (time : elapsed ≤ period) (request : Nat) :
    spent + slice limit spent period elapsed request ≤ limit ∧
    elapsed + slice limit spent period elapsed request ≤ period ∧
    slice limit spent period elapsed request ≤ request := by
  unfold slice charge
  omega

theorem paid_before_wait {limit spent : Nat} (h : spent ≤ limit) (request : Nat) :
    spent + charge limit spent request ≤ limit ∧
    charge limit spent request ≤ request := by
  unfold charge
  omega

theorem exhausted {limit spent : Nat} (h : limit ≤ spent) (request : Nat) :
    charge limit spent request = 0 := by
  unfold charge
  omega

/-- Keep an integral mapping or skip it. Value orders the candidates but
    cannot change the size of the remaining reservation. -/
def retained : List Nat → Nat → Nat
  | [], _ => 0
  | span :: rest, room =>
      if span ≤ room then span + retained rest (room - span)
      else retained rest room

theorem any_ranking_fits (spans : List Nat) (room : Nat) : retained spans room ≤ room := by
  induction spans generalizing room with
  | nil => simp [retained]
  | cons span rest ih =>
    rw [retained]
    split
    · have := ih (room - span)
      omega
    · exact ih room

/-- The prefix budget is a subset of the already reserved live footprint.
    Even a successful prefix cannot supply the normal open receipt. -/
theorem staging_preserves_admission {parked charged complete safe : Bool}
    (eligible : stage parked charged complete safe = true)
    (owner restored uncertain : Bool) (spans : List Nat)
    {cap footprint reservation : Nat} (funded : footprint ≤ reservation) :
    retained spans (min cap footprint) ≤ cap ∧
    retained spans (min cap footprint) ≤ reservation ∧
    Execution.authority owner parked restored uncertain ≠ 2 := by
  have fits := any_ranking_fits spans (min cap footprint)
  have closed := ((stage_iff ..).mp eligible).1
  refine ⟨by omega, by omega, ?_⟩
  intro opened
  have := ((Execution.admit ..).mp opened).2.1
  simp [closed] at this

/-- A sequence of attempts within one accounting period. Each attempt
    supplies the elapsed clock reading and requested delay. Early return
    does not refill the allowance. -/
def billed (limit period : Nat) : Nat → List (Nat × Nat) → Nat
  | _, [] => 0
  | spent, (elapsed, request) :: rest =>
      let cost := slice limit spent period elapsed request
      cost + billed limit period (spent + cost) rest

theorem cumulative_bound (limit period : Nat) (attempts : List (Nat × Nat))
    (spent : Nat) (valid : spent ≤ limit) :
    spent + billed limit period spent attempts ≤ limit := by
  induction attempts generalizing spent with
  | nil => simpa [billed]
  | cons item rest ih =>
    obtain ⟨elapsed, request⟩ := item
    have within : spent + slice limit spent period elapsed request ≤ limit :=
      (paid_before_wait valid _).1
    rw [billed, ← Nat.add_assoc]
    exact ih _ within

/-- The final index is n, so there are n+1 uploads and n+1 computations.
    x and y are start times sorted separately on their respective resources.
    Each upload must leave time for its successor computation, and each
    computation has a preceding upload. These necessary conditions do not
    require uploads and computations to follow the same job order. -/
structure ResourceBounds (u k n total : Nat) (x y : Nat → Nat) : Prop where
  upload_gap : ∀ i, i < n → x i + u ≤ x (i+1)
  compute_gap : ∀ i, i < n → y i + k ≤ y (i+1)
  first_input : u ≤ y 0
  upload_deadline : x n + u + k ≤ total
  compute_deadline : y n + k ≤ total

def finish (u k n : Nat) := u + n * max u k + k

private theorem lane_bound (d n : Nat) (x : Nat → Nat)
    (gap : ∀ i, i < n → x i + d ≤ x (i+1)) :
    ∀ i, i ≤ n → x 0 + i * d ≤ x i := by
  intro i
  induction i with
  | zero => simp
  | succ i ih =>
    intro h
    have ha := ih (by omega)
    have hb := gap i h
    rw [Nat.succ_mul]
    omega

theorem lower_bound {u k n total : Nat} {x y : Nat → Nat}
    (r : ResourceBounds u k n total x y) : finish u k n ≤ total := by
  have hu := lane_bound u n x r.upload_gap n (Nat.le_refl n)
  have hk := lane_bound k n y r.compute_gap n (Nat.le_refl n)
  obtain ⟨_, _, h₁, h₂, h₃⟩ := r
  unfold finish
  rcases Nat.le_total u k with h | h
  · rw [Nat.max_eq_right h]
    omega
  · rw [Nat.max_eq_left h]
    omega

/-- First load A. Then run each computation alongside the next upload. -/
def upload (u k : Nat) : Nat → Nat
  | 0 => 0
  | i+1 => u + i * max u k

def compute (u k i : Nat) := u + i * max u k

theorem data_ready (u k i : Nat) :
    upload u k i + u ≤ compute u k i := by
  cases i with
  | zero => simp [upload, compute]
  | succ i =>
    have h := Nat.le_max_left u k
    simp only [compute, upload, Nat.succ_mul]
    omega

/-- Even indices belong to A, odd indices to B. The next upload into a
    worker's buffer starts only after that worker finishes using it. -/
theorem no_buffer_overwrite (u k i : Nat) :
    compute u k i + k ≤ upload u k (i+2) := by
  have h := Nat.le_max_right u k
  simp only [compute, upload, Nat.succ_mul]
  omega

theorem attainable (u k n : Nat) :
    ResourceBounds u k n (finish u k n) (upload u k) (compute u k) := by
  constructor
  · intro i _
    exact data_ready u k i
  · intro i _
    have h := Nat.le_max_right u k
    simp only [compute, Nat.succ_mul]
    omega
  · simp [compute]
  · exact Nat.add_le_add_right (data_ready u k n) k
  · exact Nat.le_refl _

theorem optimal {u k n total : Nat} {x y : Nat → Nat}
    (r : ResourceBounds u k n total x y) :
    (∀ i, upload u k i + u ≤ compute u k i) ∧
    (∀ i, compute u k i + k ≤ upload u k (i+2)) ∧
    ResourceBounds u k n (finish u k n) (upload u k) (compute u k) ∧
    finish u k n ≤ total :=
  ⟨data_ready u k, no_buffer_overwrite u k, attainable u k n, lower_bound r⟩

/-- The maximum saving versus serial work in this model. -/
theorem gain (u k n : Nat) :
    finish u k n + n * min u k = (n+1) * (u+k) := by
  unfold finish
  rw [Nat.succ_mul, Nat.mul_add]
  rcases Nat.le_total u k with h | h
  · rw [Nat.max_eq_right h, Nat.min_eq_left h]
    omega
  · rw [Nat.max_eq_left h, Nat.min_eq_right h]
    omega

/-- A lower bound for the direct clock and upper bounds for a proposed
    schedule and its extra costs suffice for an improvement of at least g.
    The foreground deadline is independent of the total-time objective. -/
theorem guarded_choice {direct candidate extra foreground deadline g
    directLo candidateHi extraHi foregroundHi : Nat}
    (hd : directLo ≤ direct) (hc : candidate ≤ candidateHi)
    (he : extra ≤ extraHi) (hf : foreground ≤ foregroundHi)
    (admit : candidateHi + extraHi + g ≤ directLo)
    (safe : foregroundHi ≤ deadline) :
    candidate + extra + g ≤ direct ∧ foreground ≤ deadline := by
  omega

/-! A second, independent scheduling question is how much interference
    a foreground job can tolerate. Time already spent cannot be recovered
    by stopping the next background submission. -/

theorem reactive_limit_can_overshoot (limit extra : Nat)
    (pos : 0 < limit) (more : 0 < extra) :
    ∃ spent next : Nat, spent < limit ∧ limit < spent + next := by
  exact ⟨limit - 1, extra + 1, by omega⟩

/-- Charge each background slice before allowing it to start.
    A charge must bound its entire added foreground delay, including
    interference that remains in the queue after the slice is submitted.
    The remaining allowance is shared across the whole foreground job. -/
inductive Charged : Nat → List Nat → Prop where
  | done (remaining) : Charged remaining []
  | admit {remaining delay cost rest} :
      delay ≤ cost → cost ≤ remaining → Charged (remaining - cost) rest →
      Charged remaining (delay :: rest)

theorem total_delay {allowance : Nat} {delays : List Nat}
    (h : Charged allowance delays) : delays.sum ≤ allowance := by
  induction h with
  | done => simp
  | admit hd hc _ ih =>
    rw [List.sum_cons]
    omega

theorem protects_deadline {base allowance deadline : Nat} {delays : List Nat}
    (budget : base + allowance ≤ deadline)
    (h : Charged allowance delays) : base + delays.sum ≤ deadline := by
  have := total_delay h
  omega

end VRAMShift.Pipeline
