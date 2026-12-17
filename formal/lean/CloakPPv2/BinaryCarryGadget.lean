import CloakPPv2.ValueConservation

/-
  CloakPPv2.BinaryCarryGadget
  ===========================
  Implementation-boundary binary-field (`GF(2)` / characteristic-2) ripple-carry
  addition gadget for Privacy Pools v2 `ValueConservation(1, 2)`.

  Addresses the exact open gap documented in `PROOFS-correspondence.md` §2:
    - Unlike the abstract widened `BitVec 130` specification in `ValueConservation.lean`,
      this module encodes integer conservation strictly as degree-2 `GF(2)` Boolean
      polynomial constraints (`xor` for field addition, `&&` for field multiplication)
      over explicit 128-bit amount wires and explicit 129-bit carry-witness vectors:
        * `sum_i   = a_i ⊕ b_i ⊕ c_i`
        * `c_{i+1} = (a_i · b_i) ⊕ (c_i · (a_i ⊕ b_i))`
        * `c_0 = 0`, `c_128 = 0` (no silent 128-bit overflow wrap)
    - Proves BOTH:
        1. Forward completeness (`R_PPv2(tx) → R_GF2(E(tx))`), AND
        2. Backward soundness over EVERY arbitrary witness `w` (including malformed
           or adversarially crafted bit/carry witnesses):
           `R_GF2(w) → ValueConservation1x2Satisfied (decode w)`
    - Also proves constructive counterexamples for carry-witness tampering and
      128-bit overflow rejection.
    - Bit-for-bit twin of `wallet/lean-interop/src/ppv2_binary_gadget.rs`.
-/

namespace CloakPPv2.BinaryCarryGadget

open CloakPPv2.ValueConservation

/-- Degree-2 `GF(2)` full-adder sum polynomial: `a ⊕ b ⊕ cin`. -/
def fullAdderSum (a b cin : Bool) : Bool :=
  xor (xor a b) cin

/-- Degree-2 `GF(2)` full-adder carry-out polynomial: `(a · b) ⊕ (cin · (a ⊕ b))`. -/
def fullAdderCarry (a b cin : Bool) : Bool :=
  xor (a && b) (cin && xor a b)

/-- Fundamental 1-bit full-adder identity connecting `GF(2)` polynomials to `Nat` arithmetic. -/
theorem fullAdder_nat_eq (a b cin : Bool) :
    a.toNat + b.toNat + cin.toNat =
      (fullAdderSum a b cin).toNat + 2 * (fullAdderCarry a b cin).toNat := by
  cases a <;> cases b <;> cases cin <;> rfl

/-- Little-endian polynomial evaluation `∑_{i=0}^{k-1} bits(i) · 2^i` (no `BitVec` addition). -/
def bitsToNatPrefix (bits : Nat → Bool) : Nat → Nat
  | 0 => 0
  | k + 1 => bitsToNatPrefix bits k + (bits k).toNat * 2 ^ k

/-- Little-endian 128-bit integer value of a bit wire vector. -/
def bitsToNat128 (bits : Nat → Bool) : Nat :=
  bitsToNatPrefix bits 128

/-- Canonical little-endian bit decomposition of a natural number. -/
def natToBits (n i : Nat) : Bool :=
  (n / 2 ^ i) % 2 == 1

theorem bool_toNat_le_one (b : Bool) : b.toNat ≤ 1 := by
  cases b <;> decide

theorem bitsToNatPrefix_lt (bits : Nat → Bool) : ∀ k, bitsToNatPrefix bits k < 2 ^ k
  | 0 => by simp [bitsToNatPrefix]
  | k + 1 => by
    have ih := bitsToNatPrefix_lt bits k
    have hb := bool_toNat_le_one (bits k)
    have hPow : 2 ^ (k + 1) = 2 ^ k + 2 ^ k := by
      rw [Nat.pow_succ]
      omega
    simp only [bitsToNatPrefix]
    have hTerm : (bits k).toNat * 2 ^ k ≤ 2 ^ k := by
      cases bits k <;> simp
    omega

theorem bitsToNat128_lt (bits : Nat → Bool) : bitsToNat128 bits < AMOUNT_BOUND :=
  bitsToNatPrefix_lt bits 128

private theorem natToBits_toNat (n i : Nat) :
    (natToBits n i).toNat = (n / 2 ^ i) % 2 := by
  unfold natToBits
  have hMod : (n / 2 ^ i) % 2 < 2 := Nat.mod_lt _ (by decide)
  match h : (n / 2 ^ i) % 2 with
  | 0 => rfl
  | 1 => rfl
  | m + 2 => omega

theorem bitsToNatPrefix_natToBits (n : Nat) :
    ∀ k, bitsToNatPrefix (natToBits n) k = n % 2 ^ k
  | 0 => by simp [bitsToNatPrefix, Nat.mod_one]
  | k + 1 => by
    have ih := bitsToNatPrefix_natToBits n k
    simp only [bitsToNatPrefix, ih, natToBits_toNat]
    have hPowPos : 0 < 2 ^ k := Nat.pow_pos (by decide)
    have hDiv := Nat.div_add_mod n (2 ^ k)
    have hQ := Nat.div_add_mod (n / 2 ^ k) 2
    have hRlt : n % 2 ^ k < 2 ^ k := Nat.mod_lt n hPowPos
    have hB01 : (n / 2 ^ k) % 2 < 2 := Nat.mod_lt _ (by decide)
    have hPowSucc : 2 ^ (k + 1) = 2 ^ k * 2 := Nat.pow_succ 2 k
    have hDecomp :
        n = 2 ^ (k + 1) * ((n / 2 ^ k) / 2) + ((n / 2 ^ k) % 2 * 2 ^ k + n % 2 ^ k) := by
      rw [hPowSucc]
      have h1 : 2 ^ k * (n / 2 ^ k) = 2 ^ k * (2 * ((n / 2 ^ k) / 2) + (n / 2 ^ k) % 2) := by
        rw [hQ]
      have h2 : 2 ^ k * (2 * ((n / 2 ^ k) / 2) + (n / 2 ^ k) % 2) =
          (2 ^ k * 2) * ((n / 2 ^ k) / 2) + (n / 2 ^ k) % 2 * 2 ^ k := by
        rw [Nat.mul_add, Nat.mul_assoc, Nat.mul_comm (2 ^ k) ((n / 2 ^ k) % 2)]
      omega
    have hRemLt : (n / 2 ^ k) % 2 * 2 ^ k + n % 2 ^ k < 2 ^ (k + 1) := by
      rw [hPowSucc]
      have hTerm : (n / 2 ^ k) % 2 * 2 ^ k ≤ 2 ^ k := by
        have hLe : (n / 2 ^ k) % 2 ≤ 1 := by omega
        calc
          (n / 2 ^ k) % 2 * 2 ^ k ≤ 1 * 2 ^ k := Nat.mul_le_mul_right _ hLe
          _ = 2 ^ k := Nat.one_mul _
      omega
    have hModEq :
        n % 2 ^ (k + 1) =
          (2 ^ (k + 1) * ((n / 2 ^ k) / 2) + ((n / 2 ^ k) % 2 * 2 ^ k + n % 2 ^ k)) % 2 ^ (k + 1) :=
      congrArg (· % 2 ^ (k + 1)) hDecomp
    rw [Nat.mul_add_mod, Nat.mod_eq_of_lt hRemLt] at hModEq
    omega

theorem bitsToNat128_natToBits (n : Nat) (hLt : n < AMOUNT_BOUND) :
    bitsToNat128 (natToBits n) = n := by
  unfold bitsToNat128
  unfold AMOUNT_BOUND at hLt
  rw [bitsToNatPrefix_natToBits, Nat.mod_eq_of_lt hLt]

/-- Two bit vectors with equal `k`-bit `bitsToNatPrefix` values agree on every bit `i < k`. -/
theorem bitsToNatPrefix_inj (f g : Nat → Bool) :
    ∀ k, bitsToNatPrefix f k = bitsToNatPrefix g k → ∀ i, i < k → f i = g i
  | 0, _, _, hi => by omega
  | k + 1, hEq, i, hi => by
    simp only [bitsToNatPrefix] at hEq
    have hfLt := bitsToNatPrefix_lt f k
    have hgLt := bitsToNatPrefix_lt g k
    have hBitEq : f k = g k := by
      cases hfk : f k <;> cases hgk : g k
      · rfl
      · rw [hfk, hgk] at hEq; simp at hEq; omega
      · rw [hfk, hgk] at hEq; simp at hEq; omega
      · rfl
    have hPrevEq : bitsToNatPrefix f k = bitsToNatPrefix g k := by
      rw [hBitEq] at hEq
      omega
    match Nat.decEq i k with
    | isTrue hik => subst hik; exact hBitEq
    | isFalse hik => exact bitsToNatPrefix_inj f g k hPrevEq i (by omega)

/--
  Explicit degree-2 `GF(2)` `k`-bit ripple-carry addition constraint system:
    - Boundary constraints: `carry 0 = false`, `carry k = false`
    - `k` full-adder bit constraints (`2k` scalar Boolean equations total).
-/
def RippleCarry (k : Nat) (a b sum carry : Nat → Bool) : Prop :=
  carry 0 = false ∧
  carry k = false ∧
  ∀ i, i < k →
    sum i = fullAdderSum (a i) (b i) (carry i) ∧
    carry (i + 1) = fullAdderCarry (a i) (b i) (carry i)

/-- Explicit 128-bit `GF(2)` ripple-carry constraint system (256 scalar Boolean equations). -/
def RippleCarry128 (a b sum carry : Nat → Bool) : Prop :=
  RippleCarry 128 a b sum carry

/-- Prefix conservation invariant for the `GF(2)` ripple-carry equations. -/
theorem rippleCarry_prefix_eq (a b sum carry : Nat → Bool) :
    ∀ k,
      (∀ i, i < k →
        sum i = fullAdderSum (a i) (b i) (carry i) ∧
        carry (i + 1) = fullAdderCarry (a i) (b i) (carry i)) →
      bitsToNatPrefix a k + bitsToNatPrefix b k + (carry 0).toNat =
        bitsToNatPrefix sum k + (carry k).toNat * 2 ^ k
  | 0, _ => by
    simp [bitsToNatPrefix]
  | k + 1, hStep => by
    have ih := rippleCarry_prefix_eq a b sum carry k (fun i hi => hStep i (by omega))
    have ⟨hSum, hCar⟩ := hStep k (by omega)
    have hBit := fullAdder_nat_eq (a k) (b k) (carry k)
    rw [← hSum, ← hCar] at hBit
    have hMul :
        (a k).toNat * 2 ^ k + (b k).toNat * 2 ^ k + (carry k).toNat * 2 ^ k =
          (sum k).toNat * 2 ^ k + (carry (k + 1)).toNat * 2 ^ (k + 1) := by
      have hScaled := congrArg (· * 2 ^ k) hBit
      simp only [Nat.add_mul, Nat.mul_assoc] at hScaled
      have hPow : 2 * ((carry (k + 1)).toNat * 2 ^ k) = (carry (k + 1)).toNat * 2 ^ (k + 1) := by
        rw [Nat.pow_succ]
        rw [Nat.mul_comm (2 ^ k) 2, ← Nat.mul_assoc, Nat.mul_comm 2 (carry (k + 1)).toNat,
            Nat.mul_assoc]
      omega
    simp only [bitsToNatPrefix]
    omega

/--
  Soundness of the `k`-bit `GF(2)` ripple-carry gadget over arbitrary bit/carry witnesses:
  satisfying the boundary and degree-2 polynomial constraints implies exact `Nat` addition.
-/
theorem rippleCarry_sound_gen (k : Nat) (a b sum carry : Nat → Bool)
    (h : RippleCarry k a b sum carry) :
    bitsToNatPrefix a k + bitsToNatPrefix b k = bitsToNatPrefix sum k := by
  rcases h with ⟨hC0, hCk, hStep⟩
  have hEq := rippleCarry_prefix_eq a b sum carry k hStep
  rw [hC0, hCk] at hEq
  simp only [Bool.toNat_false, Nat.zero_mul, Nat.add_zero] at hEq
  exact hEq

/-- Soundness specialized to 128-bit PPv2 amount wires. -/
theorem rippleCarry_sound (a b sum carry : Nat → Bool)
    (h : RippleCarry128 a b sum carry) :
    bitsToNat128 a + bitsToNat128 b = bitsToNat128 sum :=
  rippleCarry_sound_gen 128 a b sum carry h

/-- Deterministic carry-witness synthesizer for `a + b`. -/
def synthCarry (a b : Nat → Bool) : Nat → Bool
  | 0 => false
  | i + 1 => fullAdderCarry (a i) (b i) (synthCarry a b i)

/-- Deterministic sum-bit synthesizer for `a + b`. -/
def synthSum (a b : Nat → Bool) (i : Nat) : Bool :=
  fullAdderSum (a i) (b i) (synthCarry a b i)

/--
  Completeness of the `k`-bit `GF(2)` ripple-carry gadget:
  whenever `bitsToNatPrefix a k + bitsToNatPrefix b k < 2^k`, the synthesized carry & sum
  witness satisfies every `GF(2)` equation including `carry k = false`.
-/
theorem rippleCarry_complete_gen (k : Nat) (a b : Nat → Bool)
    (hNoOverflow : bitsToNatPrefix a k + bitsToNatPrefix b k < 2 ^ k) :
    RippleCarry k a b (synthSum a b) (synthCarry a b) ∧
      bitsToNatPrefix (synthSum a b) k = bitsToNatPrefix a k + bitsToNatPrefix b k := by
  have hStep : ∀ i, i < k →
      synthSum a b i = fullAdderSum (a i) (b i) (synthCarry a b i) ∧
      synthCarry a b (i + 1) = fullAdderCarry (a i) (b i) (synthCarry a b i) := by
    intro i _
    exact ⟨rfl, rfl⟩
  have hEq := rippleCarry_prefix_eq a b (synthSum a b) (synthCarry a b) k hStep
  have hC0 : synthCarry a b 0 = false := rfl
  rw [hC0] at hEq
  simp only [Bool.toNat_false, Nat.add_zero] at hEq
  have hCk : synthCarry a b k = false := by
    cases hTop : synthCarry a b k
    · rfl
    · rw [hTop] at hEq
      simp only [Bool.toNat_true, Nat.one_mul] at hEq
      omega
  have hRip : RippleCarry k a b (synthSum a b) (synthCarry a b) := ⟨rfl, hCk, hStep⟩
  exact ⟨hRip, (rippleCarry_sound_gen k a b (synthSum a b) (synthCarry a b) hRip).symm⟩

/-- Completeness specialized to 128-bit PPv2 amount wires. -/
theorem rippleCarry_complete (a b : Nat → Bool)
    (hNoOverflow : bitsToNat128 a + bitsToNat128 b < AMOUNT_BOUND) :
    RippleCarry128 a b (synthSum a b) (synthCarry a b) ∧
      bitsToNat128 (synthSum a b) = bitsToNat128 a + bitsToNat128 b :=
  rippleCarry_complete_gen 128 a b hNoOverflow

/--
  Complete binary-field carry witness for PPv2 `ValueConservation(1, 2)`:
    - Four 128-bit amount bit-vectors (`inValBits`, `outVal0Bits`, `outVal1Bits`, `amountOutBits`),
    - One intermediate 128-bit sum bit-vector (`partialSumBits = outVal0 + outVal1`),
    - Two explicit 129-bit carry-witness vectors (`carry1`, `carry2`),
    - Input and output provenance labels (`inLabel`, `outLabel0`, `outLabel1`).
-/
structure BinaryCarryWitness1x2 where
  inValBits      : Nat → Bool
  outVal0Bits    : Nat → Bool
  outVal1Bits    : Nat → Bool
  amountOutBits  : Nat → Bool
  partialSumBits : Nat → Bool
  carry1         : Nat → Bool
  carry2         : Nat → Bool
  inLabel        : Nat
  outLabel0      : Nat
  outLabel1      : Nat

/--
  Binary-field `GF(2)` constraint system `R_GF2` for PPv2 `ValueConservation(1, 2)`:
    1. `RippleCarry128 outVal0Bits outVal1Bits partialSumBits carry1`
    2. `RippleCarry128 partialSumBits amountOutBits inValBits carry2`
    3. AW-L-01 output-label inheritance on both outputs.
-/
def BinaryCarry1x2Satisfied (w : BinaryCarryWitness1x2) : Prop :=
  RippleCarry128 w.outVal0Bits w.outVal1Bits w.partialSumBits w.carry1 ∧
  RippleCarry128 w.partialSumBits w.amountOutBits w.inValBits w.carry2 ∧
  w.outLabel0 = w.inLabel ∧
  w.outLabel1 = w.inLabel

/-- Witness encoder `E_w` mapping a `Spend1x2` assignment into an explicit `GF(2)` carry witness. -/
def encodeCarryWitness1x2 (tx : Spend1x2) : BinaryCarryWitness1x2 :=
  let o0 := natToBits tx.outVal0
  let o1 := natToBits tx.outVal1
  let ps := synthSum o0 o1
  let ao := natToBits tx.amountOut
  { inValBits      := natToBits tx.inVal
    outVal0Bits    := o0
    outVal1Bits    := o1
    amountOutBits  := ao
    partialSumBits := ps
    carry1         := synthCarry o0 o1
    carry2         := synthCarry ps ao
    inLabel        := tx.inLabel
    outLabel0      := tx.outLabel0
    outLabel1      := tx.outLabel1 }

/-- Witness decoder mapping ANY arbitrary `BinaryCarryWitness1x2` back to `Spend1x2`. -/
def decodeCarryWitness1x2 (w : BinaryCarryWitness1x2) : Spend1x2 :=
  { inVal     := bitsToNat128 w.inValBits
    inLabel   := w.inLabel
    outVal0   := bitsToNat128 w.outVal0Bits
    outVal1   := bitsToNat128 w.outVal1Bits
    outLabel0 := w.outLabel0
    outLabel1 := w.outLabel1
    amountOut := bitsToNat128 w.amountOutBits }

/--
  Result 3A (Forward Completeness):
  Every satisfying PPv2 `ValueConservation(1, 2)` assignment encodes to a witness
  satisfying all 256 degree-2 `GF(2)` full-adder constraints, all 4 boundary-carry
  constraints, and AW-L-01 label inheritance.
-/
theorem binary_carry_1x2_complete
    (tx : Spend1x2)
    (hSat : ValueConservation1x2Satisfied tx) :
    BinaryCarry1x2Satisfied (encodeCarryWitness1x2 tx) := by
  have hCons := integer_value_conservation tx hSat
  have ⟨hL0, hL1⟩ := output_label_inheritance tx hSat
  rcases hSat with ⟨hIn, hOut0, hOut1, hAmt, _, _, _, _, _⟩
  let o0 := natToBits tx.outVal0
  let o1 := natToBits tx.outVal1
  let ao := natToBits tx.amountOut
  have ho0 : bitsToNat128 o0 = tx.outVal0 := bitsToNat128_natToBits tx.outVal0 hOut0
  have ho1 : bitsToNat128 o1 = tx.outVal1 := bitsToNat128_natToBits tx.outVal1 hOut1
  have hao : bitsToNat128 ao = tx.amountOut := bitsToNat128_natToBits tx.amountOut hAmt
  have h1Lt : bitsToNat128 o0 + bitsToNat128 o1 < AMOUNT_BOUND := by omega
  have ⟨hRip1, hPsVal⟩ := rippleCarry_complete o0 o1 h1Lt
  have h2Lt : bitsToNat128 (synthSum o0 o1) + bitsToNat128 ao < AMOUNT_BOUND := by omega
  have ⟨hRip2Raw, hInValEq⟩ := rippleCarry_complete (synthSum o0 o1) ao h2Lt
  -- Show `synthSum (synthSum o0 o1) ao` agrees with `natToBits tx.inVal` on every bit `i < 128`.
  have hBitsAgree : ∀ i, i < 128 → synthSum (synthSum o0 o1) ao i = natToBits tx.inVal i := by
    have hSumEq : bitsToNatPrefix (synthSum (synthSum o0 o1) ao) 128 =
        bitsToNatPrefix (natToBits tx.inVal) 128 := by
      have hNat : bitsToNat128 (synthSum (synthSum o0 o1) ao) = tx.inVal := by omega
      rw [← bitsToNat128_natToBits tx.inVal hIn] at hNat
      exact hNat
    exact bitsToNatPrefix_inj _ _ 128 hSumEq
  have hRip2 : RippleCarry128 (synthSum o0 o1) ao (natToBits tx.inVal)
      (synthCarry (synthSum o0 o1) ao) := by
    rcases hRip2Raw with ⟨hC0, hC128, hStep⟩
    refine ⟨hC0, hC128, fun i hi => ?_⟩
    have ⟨hS, hC⟩ := hStep i hi
    rw [← hBitsAgree i hi]
    exact ⟨hS, hC⟩
  exact ⟨hRip1, hRip2, hL0, hL1⟩

/--
  Result 3B (Backward Soundness Over EVERY Arbitrary Witness `w`):
  If ANY bit/carry witness `w` (even adversarially constructed) satisfies `BinaryCarry1x2Satisfied w`,
  then its decoded `Spend1x2` transaction satisfies PPv2's original `ValueConservation1x2Satisfied`
  (including exact integer conservation, 128-bit bounds, per-label conservation, and AW-L-01).
-/
theorem binary_carry_1x2_sound
    (w : BinaryCarryWitness1x2)
    (hSat : BinaryCarry1x2Satisfied w) :
    ValueConservation1x2Satisfied (decodeCarryWitness1x2 w) := by
  rcases hSat with ⟨hRip1, hRip2, hL0, hL1⟩
  have hEq1 := rippleCarry_sound w.outVal0Bits w.outVal1Bits w.partialSumBits w.carry1 hRip1
  have hEq2 := rippleCarry_sound w.partialSumBits w.amountOutBits w.inValBits w.carry2 hRip2
  have hInLt := bitsToNat128_lt w.inValBits
  have hO0Lt := bitsToNat128_lt w.outVal0Bits
  have hO1Lt := bitsToNat128_lt w.outVal1Bits
  have hAoLt := bitsToNat128_lt w.amountOutBits
  have hNatEq :
      bitsToNat128 w.inValBits =
        bitsToNat128 w.outVal0Bits + bitsToNat128 w.outVal1Bits + bitsToNat128 w.amountOutBits := by
    omega
  refine ⟨hInLt, hO0Lt, hO1Lt, hAoLt, ?_, ?_, ?_, ?_, ?_⟩
  · exact congrArg (· % BN254_FR) hNatEq
  · simp only [decodeCarryWitness1x2, eqIndicator, hL0, hL1, ↓reduceIte, Nat.mul_one]
    omega
  · simp only [decodeCarryWitness1x2, eqIndicator, hL0, hL1, ↓reduceIte, Nat.mul_one]
    omega
  · simp only [decodeCarryWitness1x2, eqIndicator, hL0, ↓reduceIte]; decide
  · simp only [decodeCarryWitness1x2, eqIndicator, hL1, ↓reduceIte]; decide

/-- Round-trip fidelity: decoding an encoded in-range `Spend1x2` recovers the exact transaction. -/
theorem decode_encode_carry_roundtrip
    (tx : Spend1x2)
    (hIn : tx.inVal < AMOUNT_BOUND)
    (hO0 : tx.outVal0 < AMOUNT_BOUND)
    (hO1 : tx.outVal1 < AMOUNT_BOUND)
    (hAo : tx.amountOut < AMOUNT_BOUND) :
    decodeCarryWitness1x2 (encodeCarryWitness1x2 tx) = tx := by
  cases tx with
  | mk inVal inLabel outVal0 outVal1 outLabel0 outLabel1 amountOut =>
    simp only [decodeCarryWitness1x2, encodeCarryWitness1x2]
    rw [bitsToNat128_natToBits inVal hIn,
        bitsToNat128_natToBits outVal0 hO0,
        bitsToNat128_natToBits outVal1 hO1,
        bitsToNat128_natToBits amountOut hAo]

/--
  Result 3C (Adversarial Carry-Tamper Counterexample):
  Flipping `carry1 1` on `1 + 1 + 0 = 2` violates the degree-2 `GF(2)` carry constraint.
-/
theorem carry_tamper_rejected :
    let tx : Spend1x2 :=
      { inVal := 2, inLabel := 7, outVal0 := 1, outVal1 := 1,
        outLabel0 := 7, outLabel1 := 7, amountOut := 0 }
    let w := encodeCarryWitness1x2 tx
    let tampered : BinaryCarryWitness1x2 :=
      { w with carry1 := fun i => if i = 1 then !(w.carry1 1) else w.carry1 i }
    ¬ BinaryCarry1x2Satisfied tampered := by
  intro tx w tampered hBad
  rcases hBad with ⟨⟨_, _, hStep⟩, _, _, _⟩
  have ⟨_, hCar0⟩ := hStep 0 (by decide)
  have hLhs : tampered.carry1 1 = false := by decide
  have hRhs : fullAdderCarry (tampered.outVal0Bits 0) (tampered.outVal1Bits 0) (tampered.carry1 0) = true := by decide
  rw [hLhs, hRhs] at hCar0
  cases hCar0

/--
  Result 3D (128-Bit Overflow Rejection):
  `outVal0 = 2^128 - 1`, `outVal1 = 1` has NO satisfying `RippleCarry128` witness because
  the top carry constraint `carry 128 = false` forbids wraparound modulo `2^128`.
-/
theorem overflow_128_rejected :
    ¬ ∃ (sum carry : Nat → Bool),
      RippleCarry128 (natToBits (AMOUNT_BOUND - 1)) (natToBits 1) sum carry := by
  rintro ⟨sum, carry, hRip⟩
  have hEq := rippleCarry_sound _ _ _ _ hRip
  have hPos : 0 < AMOUNT_BOUND := Nat.pow_pos (by decide)
  have h1Lt : 1 < AMOUNT_BOUND := Nat.one_lt_pow (by decide) (by decide)
  have hA : bitsToNat128 (natToBits (AMOUNT_BOUND - 1)) = AMOUNT_BOUND - 1 :=
    bitsToNat128_natToBits (AMOUNT_BOUND - 1) (Nat.sub_lt hPos (by decide))
  have hB : bitsToNat128 (natToBits 1) = 1 :=
    bitsToNat128_natToBits 1 h1Lt
  have hSumLt := bitsToNat128_lt sum
  rw [hA, hB] at hEq
  omega

end CloakPPv2.BinaryCarryGadget
