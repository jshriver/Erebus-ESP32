//! King + pawn vs king bitbase.
//!
//! Built once, on first use, by retrograde analysis (the algorithm of Stockfish's
//! `bitbase.cpp`, GPL-3.0). 196,608 positions, 24 KB of bits; building takes a few
//! milliseconds on a PC.

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU8, Ordering};

use crate::bitboard::{bit, KING_ATTACKS};
use crate::board::Color;
use crate::prelude::*;

/// stm * pawn square (files a-d, ranks 2-7) * white king * black king.
const MAX_INDEX: usize = 2 * 24 * 64 * 64;

const INVALID: u8 = 0;
const UNKNOWN: u8 = 1;
const DRAW: u8 = 2;
const WIN: u8 = 4;

struct Table(UnsafeCell<[u64; MAX_INDEX / 64]>);
// Written once, before STATE becomes READY; only read afterwards.
unsafe impl Sync for Table {}

static TABLE: Table = Table(UnsafeCell::new([0; MAX_INDEX / 64]));
static STATE: AtomicU8 = AtomicU8::new(0);
const BUILDING: u8 = 1;
const READY: u8 = 2;

#[inline]
fn index(stm_black: bool, bksq: u8, wksq: u8, psq: u8) -> usize {
    wksq as usize
        | (bksq as usize) << 6
        | (stm_black as usize) << 12
        | ((psq & 7) as usize) << 13
        | ((6 - (psq >> 3)) as usize) << 15
}

#[inline]
fn distance(a: u8, b: u8) -> i32 {
    let dr = ((a >> 3) as i32 - (b >> 3) as i32).abs();
    let df = ((a & 7) as i32 - (b & 7) as i32).abs();
    dr.max(df)
}

#[inline]
fn white_pawn_attacks(psq: u8) -> u64 {
    let b = bit(psq);
    ((b << 7) & !crate::bitboard::FILE_H) | ((b << 9) & !crate::bitboard::FILE_A)
}

fn initial(idx: usize) -> u8 {
    let wk = (idx & 0x3F) as u8;
    let bk = ((idx >> 6) & 0x3F) as u8;
    let black = (idx >> 12) & 1 == 1;
    let psq = (((idx >> 13) & 3) as u8) | ((6 - ((idx >> 15) & 7) as u8) << 3);

    if distance(wk, bk) <= 1 || wk == psq || bk == psq || (!black && white_pawn_attacks(psq) & bit(bk) != 0) {
        return INVALID;
    }
    if !black && psq >> 3 == 6 && wk != psq + 8 && (distance(bk, psq + 8) > 1 || distance(wk, psq + 8) == 1) {
        return WIN;
    }
    if black {
        let bk_moves = KING_ATTACKS[bk as usize];
        let guarded = KING_ATTACKS[wk as usize] | white_pawn_attacks(psq);
        if bk_moves & !guarded == 0 || bk_moves & !KING_ATTACKS[wk as usize] & bit(psq) != 0 {
            return DRAW;
        }
    }
    UNKNOWN
}

fn classify(db: &[u8], idx: usize) -> u8 {
    let wk = (idx & 0x3F) as u8;
    let bk = ((idx >> 6) & 0x3F) as u8;
    let black = (idx >> 12) & 1 == 1;
    let psq = (((idx >> 13) & 3) as u8) | ((6 - ((idx >> 15) & 7) as u8) << 3);

    let (good, bad) = if black { (DRAW, WIN) } else { (WIN, DRAW) };
    let mut r = INVALID;
    let mut b = KING_ATTACKS[if black { bk } else { wk } as usize];
    while b != 0 {
        let to = b.trailing_zeros() as u8;
        b &= b - 1;
        r |= if black { db[index(false, to, wk, psq)] } else { db[index(true, bk, to, psq)] };
    }
    if !black {
        if psq >> 3 < 6 {
            r |= db[index(true, bk, wk, psq + 8)];
        }
        if psq >> 3 == 1 && psq + 8 != wk && psq + 8 != bk {
            r |= db[index(true, bk, wk, psq + 16)];
        }
    }
    if r & good != 0 { good } else if r & UNKNOWN != 0 { UNKNOWN } else { bad }
}

fn build() {
    let mut db: Vec<u8> = (0..MAX_INDEX).map(initial).collect();
    loop {
        let mut changed = false;
        for idx in 0..MAX_INDEX {
            if db[idx] == UNKNOWN {
                let r = classify(&db, idx);
                if r != UNKNOWN {
                    db[idx] = r;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    // SAFETY: only the thread that won the BUILDING race gets here, and readers wait
    // for READY.
    let table = unsafe { &mut *TABLE.0.get() };
    for (idx, &r) in db.iter().enumerate() {
        if r == WIN {
            table[idx / 64] |= 1 << (idx % 64);
        }
    }
}

/// Builds the bitbase now (otherwise the first probe does).
pub fn init() {
    if STATE.load(Ordering::Acquire) == READY {
        return;
    }
    if STATE.compare_exchange(0, BUILDING, Ordering::AcqRel, Ordering::Acquire).is_ok() {
        build();
        STATE.store(READY, Ordering::Release);
    } else {
        while STATE.load(Ordering::Acquire) != READY {
            core::hint::spin_loop();
        }
    }
}

/// Is KPK a win for the side with the pawn?
///
/// `strong` owns the pawn; `stm` is the side to move. Any square orientation works.
pub fn is_win(strong: Color, strong_king: u8, pawn: u8, weak_king: u8, stm: Color) -> bool {
    init();
    // Normalise to White having the pawn on files a-d.
    let flip = if strong == Color::White { 0 } else { 56 };
    let (mut sk, mut p, mut wk) = (strong_king ^ flip, pawn ^ flip, weak_king ^ flip);
    if p & 7 > 3 {
        sk ^= 7;
        p ^= 7;
        wk ^= 7;
    }
    let idx = index(stm != strong, wk, sk, p);
    // SAFETY: init() returned, so the table is READY and never written again.
    let table = unsafe { &*TABLE.0.get() };
    table[idx / 64] >> (idx % 64) & 1 == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_results() {
        // Squares are a1 = 0 .. h8 = 63.
        let sq = |s: &str| crate::bitboard::str_to_sq(s).unwrap();
        // Ke6 + Pe5 vs Ke8 wins whoever moves.
        assert!(is_win(Color::White, sq("e6"), sq("e5"), sq("e8"), Color::White));
        assert!(is_win(Color::White, sq("e6"), sq("e5"), sq("e8"), Color::Black));
        // The same with colours swapped, and mirrored to the h-side of the board.
        assert!(is_win(Color::Black, sq("e3"), sq("e4"), sq("e1"), Color::Black));
        assert!(is_win(Color::White, sq("d6"), sq("d5"), sq("d8"), Color::Black));
        // Kd5 + Pd4 vs Kd7: with White to move Black keeps the opposition and draws ...
        assert!(!is_win(Color::White, sq("d5"), sq("d4"), sq("d7"), Color::White));
        // ... and with Black to move White wins (White has the opposition).
        assert!(is_win(Color::White, sq("d5"), sq("d4"), sq("d7"), Color::Black));
        // Rook pawn with the defender in the corner: draw.
        assert!(!is_win(Color::White, sq("a6"), sq("a5"), sq("b8"), Color::White));
        // The pawn is simply taken.
        assert!(!is_win(Color::White, sq("a1"), sq("h2"), sq("g3"), Color::Black));
    }
}
