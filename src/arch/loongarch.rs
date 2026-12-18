// SPDX-License-Identifier: Apache-2.0 OR MIT

/*
LoongArch32 and LoongArch64

Refs:
- LoongArch Reference Manual - Volume 1: Basic Architecture
  https://loongson.github.io/LoongArch-Documentation/LoongArch-Vol1-EN.html

See tests/asm-test/asm/atomic-maybe-uninit for generated assembly.
*/

delegate_size!(delegate_all);

use core::{
    arch::asm,
    mem::{self, MaybeUninit},
    sync::atomic::Ordering,
};

#[cfg(target_arch = "loongarch64")]
#[cfg(any(target_feature = "scq", atomic_maybe_uninit_target_feature = "scq"))]
use crate::utils::{MaybeUninit128, Pair};
use crate::{
    raw::{AtomicCompareExchange, AtomicLoad, AtomicStore, AtomicSwap},
    utils::RegSize,
};

#[cfg(not(all(
    target_arch = "loongarch64",
    any(target_feature = "lam-bh", atomic_maybe_uninit_target_feature = "lam-bh"),
    any(target_feature = "lamcas", atomic_maybe_uninit_target_feature = "lamcas"),
)))]
macro_rules! sll_w {
    ($val:expr, $shift:expr) => {{
        let mut val = $val;
        let shift: RegSize = $shift;
        #[allow(unused_unsafe)]
        // SAFETY: calling SLL.W is safe
        unsafe {
            asm!(
                "sll.w {val}, {val}, {shift}", // val = sign_extend(val << (shift & 31))
                val = inout(reg) val,
                shift = in(reg) shift,
                options(pure, nomem, nostack, preserves_flags),
            );
        }
        val
    }};
    ($val:expr => $out:ty, $shift:expr) => {{
        let out: $out;
        let shift: RegSize = $shift;
        #[allow(unused_unsafe)]
        // SAFETY: calling SLL.W is safe
        unsafe {
            asm!(
                "sll.w {out}, {val}, {shift}", // out = sign_extend(val << (shift & 31))
                out = lateout(reg) out,
                val = in(reg) $val,
                shift = in(reg) shift,
                options(pure, nomem, nostack, preserves_flags),
            );
        }
        out
    }};
}
#[cfg(not(all(
    target_arch = "loongarch64",
    any(target_feature = "lam-bh", atomic_maybe_uninit_target_feature = "lam-bh"),
    any(target_feature = "lamcas", atomic_maybe_uninit_target_feature = "lamcas"),
)))]
#[inline(always)]
fn srl_w(mut val: MaybeUninit<u32>, shift: RegSize) -> MaybeUninit<u32> {
    // SAFETY: calling SRL.W is safe
    unsafe {
        asm!(
            "srl.w {val}, {val}, {shift}", // val = sign_extend(val >> (shift & 31))
            val = inout(reg) val,
            shift = in(reg) shift,
            options(pure, nomem, nostack, preserves_flags),
        );
    }
    val
}
// The generic LoongArch32 target is LA32R, which lacks BEQZ and ANDN.
// https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0/llvm/lib/Target/LoongArch/LoongArchInstrInfo.td#L953-L990
#[cfg(target_arch = "loongarch32")]
macro_rules! beqz {
    ($v:tt, $label:tt) => {
        concat!("beq ", $v, ", $zero, ", $label)
    };
}
#[cfg(target_arch = "loongarch64")]
#[allow(unused_macros)] // unused if AMOs cover all widths
macro_rules! beqz {
    ($v:tt, $label:tt) => {
        concat!("beqz ", $v, ", ", $label)
    };
}
#[cfg(all(target_arch = "loongarch32", not(target_feature = "32s")))]
macro_rules! andn {
    ($out:tt, $a:tt, $b:tt) => {
        concat!("nor ", $out, ", ", $b, ", $zero\nand ", $out, ", ", $a, ", ", $out)
    };
}
#[cfg(any(target_arch = "loongarch64", target_feature = "32s"))]
#[allow(unused_macros)] // unused if AMOs cover all widths
macro_rules! andn {
    ($out:tt, $a:tt, $b:tt) => {
        concat!("andn ", $out, ", ", $a, ", ", $b)
    };
}
#[cfg(target_arch = "loongarch32")]
macro_rules! sign_extend {
    ($val:expr, u32) => {
        $val
    };
}
#[cfg(target_arch = "loongarch64")]
macro_rules! sign_extend {
    ($val:expr, u64) => {
        $val
    };
    ($val:expr, u32) => {{
        let out: MaybeUninit<u64>;
        #[allow(unused_unsafe)]
        // SAFETY: calling SLLI.W is safe
        unsafe {
            asm!(
                "slli.w {out}, {val}, 0", // out = sign_extend(val << 0)
                out = lateout(reg) out,
                val = in(reg) $val,
                options(pure, nomem, nostack, preserves_flags),
            );
        }
        out
    }};
    ($val:expr, u16) => {{
        let out: MaybeUninit<u64>;
        #[allow(unused_unsafe)]
        // SAFETY: calling EXT.W.H is safe
        unsafe {
            asm!(
                concat!("ext.w.h {out}, {val}"), // out = sign_extend(val)
                out = lateout(reg) out,
                val = in(reg) $val,
                options(pure, nomem, nostack, preserves_flags),
            );
        }
        out
    }};
    ($val:expr, u8) => {{
        let out: MaybeUninit<u64>;
        #[allow(unused_unsafe)]
        // SAFETY: calling EXT.W.B is safe
        unsafe {
            asm!(
                concat!("ext.w.b {out}, {val}"), // out = sign_extend(val)
                out = lateout(reg) out,
                val = in(reg) $val,
                options(pure, nomem, nostack, preserves_flags),
            );
        }
        out
    }};
}

// -----------------------------------------------------------------------------
// Register-width or smaller atomics

#[rustfmt::skip]
macro_rules! atomic_load {
    ($ty:ident, $suffix:tt) => {
        delegate_signed!(delegate_all, $ty);
        impl AtomicLoad for $ty {
            #[inline]
            unsafe fn atomic_load(
                src: *const MaybeUninit<Self>,
                order: Ordering,
            ) -> MaybeUninit<Self> {
                debug_assert_atomic_unsafe_precondition!(src, $ty);
                let out: MaybeUninit<Self>;

                // SAFETY: the caller must uphold the safety contract.
                unsafe {
                    macro_rules! atomic_load {
                        ($acquire:tt) => {
                            asm!(
                                concat!("ld.", $suffix, " {out}, {src}, 0"), // atomic { out = sign_extend(*src) }
                                $acquire,                                    // fence
                                src = in(reg) ptr_reg!(src),
                                out = lateout(reg) out,
                                options(nostack, preserves_flags),
                            )
                        };
                    }
                    match order {
                        Ordering::Relaxed => atomic_load!(""),
                        Ordering::Acquire => atomic_load!("dbar 20"),
                        Ordering::SeqCst => atomic_load!("dbar 16"),
                        _ => crate::utils::unreachable_unchecked(),
                    }
                }
                out
            }
        }
    };
}

#[cfg(not(all(
    target_arch = "loongarch64",
    any(target_feature = "lam-bh", atomic_maybe_uninit_target_feature = "lam-bh"),
    not(atomic_maybe_uninit_test_prefer_st_ll_sc_over_amswap),
)))]
#[rustfmt::skip]
macro_rules! atomic_store_st {
    ($ty:ident, $suffix:tt) => {
        impl AtomicStore for $ty {
            #[inline]
            unsafe fn __atomic_store_impl(
                dst: *mut MaybeUninit<Self>,
                val: MaybeUninit<Self>,
                order: Ordering,
            ) {
                debug_assert_atomic_unsafe_precondition!(dst, $ty);

                // SAFETY: the caller must uphold the safety contract.
                unsafe {
                    macro_rules! atomic_store {
                        ($acquire:tt, $release:tt) => {
                            asm!(
                                $release,                                    // fence
                                concat!("st.", $suffix, " {val}, {dst}, 0"), // atomic { *dst = val }
                                $acquire,                                    // fence
                                dst = in(reg) ptr_reg!(dst),
                                val = in(reg) val,
                                options(nostack, preserves_flags),
                            )
                        };
                    }
                    match order {
                        Ordering::Relaxed => atomic_store!("", ""),
                        Ordering::Release => atomic_store!("", "dbar 18"),
                        Ordering::SeqCst => atomic_store!("dbar 16", "dbar 16"),
                        _ => crate::utils::unreachable_unchecked(),
                    }
                }
            }
        }
    };
}

#[cfg(target_arch = "loongarch64")]
#[cfg(any(
    not(atomic_maybe_uninit_test_prefer_st_ll_sc_over_amswap),
    any(target_feature = "lam-bh", atomic_maybe_uninit_target_feature = "lam-bh"),
))]
macro_rules! atomic_store_swap_amswap {
    ($ty:ident, $suffix:tt) => {
        impl AtomicStore for $ty {
            #[inline]
            unsafe fn __atomic_store_impl(
                dst: *mut MaybeUninit<Self>,
                val: MaybeUninit<Self>,
                order: Ordering,
            ) {
                debug_assert_atomic_unsafe_precondition!(dst, $ty);

                // SAFETY: the caller must uphold the safety contract.
                unsafe {
                    match order {
                        Ordering::Relaxed => {
                            asm!(
                                concat!("st.", $suffix, " {val}, {dst}, 0"), // atomic { *dst = val }
                                dst = in(reg) ptr_reg!(dst),
                                val = in(reg) val,
                                options(nostack, preserves_flags),
                            );
                        }
                        Ordering::Release | Ordering::SeqCst => {
                            asm!(
                                concat!("amswap_db.", $suffix, " $zero, {val}, {dst}"), // atomic { _x = *dst; *dst = val; _ = sign_extend(_x) }
                                dst = in(reg) ptr_reg!(dst),
                                val = in(reg) val,
                                options(nostack, preserves_flags),
                            )
                        }
                        _ => crate::utils::unreachable_unchecked(),
                    }
                }
            }
        }
        impl AtomicSwap for $ty {
            #[inline]
            unsafe fn __atomic_swap_impl(
                dst: *mut MaybeUninit<Self>,
                val: MaybeUninit<Self>,
                order: Ordering,
            ) -> MaybeUninit<Self> {
                debug_assert_atomic_unsafe_precondition!(dst, $ty);
                let out: MaybeUninit<Self>;

                // SAFETY: the caller must uphold the safety contract.
                unsafe {
                    macro_rules! swap {
                        ($db:tt) => {
                            asm!(
                                concat!("amswap", $db, ".", $suffix, " {out}, {val}, {dst}"), // atomic { _x = *dst; *dst = val; out = sign_extend(_x) }
                                dst = in(reg) ptr_reg!(dst),
                                val = in(reg) val,
                                out = out(reg) out,
                                options(nostack, preserves_flags),
                            )
                        };
                    }
                    match order {
                        Ordering::Relaxed => swap!(""),
                        // AM*_DB has SeqCst semantics.
                        _ => swap!("_db"),
                    }
                }
                out
            }
        }
    };
}

#[cfg(all(
    target_arch = "loongarch64",
    any(target_feature = "lamcas", atomic_maybe_uninit_target_feature = "lamcas"),
))]
#[rustfmt::skip]
macro_rules! atomic_cas_amcas {
    ($ty:ident, $suffix:tt) => {
        impl AtomicCompareExchange for $ty {
            #[inline]
            unsafe fn __atomic_compare_exchange_impl(
                dst: *mut MaybeUninit<Self>,
                old: MaybeUninit<Self>,
                new: MaybeUninit<Self>,
                success: Ordering,
                failure: Ordering,
            ) -> (MaybeUninit<Self>, bool) {
                debug_assert_atomic_unsafe_precondition!(dst, $ty);
                let mut out: MaybeUninit<Self>;
                let mut r: RegSize;

                // SAFETY: the caller must uphold the safety contract.
                unsafe {
                    macro_rules! cmpxchg {
                        ($db:tt) => {
                            asm!(
                                "move {out}, {old}",                                         // out = old
                                concat!("amcas", $db, ".", $suffix, " {out}, {new}, {dst}"), // atomic { if *dst == out { *dst = new }; out = sign_extend(*dst) }
                                "xor {r}, {out}, {old}",                                     // r = out ^ old
                                "sltui {r}, {r}, 1",                                         // if r < 1 { r = 1 } else { r = 0 }
                                dst = in(reg) ptr_reg!(dst),
                                old = in(reg) sign_extend!(old, $ty),
                                new = in(reg) new,
                                out = out(reg) out,
                                r = lateout(reg) r,
                                options(nostack, preserves_flags),
                            )
                        };
                    }
                    match (success, failure) {
                        (Ordering::Relaxed, Ordering::Relaxed) => cmpxchg!(""),
                        // AM*_DB has SeqCst semantics.
                        _ => cmpxchg!("_db"),
                    }
                    crate::utils::assert_unchecked(r == 0 || r == 1); // may help remove extra test
                }
                (out, r != 0)
            }
        }
    };
}

macro_rules! atomic {
    ($ty:ident, $suffix:tt) => {
        atomic_load!($ty, $suffix);
        #[cfg(any(
            target_arch = "loongarch32",
            atomic_maybe_uninit_test_prefer_st_ll_sc_over_amswap,
        ))]
        atomic_store_st!($ty, $suffix);
        #[cfg(not(any(
            target_arch = "loongarch32",
            atomic_maybe_uninit_test_prefer_st_ll_sc_over_amswap,
        )))]
        atomic_store_swap_amswap!($ty, $suffix);
        #[cfg(any(
            target_arch = "loongarch32",
            atomic_maybe_uninit_test_prefer_st_ll_sc_over_amswap,
        ))]
        impl AtomicSwap for $ty {
            #[inline]
            unsafe fn __atomic_swap_impl(
                dst: *mut MaybeUninit<Self>,
                val: MaybeUninit<Self>,
                _order: Ordering,
            ) -> MaybeUninit<Self> {
                debug_assert_atomic_unsafe_precondition!(dst, $ty);
                let out: MaybeUninit<Self>;

                // SAFETY: the caller must uphold the safety contract.
                unsafe {
                    // successful LL/SC has SeqCst semantics.
                    asm!(
                        "2:", // 'retry:
                            concat!("ll.", $suffix, " {out}, {dst}, 0"),  // atomic { out = sign_extend(*dst); LL = dst }
                            "move {tmp}, {val}",                          // tmp = val
                            concat!("sc.", $suffix, " {tmp}, {dst}, 0"),  // atomic { if LL == dst { *dst = tmp; tmp = 1 } else { tmp = 0 }; LL = None }
                            beqz!("{tmp}", "2b"),                         // if tmp == 0 { jump 'retry }
                        dst = in(reg) ptr_reg!(dst),
                        val = in(reg) val,
                        out = out(reg) out,
                        tmp = out(reg) _,
                        options(nostack, preserves_flags),
                    );
                }
                out
            }
        }
        #[cfg(all(
            target_arch = "loongarch64",
            any(target_feature = "lamcas", atomic_maybe_uninit_target_feature = "lamcas"),
        ))]
        atomic_cas_amcas!($ty, $suffix);
        #[cfg(not(all(
            target_arch = "loongarch64",
            any(target_feature = "lamcas", atomic_maybe_uninit_target_feature = "lamcas"),
        )))]
        impl AtomicCompareExchange for $ty {
            #[inline]
            unsafe fn __atomic_compare_exchange_impl(
                dst: *mut MaybeUninit<Self>,
                old: MaybeUninit<Self>,
                new: MaybeUninit<Self>,
                _success: Ordering,
                failure: Ordering,
            ) -> (MaybeUninit<Self>, bool) {
                debug_assert_atomic_unsafe_precondition!(dst, $ty);
                let mut out: MaybeUninit<Self>;
                let mut r: RegSize;

                // SAFETY: the caller must uphold the safety contract.
                unsafe {
                    macro_rules! cmpxchg {
                        ($failure_fence:tt) => {
                            asm!(
                                "2:", // 'retry:
                                    concat!("ll.", $suffix, " {out}, {dst}, 0"), // atomic { out = sign_extend(*dst); LL = dst }
                                    "bne {out}, {old}, 3f",                      // if out != old { jump 'cmp-fail }
                                    "move {tmp}, {new}",                         // tmp = new
                                    concat!("sc.", $suffix, " {tmp}, {dst}, 0"), // atomic { if LL == dst { *dst = tmp; tmp = 1 } else { tmp = 0 }; LL = None }
                                    beqz!("{tmp}", "2b"),                        // if tmp == 0 { jump 'retry }
                                    "b 4f",                                      // jump 'success
                                "3:", // 'cmp-fail:
                                    $failure_fence,                              // fence
                                    "move {tmp}, $zero",                         // tmp = 0
                                "4:", // 'success:
                                dst = in(reg) ptr_reg!(dst),
                                old = in(reg) sign_extend!(old, $ty),
                                new = in(reg) new,
                                out = out(reg) out,
                                tmp = out(reg) r,
                                options(nostack, preserves_flags),
                            )
                        };
                    }
                    // successful LL/SC has SeqCst semantics, and fence is needed for branch that doesn't call sc.
                    match failure {
                        Ordering::Relaxed => cmpxchg!("dbar 1792"),
                        Ordering::Acquire => cmpxchg!("dbar 20"),
                        // TODO: LLVM uses dbar 20 (Acquire) here, but should it not be dbar 16 (SeqCst)?
                        Ordering::SeqCst => cmpxchg!("dbar 16"),
                        _ => crate::utils::unreachable_unchecked(),
                    }
                    crate::utils::assert_unchecked(r == 0 || r == 1); // may help remove extra test
                }
                (out, r != 0)
            }
        }
    };
}

#[rustfmt::skip]
macro_rules! atomic_sub_word {
    ($ty:ident, $suffix:tt) => {
        atomic_load!($ty, $suffix);
        #[cfg(not(all(
            target_arch = "loongarch64",
            any(target_feature = "lam-bh", atomic_maybe_uninit_target_feature = "lam-bh"),
        )))]
        atomic_store_st!($ty, $suffix);
        #[cfg(all(
            target_arch = "loongarch64",
            any(target_feature = "lam-bh", atomic_maybe_uninit_target_feature = "lam-bh"),
        ))]
        atomic_store_swap_amswap!($ty, $suffix);
        #[cfg(not(all(
            target_arch = "loongarch64",
            any(target_feature = "lam-bh", atomic_maybe_uninit_target_feature = "lam-bh"),
        )))]
        impl AtomicSwap for $ty {
            #[inline]
            unsafe fn __atomic_swap_impl(
                dst: *mut MaybeUninit<Self>,
                val: MaybeUninit<Self>,
                _order: Ordering,
            ) -> MaybeUninit<Self> {
                debug_assert_atomic_unsafe_precondition!(dst, $ty);
                let (dst, shift, mask) = crate::utils::create_sub_word_mask_values(dst);
                let mut out: MaybeUninit<u32>;

                // SAFETY: the caller must uphold the safety contract.
                // successful LL/SC has SeqCst semantics.
                unsafe {
                    // Implement sub-word atomic operations using word-sized LL/SC loop.
                    // See also create_sub_word_mask_values.
                    asm!(
                        "2:", // 'retry:
                            "ll.w {out}, {dst}, 0",            // atomic { out = sign_extend(*dst); LL = dst }
                            andn!("{tmp}", "{out}", "{mask}"), // tmp = out & !mask
                            "or {tmp}, {tmp}, {val}",          // tmp |= val
                            "sc.w {tmp}, {dst}, 0",            // atomic { if LL == dst { *dst = tmp; tmp = 1 } else { tmp = 0 }; LL = None }
                            beqz!("{tmp}", "2b"),              // if tmp == 0 { jump 'retry }
                        dst = in(reg) ptr_reg!(dst),
                        val = in(reg) sll_w!(crate::utils::extend32::$ty::zero(val), shift),
                        out = out(reg) out,
                        mask = in(reg) sll_w!(mask, shift),
                        tmp = out(reg) _,
                        options(nostack, preserves_flags),
                    );
                }
                crate::utils::extend32::$ty::extract(srl_w(out, shift))
            }
        }
        #[cfg(all(
            target_arch = "loongarch64",
            any(target_feature = "lamcas", atomic_maybe_uninit_target_feature = "lamcas"),
        ))]
        atomic_cas_amcas!($ty, $suffix);
        #[cfg(not(all(
            target_arch = "loongarch64",
            any(target_feature = "lamcas", atomic_maybe_uninit_target_feature = "lamcas"),
        )))]
        impl AtomicCompareExchange for $ty {
            #[inline]
            unsafe fn __atomic_compare_exchange_impl(
                dst: *mut MaybeUninit<Self>,
                old: MaybeUninit<Self>,
                new: MaybeUninit<Self>,
                _success: Ordering,
                failure: Ordering,
            ) -> (MaybeUninit<Self>, bool) {
                debug_assert_atomic_unsafe_precondition!(dst, $ty);
                let (dst, shift, mask) = crate::utils::create_sub_word_mask_values(dst);
                let mut out: MaybeUninit<u32>;
                let mut r: RegSize;

                // SAFETY: the caller must uphold the safety contract.
                unsafe {
                    // Implement sub-word atomic operations using word-sized LL/SC loop.
                    // See also create_sub_word_mask_values.
                    macro_rules! cmpxchg {
                        ($failure_fence:tt) => {
                            asm!(
                                "2:", // 'retry:
                                    "ll.w {out}, {dst}, 0",      // atomic { out = sign_extend(*dst); LL = dst }
                                    "and {tmp}, {out}, {mask}",  // tmp = out & mask
                                    "bne {tmp}, {old}, 3f",      // if tmp != old { jump 'cmp-fail }
                                    "xor {tmp}, {tmp}, {out}",   // tmp ^= out
                                    "or {tmp}, {tmp}, {new}",    // tmp |= new
                                    "sc.w {tmp}, {dst}, 0",      // atomic { if LL == dst { *dst = tmp; tmp = 1 } else { tmp = 0 }; LL = None }
                                    beqz!("{tmp}", "2b"),        // if tmp == 0 { jump 'retry }
                                    "b 4f",                      // jump 'success
                                "3:", // 'cmp-fail:
                                    $failure_fence,              // fence
                                    "move {tmp}, $zero",         // tmp = 0
                                "4:", // 'success:
                                dst = in(reg) ptr_reg!(dst),
                                old = in(reg) sll_w!(crate::utils::extend32::$ty::zero(old) => MaybeUninit<RegSize>, shift),
                                new = in(reg) sll_w!(crate::utils::extend32::$ty::zero(new), shift),
                                out = out(reg) out,
                                mask = in(reg) sll_w!(mask, shift),
                                tmp = out(reg) r,
                                options(nostack, preserves_flags),
                            )
                        };
                    }
                    // successful LL/SC has SeqCst semantics, and fence is needed for branch that doesn't call sc.
                    match failure {
                        Ordering::Relaxed => cmpxchg!("dbar 1792"),
                        Ordering::Acquire => cmpxchg!("dbar 20"),
                        // TODO: LLVM uses dbar 20 (Acquire) here, but should it not be dbar 16 (SeqCst)?
                        Ordering::SeqCst => cmpxchg!("dbar 16"),
                        _ => crate::utils::unreachable_unchecked(),
                    }
                    crate::utils::assert_unchecked(r == 0 || r == 1); // may help remove extra test
                }
                (crate::utils::extend32::$ty::extract(srl_w(out, shift)), r != 0)
            }
        }
    };
}

atomic_sub_word!(u8, "b");
atomic_sub_word!(u16, "h");
atomic!(u32, "w");
#[cfg(target_arch = "loongarch64")]
atomic!(u64, "d");

// -----------------------------------------------------------------------------
// 128-bit atomics on LoongArch64

#[cfg(target_arch = "loongarch64")]
#[cfg(any(target_feature = "scq", atomic_maybe_uninit_target_feature = "scq"))]
#[rustfmt::skip]
macro_rules! atomic128 {
    () => {
        delegate_signed!(delegate_all, u128);
        impl AtomicLoad for u128 {
            #[inline]
            unsafe fn atomic_load(
                src: *const MaybeUninit<Self>,
                _order: Ordering,
            ) -> MaybeUninit<Self> {
                debug_assert_atomic_unsafe_precondition!(src, u128);
                let (out_lo, out_hi);

                // SAFETY: the caller must uphold the safety contract,
                // the cfg guarantee that the CPU supports SCQ.
                unsafe {
                    // successful LL/SC has SeqCst semantics.
                    asm!(
                        "2:", // 'retry:
                            "ll.d {out_lo}, {src}, 0",     // atomic { out_lo = *src; LL = src }
                            // prevent reordering of ll.d and ld.d
                            "dbar 20",                     // fence
                            "ld.d {out_hi}, {src}, 8",     // atomic { out_hi = *src.byte_add(8) }
                            // write back to ensure atomicity
                            "move {tmp}, {out_lo}",        // tmp = out_lo
                            "sc.q {tmp}, {out_hi}, {src}", // atomic { if LL == src { *src = tmp:out_hi; lo = 1 } else { lo = 0 }; LL = None }
                            "beqz {tmp}, 2b",              // if tmp == 0 { jump 'retry }
                        src = in(reg) ptr_reg!(src),
                        out_lo = out(reg) out_lo,
                        out_hi = out(reg) out_hi,
                        tmp = out(reg) _,
                        options(nostack, preserves_flags),
                    );
                    MaybeUninit128 { pair: Pair { lo: out_lo, hi: out_hi } }.whole
                }
            }
        }
        impl AtomicStore for u128 {
            #[inline]
            unsafe fn __atomic_store_impl(
                dst: *mut MaybeUninit<Self>,
                val: MaybeUninit<Self>,
                order: Ordering,
            ) {
                // SAFETY: the caller must uphold the safety contract.
                unsafe {
                    <u128 as AtomicSwap>::__atomic_swap_impl(dst, val, order);
                }
            }
        }
        impl AtomicSwap for u128 {
            #[inline]
            unsafe fn __atomic_swap_impl(
                dst: *mut MaybeUninit<Self>,
                val: MaybeUninit<Self>,
                _order: Ordering,
            ) -> MaybeUninit<Self> {
                debug_assert_atomic_unsafe_precondition!(dst, u128);
                let val = MaybeUninit128 { whole: val };
                let (mut prev_lo, mut prev_hi);

                // SAFETY: the caller must uphold the safety contract,
                // the cfg guarantee that the CPU supports SCQ.
                unsafe {
                    // successful LL/SC has SeqCst semantics.
                    asm!(
                        "2:", // 'retry:
                            "ll.d {prev_lo}, {dst}, 0",     // atomic { prev_lo = *dst; LL = dst }
                            // prevent reordering of ll.d and ld.d
                            "dbar 20",                      // fence
                            "ld.d {prev_hi}, {dst}, 8",     // atomic { prev_hi = *dst.byte_add(8) }
                            "move {tmp}, {val_lo}",         // tmp = val_lo
                            "sc.q {tmp}, {val_hi}, {dst}",  // atomic { if LL == dst { *dst = tmp:val_hi; lo = 1 } else { lo = 0 }; LL = None }
                            "beqz {tmp}, 2b",               // if tmp == 0 { jump 'retry }
                        dst = in(reg) ptr_reg!(dst),
                        val_lo = in(reg) val.pair.lo,
                        val_hi = in(reg) val.pair.hi,
                        prev_lo = out(reg) prev_lo,
                        prev_hi = out(reg) prev_hi,
                        tmp = out(reg) _,
                        options(nostack, preserves_flags),
                    );
                    MaybeUninit128 { pair: Pair { lo: prev_lo, hi: prev_hi } }.whole
                }
            }
        }
        impl AtomicCompareExchange for u128 {
            #[inline]
            unsafe fn __atomic_compare_exchange_impl(
                dst: *mut MaybeUninit<Self>,
                old: MaybeUninit<Self>,
                new: MaybeUninit<Self>,
                _success: Ordering,
                _failure: Ordering,
            ) -> (MaybeUninit<Self>, bool) {
                debug_assert_atomic_unsafe_precondition!(dst, u128);
                let old = MaybeUninit128 { whole: old };
                let new = MaybeUninit128 { whole: new };
                let (prev_lo, prev_hi);
                let mut r: RegSize;

                // SAFETY: the caller must uphold the safety contract,
                // the cfg guarantee that the CPU supports SCQ.
                unsafe {
                    // successful LL/SC has SeqCst semantics.
                    asm!(
                        "2:", // 'retry:
                            "ll.d {prev_lo}, {dst}, 0",     // atomic { prev_lo = *dst; LL = dst }
                            // prevent reordering of ll.d and ld.d
                            "dbar 20",                      // fence
                            "ld.d {prev_hi}, {dst}, 8",     // atomic { prev_hi = *dst.byte_add(8) }
                            "bne {prev_lo}, {old_lo}, 3f",  // if prev_lo != old_lo { jump 'cmp-fail }
                            "bne {prev_hi}, {old_hi}, 3f",  // if prev_hi != old_hi { jump 'cmp-fail }
                            "move {tmp}, {new_lo}",         // tmp = new_lo
                            "sc.q {tmp}, {new_hi}, {dst}",  // atomic { if LL == dst { *dst = tmp:new_hi; lo = 1 } else { lo = 0 }; LL = None }
                            "beqz {tmp}, 2b",               // if tmp == 0 { jump 'retry }
                            "b 4f",                         // jump 'success
                        "3:", // 'cmp-fail:
                            // write back to ensure atomicity
                            "move {tmp}, {prev_lo}",        // tmp = prev_lo
                            "sc.q {tmp}, {prev_hi}, {dst}", // atomic { if LL == dst { *dst = tmp:prev_hi; lo = 1 } else { lo = 0 }; LL = None }
                            "beqz {tmp}, 2b",               // if tmp == 0 { jump 'retry }
                            "move {tmp}, $zero",            // tmp = 0
                        "4:", // 'success:
                        dst = in(reg) ptr_reg!(dst),
                        old_lo = in(reg) old.pair.lo,
                        old_hi = in(reg) old.pair.hi,
                        new_lo = in(reg) new.pair.lo,
                        new_hi = in(reg) new.pair.hi,
                        prev_lo = out(reg) prev_lo,
                        prev_hi = out(reg) prev_hi,
                        tmp = out(reg) r,
                        options(nostack, preserves_flags),
                    );
                    crate::utils::assert_unchecked(r == 0 || r == 1); // may help remove extra test
                    (
                        MaybeUninit128 { pair: Pair { lo: prev_lo, hi: prev_hi } }.whole,
                        r != 0
                    )
                }
            }
        }
    };
}

#[cfg(target_arch = "loongarch64")]
#[cfg(any(target_feature = "scq", atomic_maybe_uninit_target_feature = "scq"))]
atomic128!();

// -----------------------------------------------------------------------------
// cfg macros

#[macro_export]
macro_rules! cfg_has_atomic_8 {
    ($($tt:tt)*) => { $($tt)* };
}
#[macro_export]
macro_rules! cfg_no_atomic_8 {
    ($($tt:tt)*) => {};
}
#[macro_export]
macro_rules! cfg_has_atomic_16 {
    ($($tt:tt)*) => { $($tt)* };
}
#[macro_export]
macro_rules! cfg_no_atomic_16 {
    ($($tt:tt)*) => {};
}
#[macro_export]
macro_rules! cfg_has_atomic_32 {
    ($($tt:tt)*) => { $($tt)* };
}
#[macro_export]
macro_rules! cfg_no_atomic_32 {
    ($($tt:tt)*) => {};
}
#[cfg(target_arch = "loongarch64")]
#[macro_export]
macro_rules! cfg_has_atomic_64 {
    ($($tt:tt)*) => { $($tt)* };
}
#[cfg(target_arch = "loongarch64")]
#[macro_export]
macro_rules! cfg_no_atomic_64 {
    ($($tt:tt)*) => {};
}
#[cfg(not(target_arch = "loongarch64"))]
#[macro_export]
macro_rules! cfg_has_atomic_64 {
    ($($tt:tt)*) => {};
}
#[cfg(not(target_arch = "loongarch64"))]
#[macro_export]
macro_rules! cfg_no_atomic_64 {
    ($($tt:tt)*) => { $($tt)* };
}
#[cfg(all(
    target_arch = "loongarch64",
    any(target_feature = "scq", atomic_maybe_uninit_target_feature = "scq")
))]
#[macro_export]
macro_rules! cfg_has_atomic_128 {
    ($($tt:tt)*) => { $($tt)* };
}
#[cfg(all(
    target_arch = "loongarch64",
    any(target_feature = "scq", atomic_maybe_uninit_target_feature = "scq")
))]
#[macro_export]
macro_rules! cfg_no_atomic_128 {
    ($($tt:tt)*) => {};
}
#[cfg(not(all(
    target_arch = "loongarch64",
    any(target_feature = "scq", atomic_maybe_uninit_target_feature = "scq")
)))]
#[macro_export]
macro_rules! cfg_has_atomic_128 {
    ($($tt:tt)*) => {};
}
#[cfg(not(all(
    target_arch = "loongarch64",
    any(target_feature = "scq", atomic_maybe_uninit_target_feature = "scq")
)))]
#[macro_export]
macro_rules! cfg_no_atomic_128 {
    ($($tt:tt)*) => { $($tt)* };
}
#[macro_export]
macro_rules! cfg_has_atomic_cas {
    ($($tt:tt)*) => { $($tt)* };
}
#[macro_export]
macro_rules! cfg_no_atomic_cas {
    ($($tt:tt)*) => {};
}
