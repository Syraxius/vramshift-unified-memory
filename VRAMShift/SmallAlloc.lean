import Init

/- Windows automatic worker. CUDA owns small synchronous allocations that
   would otherwise each cost at least 32 times their length. Slots bound
   requested payload. Only a driver observation can establish physical use. -/
namespace VRAMShift.SmallAlloc

def slotBytes : Nat := 65536
def slots : Nat := 1024
def ratio : Nat := 32

def route (automatic synchronous safe fits : Bool) : Bool :=
  automatic && synchronous && safe && fits

def fits (n gran used : Nat) : Prop :=
  0 < n ∧ n ≤ slotBytes ∧ n ≤ gran / ratio ∧ used < slots

instance (n g u : Nat) : Decidable (fits n g u) := by unfold fits; infer_instance

theorem routed_iff (a s ok : Bool) (n g u : Nat) :
    route a s ok (decide (fits n g u)) = true ↔
    a = true ∧ s = true ∧ ok = true ∧ 0 < n ∧ n ≤ 65536 ∧ 32 * n ≤ g ∧ u < 1024 := by
  have align : n ≤ g / 32 ↔ 32 * n ≤ g := by omega
  simp [route, fits, slotBytes, slots, ratio, and_assoc, align]

/-- live counts recorded pointers. spent also includes asynchronous frees
    that have left the table with no refund. All transitions hold the heap
    lock. A failed allocation, failed synchronous free or miss has no effect. -/
inductive Ledger : Nat → Nat → Prop where
  | empty : Ledger 0 0
  | add {live spent n g} : Ledger live spent → fits n g spent →
      Ledger (live+1) (spent+1)
  | free {live spent} : Ledger (live+1) (spent+1) → Ledger live spent
  | retire {live spent} : Ledger (live+1) spent → Ledger live spent

theorem bounded {live spent : Nat} (h : Ledger live spent) :
    live ≤ spent ∧ spent ≤ slots ∧ live * slotBytes ≤ 64 * 1024 * 1024 := by
  induction h with
  | empty => decide
  | add _ eligible ih =>
    unfold fits at eligible
    unfold slotBytes slots at *
    omega
  | free _ ih | retire _ ih =>
    unfold slotBytes slots at *
    omega

/-- Even if none of the queued frees has completed, the full amount
    charged to the native route (including retired slots) is bounded.
    Admission leaves a free array index before writing a pointer. -/
theorem capacity {live spent n g : Nat} (h : Ledger live spent) :
    spent * slotBytes ≤ 64 * 1024 * 1024 ∧
    (fits n g spent → live < slots ∧ Ledger (live+1) (spent+1)) := by
  obtain ⟨le, cap, _⟩ := bounded h
  exact ⟨Nat.le_trans (Nat.mul_le_mul_right slotBytes cap) (by decide),
    fun ok => ⟨Nat.lt_of_le_of_lt le ok.2.2.2, .add h ok⟩⟩

/-- A burst of eligible synchronous requests in one safe automatic
    context. Assume each driver call succeeds, with no intervening frees.
    Do not assume a fresh process or that any retired slot is reusable. -/
def admits (g : Nat) : Nat → List Nat → Bool
  | _, [] => true
  | used, n :: ns =>
    route true true true (decide (fits n g used)) && admits g (used+1) ns

theorem admits_iff (g used : Nat) (requests : List Nat) (cap : used ≤ slots) :
    admits g used requests = true ↔
    used + requests.length ≤ slots ∧
    ∀ n ∈ requests, 0 < n ∧ n ≤ slotBytes ∧ n ≤ g / ratio := by
  induction requests generalizing used with
  | nil => simp [admits, cap]
  | cons n ns ih =>
    by_cases available : used < slots
    · have next : used + 1 ≤ slots := available
      have count : used + 1 + ns.length = used + (ns.length + 1) := by omega
      simp [admits, route, fits, available, ih (used+1) next, count]
      exact and_left_comm
    · have full : ¬ used + (ns.length + 1) ≤ slots := by omega
      simp [admits, route, fits, available, full]

/-- For a fixed mapping granularity, sum requests in a cohort that all
    went to the driver. The old path rounded each one up separately. -/
inductive Cohort (gran : Nat) : Nat → Nat → Prop where
  | empty : Cohort gran 0 0
  | add {k payload n} : Cohort gran k payload → fits n gran k →
      Cohort gran (k+1) (payload+n)

theorem amplification {g k payload : Nat} (h : Cohort g k payload) :
    k ≤ slots ∧ payload ≤ k * slotBytes ∧ 32 * payload ≤ k * g := by
  induction h with
  | empty => simp [slots]
  | add _ ok ih =>
    unfold fits ratio at ok
    simp only [Nat.add_mul, Nat.one_mul]
    omega

/-- Compare two memory snapshots on the same device. other includes the
    desktop, other processes, non-cohort allocations and driver overhead.
    The caller checks the measured free count before requesting the encoder.
    No assumption about CUDA's packing efficiency follows from the slot cap. -/
theorem headroom (total oldFree newFree oldOther newOther gran k native need reserve : Nat)
    (old : oldFree + oldOther + k * gran = total)
    (fresh : newFree + newOther + native = total) :
    need + reserve ≤ newFree ↔
    need + reserve + native + newOther ≤ oldFree + k * gran + oldOther := by
  omega

def MiB : Nat := 1024 * 1024

/-- The capacity check happens before the first allocation. Work in
    bytes, including when only truncated MiB diagnostics are available. -/
def encoderAccepts (free need reserve : Nat) : Bool := decide (need + reserve ≤ free)

theorem preflight_rejects (free need : Nat) (encoder : need / MiB = 539)
    (low : free / MiB < 2075) : encoderAccepts free need (1536 * MiB) = false := by
  simp only [encoderAccepts, decide_eq_false_iff_not]
  unfold MiB at *
  omega

theorem preflight_accepts (free need : Nat) (encoder : need / MiB = 539)
    (room : 2076 ≤ free / MiB) : encoderAccepts free need (1536 * MiB) = true := by
  simp only [encoderAccepts, decide_eq_true_eq]
  unfold MiB at *
  omega

/-- The error prints floor(need / MiB). Cover the entire 539 MiB bucket.
    658 avoided 2 MiB mappings buy 1316 MiB before driver and other costs.
    This implication permits 317 MiB of combined extra costs, independently
    of how those bytes are split. It is not an estimate of free memory. -/
theorem encoder_margin (total oldFree newFree oldOther newOther native need : Nat)
    (old : oldFree + oldOther + 658 * (2 * MiB) = total)
    (fresh : newFree + newOther + native = total)
    (reported : 1077 ≤ oldFree / MiB)
    (encoder : need / MiB = 539)
    (cost : native + newOther ≤ oldOther + 317 * MiB) :
    need + 1536 * MiB ≤ newFree := by
  rw [headroom _ _ _ _ _ _ _ _ _ _ old fresh]
  unfold MiB at *
  omega

end VRAMShift.SmallAlloc
