//! Pure-Rust, constant-time verifier for libhydrogen's `hydro_sign_verify`
//! format used by Rive's `RiveCode` script signatures.
//!
//! Uses Gimli-24 (`hydro_hash`) and Curve25519 Montgomery-ladder verification
//! (`hydro_x25519` + `hydro_sign_verify_core`) identically across every native
//! and WebAssembly target with `#![forbid(unsafe_code)]`, zero C/FFI
//! dependencies, and zero host/RNG imports.
//!
//! Translated from:
//! - libhydrogen (`impl/gimli-core.h`, `impl/hash.h`, `impl/sign.h`):
//!   Copyright (c) 2017-2024 Frank Denis, ISC License.
//! - Curve25519 ladder (`impl/x25519.h`), based on Michael Hamburg's STROBE
//!   reference implementation:
//!   Copyright (c) 2015-2016 Cryptography Research, Inc., MIT License.
//!
//! See `THIRD_PARTY_NOTICES.md` for full license terms.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unreachable,
        clippy::arithmetic_side_effects,
        clippy::unwrap_in_result
    )
)]

pub const SIGNATURE_BYTES: usize = 64;
pub const PUBLIC_KEY_BYTES: usize = 32;
pub const CONTEXT_BYTES: usize = 8;

const GIMLI_BLOCK_BYTES: usize = 48;
const GIMLI_RATE: usize = 16;
const GIMLI_DOMAIN_XOF: u8 = 0x0f;

const X25519_A24: u64 = 121_665;
const X25519_BASE_POINT: [u8; 32] = [
    9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

type Fe = [u64; 4];

/// Verify the supplied libhydrogen signature, context, and public key.
/// Length validation and signed-content admission remain the caller's job.
pub fn verify(
    signature: &[u8; SIGNATURE_BYTES],
    message: &[u8],
    context: &[u8; CONTEXT_BYTES],
    public_key: &[u8; PUBLIC_KEY_BYTES],
) -> bool {
    let Some((nonce_slice, sig_slice)) = signature.split_at_checked(32) else {
        return false;
    };
    let (Ok(nonce), Ok(sig)) = (
        <&[u8; 32]>::try_from(nonce_slice),
        <&[u8; 32]>::try_from(sig_slice),
    ) else {
        return false;
    };

    let mut prehash_state = HydroHash::init(context);
    prehash_state.update(message);
    let prehash: [u8; 64] = prehash_state.finalize();

    let mut challenge_state = HydroHash::init(&[0u8; CONTEXT_BYTES]);
    challenge_state.update(nonce);
    challenge_state.update(public_key);
    challenge_state.update(&prehash);
    let challenge: [u8; 32] = challenge_state.finalize();

    verify_p2(sig, &challenge, nonce, public_key)
}

#[inline]
fn gimli_sp_box(a: &mut u32, b: &mut u32, c: &mut u32) {
    let x = a.rotate_left(24);
    let y = b.rotate_left(9);
    let z = *c;
    *c = x ^ (z << 1) ^ ((y & z) << 2);
    *b = y ^ x ^ ((x | z) << 1);
    *a = z ^ y ^ ((x & y) << 3);
}

fn gimli_core(state: &mut [u32; 12]) {
    let [s0, s1, s2, s3, s4, s5, s6, s7, s8, s9, s10, s11] = state;
    let mut round: u32 = 24;
    while round > 0 {
        gimli_sp_box(s0, s4, s8);
        gimli_sp_box(s1, s5, s9);
        gimli_sp_box(s2, s6, s10);
        gimli_sp_box(s3, s7, s11);

        match round & 3 {
            0 => {
                core::mem::swap(s0, s1);
                core::mem::swap(s2, s3);
                *s0 ^= 0x9e37_7900_u32 | round;
            }
            2 => {
                core::mem::swap(s0, s2);
                core::mem::swap(s1, s3);
            }
            _ => {}
        }
        round = round.wrapping_sub(1);
    }
}

fn gimli_core_u8(buf: &mut [u8; GIMLI_BLOCK_BYTES], tag: u8) {
    if let Some(last) = buf.last_mut() {
        *last ^= tag;
    }
    let mut words = [0u32; 12];
    for (word, chunk) in words.iter_mut().zip(buf.chunks_exact(4)) {
        if let Ok(arr) = <[u8; 4]>::try_from(chunk) {
            *word = u32::from_le_bytes(arr);
        }
    }
    gimli_core(&mut words);
    for (chunk, word) in buf.chunks_exact_mut(4).zip(words) {
        chunk.copy_from_slice(&word.to_le_bytes());
    }
}

#[inline]
fn gimli_pad_u8(buf: &mut [u8; GIMLI_BLOCK_BYTES], pos: usize, domain: u8) {
    if let Some(slot) = buf.get_mut(pos) {
        *slot ^= (domain << 1) | 1;
    }
    if let Some(rate_end) = buf.get_mut(GIMLI_RATE.saturating_sub(1)) {
        *rate_end ^= 0x80;
    }
}

struct HydroHash {
    buf: [u8; GIMLI_BLOCK_BYTES],
    buf_off: usize,
}

impl HydroHash {
    fn init(ctx: &[u8; CONTEXT_BYTES]) -> Self {
        let mut block = [0u8; 32];
        let header = [4u8, b'k', b'm', b'a', b'c', 8];
        for (dst, src) in block.iter_mut().zip(header) {
            *dst = src;
        }
        if let Some(slot) = block.get_mut(6..14) {
            slot.copy_from_slice(ctx);
        }
        let mut state = Self {
            buf: [0u8; GIMLI_BLOCK_BYTES],
            buf_off: 0,
        };
        state.update(&block);
        state
    }

    fn update(&mut self, mut input: &[u8]) {
        while !input.is_empty() {
            let left = GIMLI_RATE.saturating_sub(self.buf_off);
            let ps = input.len().min(left);
            let Some((head, tail)) = input.split_at_checked(ps) else {
                break;
            };
            if let Some(dst) = self
                .buf
                .get_mut(self.buf_off..self.buf_off.saturating_add(ps))
            {
                for (b, &x) in dst.iter_mut().zip(head) {
                    *b ^= x;
                }
            }
            self.buf_off = self.buf_off.saturating_add(ps);
            if self.buf_off == GIMLI_RATE {
                gimli_core_u8(&mut self.buf, 0);
                self.buf_off = 0;
            }
            input = tail;
        }
    }

    /// Finalize into a 32- or 64-byte digest (multiples of `GIMLI_RATE`, `< 256`).
    fn finalize<const N: usize>(mut self) -> [u8; N] {
        // `lc` encoding for `N <= 255`: `[1, N as u8, 0]`.
        self.update(&[1u8, N as u8, 0u8]);
        gimli_pad_u8(&mut self.buf, self.buf_off, GIMLI_DOMAIN_XOF);
        let mut out = [0u8; N];
        for chunk in out.chunks_exact_mut(GIMLI_RATE) {
            gimli_core_u8(&mut self.buf, 0);
            for (dst, &src) in chunk.iter_mut().zip(self.buf.iter()) {
                *dst = src;
            }
        }
        out
    }
}

#[inline]
fn umaal(carry: &mut u64, acc: u64, mand: u64, mier: u64) -> u64 {
    let tmp = u128::from(mand)
        .wrapping_mul(u128::from(mier))
        .wrapping_add(u128::from(acc))
        .wrapping_add(u128::from(*carry));
    *carry = (tmp >> 64) as u64;
    tmp as u64
}

#[inline]
fn adc(carry: &mut u64, acc: u64, mand: u64) -> u64 {
    let total = u128::from(*carry)
        .wrapping_add(u128::from(acc))
        .wrapping_add(u128::from(mand));
    *carry = (total >> 64) as u64;
    total as u64
}

#[inline]
fn adc0(carry: &mut u64, acc: u64) -> u64 {
    let total = u128::from(*carry).wrapping_add(u128::from(acc));
    *carry = (total >> 64) as u64;
    total as u64
}

#[inline]
fn fe_propagate(x: &mut Fe, over: u64) {
    let [x0, x1, x2, x3] = x;
    let over = (*x3 >> 63) | (over << 1);
    *x3 &= !(1u64 << 63);
    let mut carry = over.wrapping_mul(19);
    *x0 = adc0(&mut carry, *x0);
    *x1 = adc0(&mut carry, *x1);
    *x2 = adc0(&mut carry, *x2);
    *x3 = adc0(&mut carry, *x3);
}

#[inline]
fn fe_add(a: Fe, b: Fe) -> Fe {
    let [a0, a1, a2, a3] = a;
    let [b0, b1, b2, b3] = b;
    let mut carry = 0u64;
    let o0 = adc(&mut carry, a0, b0);
    let o1 = adc(&mut carry, a1, b1);
    let o2 = adc(&mut carry, a2, b2);
    let o3 = adc(&mut carry, a3, b3);
    let mut out = [o0, o1, o2, o3];
    fe_propagate(&mut out, carry);
    out
}

#[inline]
fn fe_sub(a: Fe, b: Fe) -> Fe {
    let [a0, a1, a2, a3] = a;
    let [b0, b1, b2, b3] = b;
    let mut carry: i128 = -76;

    carry = carry
        .wrapping_add(i128::from(a0))
        .wrapping_sub(i128::from(b0));
    let o0 = carry as u64;
    carry >>= 64;

    carry = carry
        .wrapping_add(i128::from(a1))
        .wrapping_sub(i128::from(b1));
    let o1 = carry as u64;
    carry >>= 64;

    carry = carry
        .wrapping_add(i128::from(a2))
        .wrapping_sub(i128::from(b2));
    let o2 = carry as u64;
    carry >>= 64;

    carry = carry
        .wrapping_add(i128::from(a3))
        .wrapping_sub(i128::from(b3));
    let o3 = carry as u64;
    carry >>= 64;

    let mut out = [o0, o1, o2, o3];
    fe_propagate(&mut out, 2i128.wrapping_add(carry) as u64);
    out
}

#[inline]
fn fe_mul(a: Fe, b: Fe) -> Fe {
    let [a0, a1, a2, a3] = a;
    let [b0, b1, b2, b3] = b;

    let mut c = 0u64;
    let r0 = umaal(&mut c, 0, b0, a0);
    let r1 = umaal(&mut c, 0, b0, a1);
    let r2 = umaal(&mut c, 0, b0, a2);
    let r3 = umaal(&mut c, 0, b0, a3);
    let r4 = c;

    c = 0;
    let r1 = umaal(&mut c, r1, b1, a0);
    let r2 = umaal(&mut c, r2, b1, a1);
    let r3 = umaal(&mut c, r3, b1, a2);
    let r4 = umaal(&mut c, r4, b1, a3);
    let r5 = c;

    c = 0;
    let r2 = umaal(&mut c, r2, b2, a0);
    let r3 = umaal(&mut c, r3, b2, a1);
    let r4 = umaal(&mut c, r4, b2, a2);
    let r5 = umaal(&mut c, r5, b2, a3);
    let r6 = c;

    c = 0;
    let r3 = umaal(&mut c, r3, b3, a0);
    let r4 = umaal(&mut c, r4, b3, a1);
    let r5 = umaal(&mut c, r5, b3, a2);
    let r6 = umaal(&mut c, r6, b3, a3);
    let r7 = c;

    c = 0;
    let o0 = umaal(&mut c, r0, 38, r4);
    let o1 = umaal(&mut c, r1, 38, r5);
    let o2 = umaal(&mut c, r2, 38, r6);
    let o3 = umaal(&mut c, r3, 38, r7);
    let mut out = [o0, o1, o2, o3];
    fe_propagate(&mut out, c);
    out
}

#[inline]
fn fe_mul_small(a: Fe, b0: u64) -> Fe {
    let [a0, a1, a2, a3] = a;
    let mut c = 0u64;
    let p0 = umaal(&mut c, 0, b0, a0);
    let p1 = umaal(&mut c, 0, b0, a1);
    let p2 = umaal(&mut c, 0, b0, a2);
    let p3 = umaal(&mut c, 0, b0, a3);
    let p4 = c;

    let mut c2 = 0u64;
    let o0 = umaal(&mut c2, p0, 38, p4);
    let o1 = adc0(&mut c2, p1);
    let o2 = adc0(&mut c2, p2);
    let o3 = adc0(&mut c2, p3);
    let mut out = [o0, o1, o2, o3];
    fe_propagate(&mut out, c2);
    out
}

#[inline]
fn fe_sqr(a: Fe) -> Fe {
    fe_mul(a, a)
}

#[inline]
fn fe_swapin(bytes: &[u8; 32]) -> Fe {
    let mut out = [0u64; 4];
    for (limb, chunk) in out.iter_mut().zip(bytes.chunks_exact(8)) {
        if let Ok(arr) = <[u8; 8]>::try_from(chunk) {
            *limb = u64::from_le_bytes(arr);
        }
    }
    out
}

#[inline]
fn condswap_fe(a: &mut Fe, b: &mut Fe, mask: u64) {
    for (la, lb) in a.iter_mut().zip(b.iter_mut()) {
        let xorv = (*la ^ *lb) & mask;
        *la ^= xorv;
        *lb ^= xorv;
    }
}

/// Reduce `x` canonically mod 2^255 - 19 and return `u64::MAX` iff `x == 0`,
/// else `0` (constant-time).
fn fe_canon(x: &mut Fe) -> u64 {
    let [x0, x1, x2, x3] = x;
    let mut carry0 = 19u64;
    *x0 = adc0(&mut carry0, *x0);
    *x1 = adc0(&mut carry0, *x1);
    *x2 = adc0(&mut carry0, *x2);
    *x3 = adc0(&mut carry0, *x3);
    fe_propagate(x, carry0);

    let [x0, x1, x2, x3] = x;
    let mut carry: i128 = -19;
    let mut res = 0u64;

    carry = carry.wrapping_add(i128::from(*x0));
    *x0 = carry as u64;
    res |= *x0;
    carry >>= 64;

    carry = carry.wrapping_add(i128::from(*x1));
    *x1 = carry as u64;
    res |= *x1;
    carry >>= 64;

    carry = carry.wrapping_add(i128::from(*x2));
    *x2 = carry as u64;
    res |= *x2;
    carry >>= 64;

    carry = carry.wrapping_add(i128::from(*x3));
    *x3 = carry as u64;
    res |= *x3;

    (u128::from(res).wrapping_sub(1) >> 64) as u64
}

#[inline]
fn ladder_part1(x2: &mut Fe, z2: &mut Fe, x3: &mut Fe, z3: &mut Fe, t1: &mut Fe) {
    *t1 = fe_add(*x2, *z2); // A
    *z2 = fe_sub(*x2, *z2); // B
    *x2 = fe_add(*x3, *z3); // C
    *z3 = fe_sub(*x3, *z3); // D
    *z3 = fe_mul(*t1, *z3); // DA
    *x2 = fe_mul(*z2, *x2); // BC
    *x3 = fe_add(*z3, *x2); // DA + CB
    *z3 = fe_sub(*z3, *x2); // DA - CB
    *t1 = fe_sqr(*t1); // AA
    *z2 = fe_sqr(*z2); // BB
    *x2 = fe_sub(*t1, *z2); // E = AA - BB
    *z2 = fe_mul_small(*x2, X25519_A24); // E * a24
    *z2 = fe_add(*z2, *t1); // E * a24 + AA
}

#[inline]
fn ladder_part2(x2: &mut Fe, z2: &mut Fe, x3: &mut Fe, z3: &mut Fe, t1: &mut Fe, x1: Fe) {
    *z3 = fe_sqr(*z3); // (DA - CB)^2
    *z3 = fe_mul(x1, *z3); // x1 * (DA - CB)^2
    *x3 = fe_sqr(*x3); // (DA + CB)^2
    *z2 = fe_mul(*x2, *z2); // E * (E * a24 + AA)
    *x2 = fe_sub(*t1, *x2); // BB again
    *x2 = fe_mul(*t1, *x2); // AA * BB
}

fn x25519_core(scalar: &[u8; 32], x1_bytes: &[u8; 32]) -> (Fe, Fe) {
    let x1 = fe_swapin(x1_bytes);
    let mut x2: Fe = [1, 0, 0, 0];
    let mut z2: Fe = [0; 4];
    let mut x3: Fe = x1;
    let mut z3: Fe = [1, 0, 0, 0];
    let mut t1: Fe = [0; 4];
    let mut swap = 0u64;

    for i in (0..256usize).rev() {
        let bytei = scalar.get(i >> 3).copied().unwrap_or(0);
        let bit = u64::from((bytei >> (i & 7)) & 1);
        let doswap = 0u64.wrapping_sub(bit);
        let mask = swap ^ doswap;
        condswap_fe(&mut x2, &mut x3, mask);
        condswap_fe(&mut z2, &mut z3, mask);
        swap = doswap;
        ladder_part1(&mut x2, &mut z2, &mut x3, &mut z3, &mut t1);
        ladder_part2(&mut x2, &mut z2, &mut x3, &mut z3, &mut t1, x1);
    }

    condswap_fe(&mut x2, &mut x3, swap);
    condswap_fe(&mut z2, &mut z3, swap);
    (x2, z2)
}

fn verify_p2(
    sig: &[u8; 32],
    challenge: &[u8; 32],
    nonce: &[u8; 32],
    public_key: &[u8; 32],
) -> bool {
    let (other_x, other_z) = x25519_core(challenge, public_key);
    let (mut x2, mut z2) = x25519_core(sig, &X25519_BASE_POINT);
    let mut x3 = other_x;
    let mut z3 = other_z;
    let mut t1 = [0u64; 4];
    let xo2 = fe_swapin(nonce);

    ladder_part1(&mut x2, &mut z2, &mut x3, &mut z3, &mut t1);

    z2 = fe_mul(other_x, z2);
    z2 = fe_mul(other_z, z2);
    z2 = fe_mul(xo2, z2);
    z2 = fe_mul_small(z2, 16);

    z3 = fe_mul(xo2, z3);
    z3 = fe_sub(z3, x3);
    z3 = fe_sqr(z3);
    z3 = fe_sub(z3, z2);

    // Reject if both sides are zero (fe_canon(z2) == u64::MAX) or unequal
    // (fe_canon(z3) == 0 -> !0 == u64::MAX).
    (fe_canon(&mut z2) | !fe_canon(&mut z3)) == 0
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
