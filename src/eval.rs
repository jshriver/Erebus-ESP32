//! Hand-crafted evaluation.
//!
//! The structure and the tuned weights come from Berserk 4.7.0's classical
//! evaluation by Jay Honnold (GPL-3.0, like Erebus); see `eval/weights.rs`. Endgame
//! knowledge (KPK bitbase, scale factors) borrows from Stockfish's classical eval.
//!
//! Terms, all as tapered middlegame / endgame [`Score`]s:
//!
//! * material + piece-square tables (two sets: enemy king on the same / other half)
//! * pawn structure: doubled, isolated, backward, connected, candidate and passed pawns
//! * pieces: mobility, outposts, bishop pair, bad / trapped bishops, rooks on open
//!   files, queen batteries, minor behind pawn
//! * threats: pieces attacking pieces, hanging pieces, safe pawn pushes, queen hits
//! * king safety: shelter, pawn storms, attack units, safe checks, weak squares
//! * passed pawns: king proximity, free path, unstoppable (square rule)
//! * space, material imbalance, complexity, drawish-endgame scaling, tempo
//!
//! The result is in Berserk's internal units, roughly 1.4 to 2 per centipawn.

mod endgame;
mod kpk;
mod weights;

use crate::bitboard::{bit, Bitboard, FILE_A, FILE_B, FILE_G, FILE_H, KING_ATTACKS, KNIGHT_ATTACKS, MAGICS, RANK_1, RANK_3, RANK_6, RANK_8};
use crate::board::{Board, Color};
use crate::prelude::*;
use weights::*;

pub use kpk::init as init_kpk;

/// Output scale of the normal evaluation, in percent (UCI option `EvalScale`, for
/// testing): the search's margins were tuned in different units.
pub static EVAL_SCALE: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(EVAL_SCALE_DEFAULT);
pub const EVAL_SCALE_DEFAULT: i32 = 100;

/// Optional terms, as a bit mask (UCI option `EvalFeatures`, for testing).
pub static FEATURES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(FEATURES_DEFAULT);
pub const FEATURES_DEFAULT: u32 = FEAT_SF_ENDGAMES;
/// Stockfish's endgame evaluations and scale factors.
pub const FEAT_SF_ENDGAMES: u32 = 1;

#[inline(always)]
fn feature(bit: u32) -> bool {
    FEATURES.load(core::sync::atomic::Ordering::Relaxed) & bit != 0
}

pub const INF:        i32 = 1_000_000;
pub const MATE_SCORE: i32 = 900_000;
pub const DRAW_SCORE: i32 = 0;

// ---------------------------------------------------------------------------------------------
// Packed scores
// ---------------------------------------------------------------------------------------------

/// A middlegame and an endgame value packed into one integer (`eg * 65536 + mg`), so
/// that both are summed with a single add.
pub type Score = i32;

#[inline(always)]
pub const fn s(mg: i32, eg: i32) -> Score {
    (eg << 16).wrapping_add(mg)
}

#[inline(always)]
pub const fn mg(s: Score) -> i32 {
    s as u32 as u16 as i16 as i32
}

#[inline(always)]
pub const fn eg(s: Score) -> i32 {
    ((s as u32).wrapping_add(0x8000) >> 16) as u16 as i16 as i32
}

// ---------------------------------------------------------------------------------------------
// Board geometry
// ---------------------------------------------------------------------------------------------

const RANK_2: Bitboard = RANK_1 << 8;
const RANK_4: Bitboard = RANK_1 << 24;
const RANK_5: Bitboard = RANK_1 << 32;
const RANK_7: Bitboard = RANK_1 << 48;
const FILE_C: Bitboard = FILE_A << 2;
const FILE_D: Bitboard = FILE_A << 3;
const FILE_E: Bitboard = FILE_A << 4;
const FILE_F: Bitboard = FILE_A << 5;
const QUEEN_SIDE: Bitboard = FILE_A | FILE_B | FILE_C | FILE_D;
const KING_SIDE: Bitboard = !QUEEN_SIDE;
const DARK_SQUARES: Bitboard = 0xAA55_AA55_AA55_AA55;
const CENTER: Bitboard = (FILE_D | FILE_E) & (RANK_4 | RANK_5);
const CENTER_FILES: Bitboard = (FILE_C | FILE_D | FILE_E | FILE_F) & !(RANK_1 | RANK_8);

const PAWN: usize = 0;
const KNIGHT: usize = 1;
const BISHOP: usize = 2;
const ROOK: usize = 3;
const QUEEN: usize = 4;
const KING: usize = 5;

const WHITE: usize = 0;
const BLACK: usize = 1;

const fn file_mask(f: usize) -> Bitboard {
    FILE_A << f
}

const fn rank_mask(r: usize) -> Bitboard {
    RANK_1 << (8 * r)
}

const fn adjacent_files(f: usize) -> Bitboard {
    (if f > 0 { file_mask(f - 1) } else { 0 }) | (if f < 7 { file_mask(f + 1) } else { 0 })
}

/// All ranks strictly in front of `rank` (0-7, from White's side) as seen by `side`.
const fn forward_ranks(side: usize, rank: usize) -> Bitboard {
    if side == WHITE {
        if rank >= 7 { 0 } else { !0u64 << (8 * (rank + 1)) }
    } else {
        (1u64 << (8 * rank)) - 1
    }
}

#[inline(always)]
const fn north(b: Bitboard) -> Bitboard {
    b << 8
}
#[inline(always)]
const fn south(b: Bitboard) -> Bitboard {
    b >> 8
}
/// One rank towards the enemy (`side` relative).
#[inline(always)]
const fn up(b: Bitboard, side: usize) -> Bitboard {
    if side == WHITE { north(b) } else { south(b) }
}
/// One rank towards our own side.
#[inline(always)]
const fn down(b: Bitboard, side: usize) -> Bitboard {
    if side == WHITE { south(b) } else { north(b) }
}
#[inline(always)]
const fn fill_north(mut b: Bitboard) -> Bitboard {
    b |= b << 8;
    b |= b << 16;
    b | (b << 32)
}
#[inline(always)]
const fn fill_south(mut b: Bitboard) -> Bitboard {
    b |= b >> 8;
    b |= b >> 16;
    b | (b >> 32)
}
#[inline(always)]
const fn pawn_attacks_bb(b: Bitboard, side: usize) -> Bitboard {
    if side == WHITE {
        ((b << 9) & !FILE_A) | ((b << 7) & !FILE_H)
    } else {
        ((b >> 7) & !FILE_A) | ((b >> 9) & !FILE_H)
    }
}
#[inline(always)]
const fn pawn_double_attacks_bb(b: Bitboard, side: usize) -> Bitboard {
    if side == WHITE {
        ((b << 9) & !FILE_A) & ((b << 7) & !FILE_H)
    } else {
        ((b >> 7) & !FILE_A) & ((b >> 9) & !FILE_H)
    }
}

#[inline(always)]
fn popcount(b: Bitboard) -> i32 {
    b.count_ones() as i32
}

#[inline(always)]
fn lsb(b: Bitboard) -> usize {
    b.trailing_zeros() as usize
}

#[inline(always)]
fn msb(b: Bitboard) -> usize {
    63 - b.leading_zeros() as usize
}

#[inline(always)]
const fn file_of(sq: usize) -> usize {
    sq & 7
}

#[inline(always)]
const fn rank_of(sq: usize) -> usize {
    sq >> 3
}

/// Rank as seen by `side`: 0 = own back rank.
#[inline(always)]
const fn relative_rank(side: usize, sq: usize) -> usize {
    if side == WHITE { rank_of(sq) } else { 7 - rank_of(sq) }
}

#[inline(always)]
const fn edge_distance(f: usize) -> usize {
    if f > 3 { 7 - f } else { f }
}

#[inline(always)]
fn distance(a: usize, b: usize) -> i32 {
    let dr = (rank_of(a) as i32 - rank_of(b) as i32).abs();
    let df = (file_of(a) as i32 - file_of(b) as i32).abs();
    dr.max(df)
}

#[inline(always)]
fn knight_attacks(sq: usize) -> Bitboard {
    KNIGHT_ATTACKS[sq]
}
#[inline(always)]
fn king_attacks(sq: usize) -> Bitboard {
    KING_ATTACKS[sq]
}
#[inline(always)]
fn bishop_attacks(sq: usize, occ: Bitboard) -> Bitboard {
    MAGICS.bishop_attacks(sq as u8, occ)
}
#[inline(always)]
fn rook_attacks(sq: usize, occ: Bitboard) -> Bitboard {
    MAGICS.rook_attacks(sq as u8, occ)
}
#[inline(always)]
fn queen_attacks(sq: usize, occ: Bitboard) -> Bitboard {
    MAGICS.queen_attacks(sq as u8, occ)
}

/// Square by name, for the few hand-written patterns.
const fn square(file: u8, rank: u8) -> usize {
    ((rank - b'1') * 8 + (file - b'a')) as usize
}

// ---------------------------------------------------------------------------------------------
// Tables built from the weights
// ---------------------------------------------------------------------------------------------

/// Index into the 32-entry, file-mirrored tables (see `weights.rs`).
const fn psqt_index(side: usize, sq: usize) -> usize {
    (7 - relative_rank(side, sq)) * 4 + edge_distance(file_of(sq))
}

/// `[side][piece][enemy king on the piece's half][square]`: material + PSQT.
static PSQT: [[[[Score; 64]; 2]; 6]; 2] = build_psqt();

const fn build_psqt() -> [[[[Score; 64]; 2]; 6]; 2] {
    let tables: [&[[Score; 32]; 2]; 6] = [&PAWN_PSQT, &KNIGHT_PSQT, &BISHOP_PSQT, &ROOK_PSQT, &QUEEN_PSQT, &KING_PSQT];
    let mut t = [[[[0; 64]; 2]; 6]; 2];
    let mut side = 0;
    while side < 2 {
        let mut pc = 0;
        while pc < 6 {
            let mut half = 0;
            while half < 2 {
                let mut sq = 0;
                while sq < 64 {
                    t[side][pc][half][sq] = tables[pc][half][psqt_index(side, sq)] + MATERIAL_VALUES[pc];
                    sq += 1;
                }
                half += 1;
            }
            pc += 1;
        }
        side += 1;
    }
    t
}

/// `[side][square]` outpost bonuses (zero off relative ranks 4-6).
static KNIGHT_POSTS: [[Score; 64]; 2] = build_posts(&KNIGHT_POST_PSQT);
static BISHOP_POSTS: [[Score; 64]; 2] = build_posts(&BISHOP_POST_PSQT);

const fn build_posts(table: &[Score; 12]) -> [[Score; 64]; 2] {
    let mut t = [[0; 64]; 2];
    let mut side = 0;
    while side < 2 {
        let mut sq = 0;
        while sq < 64 {
            let rr = relative_rank(side, sq);
            if rr >= 3 && rr <= 5 {
                t[side][sq] = table[psqt_index(side, sq) - 8];
            }
            sq += 1;
        }
        side += 1;
    }
    t
}

const SHELTER_STORM_FILES: [[usize; 2]; 8] = [[0, 2], [0, 2], [1, 3], [2, 4], [3, 5], [4, 6], [5, 7], [5, 7]];

// ---------------------------------------------------------------------------------------------
// Phase and scaling
// ---------------------------------------------------------------------------------------------

const MAX_PHASE: i32 = 24;
const PHASE_MULTIPLIERS: [i32; 5] = [0, 1, 1, 2, 4];
const MAX_SCALE: i32 = 128;
const STATIC_MATERIAL_VALUE: [i32; 6] = [100, 565, 565, 705, 1000, 30000];
const WINNING_ENDGAME: i32 = 10_000;
/// Clamp for the normal evaluation, so it never looks like a won endgame.
const EVAL_LIMIT: i32 = 2045;

// ---------------------------------------------------------------------------------------------
// Position access
// ---------------------------------------------------------------------------------------------

struct Pos<'a> {
    b: &'a Board,
    occ: Bitboard,
}

impl Pos<'_> {
    #[inline(always)]
    fn pc(&self, piece: usize, side: usize) -> Bitboard {
        self.b.pieces[side][piece]
    }
    #[inline(always)]
    fn side_bb(&self, side: usize) -> Bitboard {
        self.b.color_bb[side]
    }
    #[inline(always)]
    fn both(&self, piece: usize) -> Bitboard {
        self.b.pieces[0][piece] | self.b.pieces[1][piece]
    }
    #[inline(always)]
    fn count(&self, piece: usize, side: usize) -> i32 {
        popcount(self.b.pieces[side][piece])
    }
    #[inline(always)]
    fn piece_on(&self, sq: usize) -> usize {
        self.b.sq_piece[sq].map(|(p, _)| p as usize).unwrap_or(PAWN)
    }
    #[inline(always)]
    fn stm(&self) -> usize {
        self.b.side as usize
    }
    fn king_sq(&self, side: usize) -> usize {
        lsb(self.pc(KING, side))
    }

    /// Side-to-move pieces pinned to their king.
    fn pinned(&self) -> Bitboard {
        let us = self.stm();
        let them = us ^ 1;
        let ksq = self.king_sq(us);
        let mut snipers = ((self.pc(BISHOP, them) | self.pc(QUEEN, them)) & bishop_attacks(ksq, 0))
            | ((self.pc(ROOK, them) | self.pc(QUEEN, them)) & rook_attacks(ksq, 0));
        let mut pinned = 0;
        while snipers != 0 {
            let s = lsb(snipers);
            snipers &= snipers - 1;
            let blockers = crate::bitboard::between(ksq as u8, s as u8) & self.occ;
            if blockers.count_ones() == 1 {
                pinned |= blockers & self.side_bb(us);
            }
        }
        pinned
    }

    fn phase(&self) -> i32 {
        let mut phase = 0;
        for pt in KNIGHT..=QUEEN {
            phase += PHASE_MULTIPLIERS[pt] * popcount(self.both(pt));
        }
        let phase = phase.min(MAX_PHASE);
        (phase * 128 + MAX_PHASE / 2) / MAX_PHASE
    }

    fn is_ocb(&self) -> bool {
        let non_bishop = self.both(QUEEN) | self.both(ROOK) | self.both(KNIGHT);
        non_bishop == 0
            && self.count(BISHOP, WHITE) == 1
            && self.count(BISHOP, BLACK) == 1
            && popcount(self.both(BISHOP) & DARK_SQUARES) == 1
    }

    /// Scale (out of 128) for the side `ss` that is ahead.
    fn scale(&self, ss: usize) -> i32 {
        if popcount(self.side_bb(ss)) == 2 && (self.pc(KNIGHT, ss) | self.pc(BISHOP, ss)) != 0 {
            return 0;
        }
        if self.is_ocb() {
            return 64;
        }
        let pawns = self.count(PAWN, ss);
        MAX_SCALE - (8 - pawns) * (8 - pawns)
    }

    /// Insufficient material with no pawns: K(minor) v K(minor), KNN v K.
    fn is_material_draw(&self) -> bool {
        if self.both(PAWN) | self.both(ROOK) | self.both(QUEEN) != 0 {
            return false;
        }
        let (wn, wb, bn, bb) =
            (self.count(KNIGHT, WHITE), self.count(BISHOP, WHITE), self.count(KNIGHT, BLACK), self.count(BISHOP, BLACK));
        (wn + wb <= 1 && bn + bb <= 1) || (wb == 0 && bb == 0 && ((wn == 2 && bn == 0) || (bn == 2 && wn == 0)))
    }
}

// ---------------------------------------------------------------------------------------------
// Special endgames (stm-relative results)
// ---------------------------------------------------------------------------------------------

/// Bonus for driving the weak king to the edge and bringing ours close.
fn push(p: &Pos, ss: usize) -> i32 {
    let sk = p.king_sq(ss);
    let wk = p.king_sq(ss ^ 1);
    let mut s = -distance(sk, wk) * 25;
    s -= edge_distance(rank_of(wk)) as i32 * 15;
    s -= edge_distance(file_of(wk)) as i32 * 15;
    s
}

/// KBNK: drive the weak king into a corner the bishop controls.
fn push_kbnk(p: &Pos, ss: usize) -> i32 {
    let sk = p.king_sq(ss);
    let wk = p.king_sq(ss ^ 1);
    let dark = p.pc(BISHOP, ss) & DARK_SQUARES != 0;
    // a1 and h8 are dark, a8 and h1 light.
    let (c1, c2) = if dark { (square(b'a', b'1'), square(b'h', b'8')) } else { (square(b'a', b'8'), square(b'h', b'1')) };
    let to_corner = distance(wk, c1).min(distance(wk, c2));
    let edge = edge_distance(rank_of(wk)).min(edge_distance(file_of(wk))) as i32;
    -distance(sk, wk) * 25 - to_corner * 60 - edge * 20
}

fn static_material(p: &Pos, side: usize) -> i32 {
    (PAWN..=QUEEN).map(|pt| p.count(pt, side) * STATIC_MATERIAL_VALUE[pt]).sum()
}

/// Three pieces on the board: KQK, KRK or KPK.
fn evaluate_kxk(p: &Pos) -> Option<i32> {
    let stm = p.stm();
    if p.both(QUEEN) | p.both(ROOK) != 0 {
        let ss = if p.pc(QUEEN, WHITE) | p.pc(ROOK, WHITE) != 0 { WHITE } else { BLACK };
        let v = WINNING_ENDGAME + push(p, ss);
        return Some(if ss == stm { v } else { -v });
    }
    if p.both(PAWN) != 0 {
        let ss = if p.pc(PAWN, WHITE) != 0 { WHITE } else { BLACK };
        let sk = p.king_sq(ss);
        let wk = p.king_sq(ss ^ 1);
        let pawn = lsb(p.pc(PAWN, ss));
        let side = |c: usize| if c == WHITE { Color::White } else { Color::Black };
        if !kpk::is_win(side(ss), sk as u8, pawn as u8, wk as u8, side(stm)) {
            return Some(0);
        }
        let queen_sq = if ss == WHITE { 56 + file_of(pawn) } else { file_of(pawn) };
        let v = WINNING_ENDGAME - 1000 - 10 * distance(pawn, queen_sq) - distance(sk, queen_sq);
        return Some(if ss == stm { v } else { -v });
    }
    None
}

/// No pawns on the board.
fn evaluate_material_only(p: &Pos) -> i32 {
    let stm = p.stm();
    let (wm, bm) = (static_material(p, WHITE), static_material(p, BLACK));
    let ss = if wm >= bm { WHITE } else { BLACK };
    if wm == 0 || bm == 0 {
        let v = WINNING_ENDGAME + push(p, ss);
        let v = if popcount(p.side_bb(ss)) == 3 && p.count(KNIGHT, ss) == 1 && p.count(BISHOP, ss) == 1 {
            // KBNK mates only in a corner of the bishop's colour (as Stockfish's KBNK).
            WINNING_ENDGAME + push_kbnk(p, ss)
        } else {
            v
        };
        return if ss == stm { v } else { -v };
    }
    let (ssm, wsm) = if ss == WHITE { (wm, bm) } else { (bm, wm) };
    let (ssc, wsc) = (popcount(p.side_bb(ss)), popcount(p.side_bb(ss ^ 1)));
    let diff = ssm - wsm;
    let mut v = diff + push(p, ss);
    if ssc <= wsc + 1 && diff <= STATIC_MATERIAL_VALUE[BISHOP] {
        v /= if ssm >= STATIC_MATERIAL_VALUE[ROOK] + STATIC_MATERIAL_VALUE[BISHOP] { 4 } else { 8 };
    }
    if ss == stm { v } else { -v }
}

// ---------------------------------------------------------------------------------------------
// The evaluation proper
// ---------------------------------------------------------------------------------------------

struct EvalData {
    passed_pawns: Bitboard,
    open_files: Bitboard,
    attacks: [[Bitboard; 6]; 2],
    all_attacks: [Bitboard; 2],
    two_attacks: [Bitboard; 2],
    outposts: [Bitboard; 2],
    mobility_squares: [Bitboard; 2],
    king_sq: [usize; 2],
    king_area: [Bitboard; 2],
    ks_attack_weight: [i32; 2],
    ks_attacker_count: [i32; 2],
    pinned: Bitboard,
}

impl EvalData {
    fn new(p: &Pos) -> Self {
        let wp = p.pc(PAWN, WHITE);
        let bp = p.pc(PAWN, BLACK);
        let wpa = pawn_attacks_bb(wp, WHITE);
        let bpa = pawn_attacks_bb(bp, BLACK);
        let all_pawns = wp | bp;

        let in_the_way_w = (south(p.occ) | RANK_2 | RANK_3) & wp;
        let in_the_way_b = (north(p.occ) | RANK_7 | RANK_6) & bp;

        let king_sq = [p.king_sq(WHITE), p.king_sq(BLACK)];
        let king_area = king_sq.map(|k| {
            let f = file_of(k).clamp(1, 6);
            let r = rank_of(k).clamp(1, 6);
            let c = r * 8 + f;
            king_attacks(c) | bit(c as u8)
        });

        let mut attacks = [[0; 6]; 2];
        attacks[WHITE][PAWN] = wpa;
        attacks[BLACK][PAWN] = bpa;

        EvalData {
            passed_pawns: 0,
            open_files: !(fill_north(all_pawns) | fill_south(all_pawns)),
            attacks,
            all_attacks: [wpa, bpa],
            two_attacks: [pawn_double_attacks_bb(wp, WHITE), pawn_double_attacks_bb(bp, BLACK)],
            outposts: [
                !fill_south(bpa) & (wpa | south(wp | bp)) & (RANK_4 | RANK_5 | RANK_6),
                !fill_north(wpa) & (bpa | north(wp | bp)) & (RANK_5 | RANK_4 | RANK_3),
            ],
            mobility_squares: [!(in_the_way_w | bpa), !(in_the_way_b | wpa)],
            king_sq,
            king_area,
            ks_attack_weight: [0; 2],
            ks_attacker_count: [0; 2],
            pinned: p.pinned(),
        }
    }
}

fn material(p: &Pos, side: usize) -> Score {
    let enemy_king_side = (file_of(p.king_sq(side ^ 1)) > 3) as usize;
    let mut s = 0;
    for pt in PAWN..=KING {
        let mut b = p.pc(pt, side);
        while b != 0 {
            let sq = lsb(b);
            b &= b - 1;
            let same_half = (enemy_king_side == (file_of(sq) > 3) as usize) as usize;
            s += PSQT[side][pt][same_half][sq];
        }
    }
    s
}

fn pawn_eval(p: &Pos, d: &mut EvalData, side: usize) -> Score {
    let mut s = 0;
    let xside = side ^ 1;
    let my_pawns = p.pc(PAWN, side);
    let their_pawns = p.pc(PAWN, xside);
    let mut pawns = my_pawns;

    while pawns != 0 {
        let sq = lsb(pawns);
        pawns &= pawns - 1;
        let bb = bit(sq as u8);

        let f = file_of(sq);
        let r = rank_of(sq);
        let ar = 7 - relative_rank(side, sq);
        let af = edge_distance(f);

        let opposed = their_pawns & file_mask(f) & forward_ranks(side, r);
        let doubled = my_pawns & down(bb, side);
        let neighbors = my_pawns & adjacent_files(f);
        let connected = neighbors & rank_mask(r);
        let defenders = my_pawns & pawn_attacks_bb(bb, xside);
        let levers = their_pawns & pawn_attacks_bb(bb, side);
        let adv = up(bb, side);
        let adv_sq = lsb(adv);
        let forward_levers = their_pawns & pawn_attacks_bb(adv, side);
        let backwards = neighbors & forward_ranks(xside, rank_of(adv_sq)) == 0 && forward_levers != 0;
        let passer_span = forward_ranks(side, r) & (adjacent_files(f) | file_mask(f));
        let anti_passers = their_pawns & passer_span;
        let passed = (anti_passers == 0 || anti_passers == levers) && my_pawns & forward_ranks(side, r) & file_mask(f) == 0;

        s += DEFENDED_PAWN * popcount(defenders);

        if doubled != 0 {
            s += DOUBLED_PAWN;
        }

        if neighbors == 0 {
            s += ISOLATED_PAWN[af] + (opposed == 0) as i32 * OPEN_ISOLATED_PAWN;
        } else if backwards {
            s += BACKWARDS_PAWN;
        } else if defenders | connected != 0 {
            let scalar = 2 + (connected != 0) as i32 - (opposed != 0) as i32;
            s += CONNECTED_PAWN[af][ar] * scalar;

            if !passed {
                let enough_support = anti_passers == forward_levers && popcount(connected) >= popcount(forward_levers);
                if enough_support {
                    s += CANDIDATE_PASSER[ar] + af as i32 * CANDIDATE_EDGE_DISTANCE;
                }
            }
        }

        if passed {
            d.passed_pawns |= bb;
        }
    }
    s
}

fn passer_eval(p: &Pos, d: &EvalData, side: usize) -> Score {
    let mut s = 0;
    let xside = side ^ 1;
    let mut passers = d.passed_pawns & p.pc(PAWN, side);

    while passers != 0 {
        let sq = lsb(passers);
        passers &= passers - 1;
        let bb = bit(sq as u8);
        let f = file_of(sq);
        let r = rank_of(sq);
        let ar = 7 - relative_rank(side, sq);
        let af = edge_distance(f);

        s += PASSED_PAWN[ar] + PASSED_PAWN_EDGE_DISTANCE * af as i32;

        let advance = up(bb, side);
        let adv_sq = lsb(advance);

        if ar <= 4 {
            let my_distance = distance(adv_sq, d.king_sq[side]);
            let their_distance = distance(adv_sq, d.king_sq[xside]);
            s += PASSED_PAWN_KING_PROXIMITY * (their_distance - my_distance).clamp(-4, 4);

            if bb & d.all_attacks[side] == 0 {
                s += PASSED_PAWN_UNSUPPORTED;
            }

            let behind = rook_attacks(sq, p.occ) & file_mask(f) & forward_ranks(xside, r);
            if behind & (p.pc(ROOK, xside) | p.pc(QUEEN, xside)) != 0 {
                s += PASSED_PAWN_ENEMY_SLIDER_BEHIND;
            }

            if p.side_bb(xside) & advance == 0 {
                let pusher = behind & (p.pc(ROOK, side) | p.pc(QUEEN, side)) != 0;
                let adv_two = advance & if pusher { d.all_attacks[side] } else { d.two_attacks[side] };
                let adv_one = if pusher { advance } else { advance & d.all_attacks[side] };
                let adv_pawn_support = advance & d.attacks[side][PAWN];

                let safe_advance = adv_pawn_support != 0
                    || adv_two != 0
                    || d.all_attacks[xside] & advance == 0
                    || adv_one & !d.two_attacks[xside] != 0;
                if safe_advance {
                    s += PASSED_PAWN_ADVANCE_DEFENDED[ar];
                }

                if bb & (FILE_A | FILE_H) != 0
                    && p.pc(BISHOP, xside) | p.pc(ROOK, xside) | p.pc(QUEEN, xside) == 0
                    && p.pc(KNIGHT, xside) != 0
                {
                    s += PASSED_PAWN_OUTSIDE_V_KNIGHT;
                }

                // Pawns only: the square rule.
                let pieces = p.both(KNIGHT) | p.both(BISHOP) | p.both(ROOK) | p.both(QUEEN);
                if pieces == 0 {
                    let promo_sq = if side == WHITE { 56 + f } else { f };
                    if distance(sq, promo_sq).min(5) < distance(d.king_sq[xside], promo_sq) - (p.stm() == xside) as i32 {
                        s += PASSED_PAWN_SQ_RULE;
                    }
                }
            }
        }
    }
    s
}

fn piece_eval(p: &Pos, d: &mut EvalData, pt: usize, side: usize) -> Score {
    let mut s = 0;
    let xside = side ^ 1;
    let enemy_king_area = d.king_area[xside];
    let mob = d.mobility_squares[side];
    let outposts = d.outposts[side];
    let my_pawns = p.pc(PAWN, side);
    let their_pawns = p.pc(PAWN, xside);
    let all_pawns = my_pawns | their_pawns;

    if pt == BISHOP {
        if p.count(BISHOP, side) > 1 {
            s += BISHOP_PAIR;
        }
        let minors_behind_pawns = (p.pc(KNIGHT, side) | p.pc(BISHOP, side)) & down(all_pawns, side);
        s += MINOR_BEHIND_PAWN * popcount(minors_behind_pawns);
    }

    let mut pieces = p.pc(pt, side);
    while pieces != 0 {
        let sq = lsb(pieces);
        pieces &= pieces - 1;
        let bb = bit(sq as u8);

        let movement = match pt {
            KNIGHT => {
                let m = knight_attacks(sq);
                s += KNIGHT_MOBILITIES[popcount(m & mob) as usize];
                m
            }
            BISHOP => {
                let m = bishop_attacks(sq, p.occ ^ p.both(QUEEN));
                s += BISHOP_MOBILITIES[popcount(m & mob) as usize];
                m
            }
            ROOK => {
                let m = rook_attacks(sq, p.occ ^ p.pc(ROOK, side) ^ p.both(QUEEN));
                s += ROOK_MOBILITIES[popcount(m & mob) as usize];
                m
            }
            QUEEN => {
                let m = queen_attacks(sq, p.occ);
                s += QUEEN_MOBILITIES[popcount(m & mob) as usize];
                m
            }
            _ => {
                let m = king_attacks(sq) & !enemy_king_area;
                let moves = popcount(m & !d.all_attacks[xside] & !p.side_bb(side));
                s += KING_MOBILITIES[moves as usize];
                m
            }
        };

        d.two_attacks[side] |= movement & d.all_attacks[side];
        d.attacks[side][pt] |= movement;
        d.all_attacks[side] |= movement;

        if movement & enemy_king_area != 0 {
            d.ks_attack_weight[side] += KS_ATTACKER_WEIGHTS[pt];
            d.ks_attacker_count[side] += 1;
        }

        match pt {
            KNIGHT => {
                if outposts & bb != 0 {
                    s += KNIGHT_POSTS[side][sq];
                } else if movement & outposts != 0 {
                    s += KNIGHT_OUTPOST_REACHABLE;
                }
            }
            BISHOP => {
                let bishop_squares = if bb & DARK_SQUARES != 0 { DARK_SQUARES } else { !DARK_SQUARES };
                let in_the_way = my_pawns & bishop_squares;
                let blocked = down(p.occ, side) & my_pawns & !(FILE_A | FILE_B | FILE_G | FILE_H);
                s += BAD_BISHOP_PAWNS * (popcount(in_the_way) * popcount(blocked));

                if CENTER & bb == 0 && popcount(CENTER & bishop_attacks(sq, all_pawns)) > 1 {
                    s += DRAGON_BISHOP;
                }

                if outposts & bb != 0 {
                    s += BISHOP_POSTS[side][sq];
                } else if movement & outposts != 0 {
                    s += BISHOP_OUTPOST_REACHABLE;
                }

                let has = |file: u8, rank: u8| their_pawns & bit(square(file, rank) as u8) != 0;
                let trapped = if side == WHITE {
                    ((sq == square(b'a', b'7') || sq == square(b'b', b'8')) && has(b'b', b'6') && has(b'c', b'7'))
                        || ((sq == square(b'h', b'7') || sq == square(b'g', b'8')) && has(b'f', b'7') && has(b'g', b'6'))
                } else {
                    ((sq == square(b'a', b'2') || sq == square(b'b', b'1')) && has(b'b', b'3') && has(b'c', b'2'))
                        || ((sq == square(b'h', b'2') || sq == square(b'g', b'1')) && has(b'g', b'3') && has(b'f', b'2'))
                };
                if trapped {
                    s += BISHOP_TRAPPED;
                }
            }
            ROOK => {
                let open_files = 8 - popcount(fill_north(all_pawns) & RANK_8);
                s += ROOK_OPEN_FILE_OFFSET * open_files;

                let file = file_mask(file_of(sq));
                if file & my_pawns == 0 {
                    if file & their_pawns == 0 {
                        s += ROOK_OPEN_FILE;
                    } else if movement & forward_ranks(side, rank_of(sq)) & their_pawns & d.attacks[xside][PAWN] == 0 {
                        s += ROOK_SEMI_OPEN;
                    }
                }

                if movement & d.open_files != 0 {
                    s += ROOK_TO_OPEN;
                }

                let k = d.king_sq[side];
                let trapped = if side == WHITE {
                    ((sq == square(b'a', b'1') || sq == square(b'a', b'2') || sq == square(b'b', b'1'))
                        && (k == square(b'c', b'1') || k == square(b'b', b'1')))
                        || ((sq == square(b'h', b'1') || sq == square(b'h', b'2') || sq == square(b'g', b'1'))
                            && (k == square(b'f', b'1') || k == square(b'g', b'1')))
                } else {
                    ((sq == square(b'a', b'8') || sq == square(b'a', b'7') || sq == square(b'b', b'8'))
                        && (k == square(b'b', b'8') || k == square(b'c', b'8')))
                        || ((sq == square(b'h', b'8') || sq == square(b'h', b'7') || sq == square(b'g', b'8'))
                            && (k == square(b'f', b'8') || k == square(b'g', b'8')))
                };
                if trapped {
                    s += ROOK_TRAPPED;
                }
            }
            QUEEN => {
                let file = file_mask(file_of(sq));
                if file & p.pc(ROOK, xside) != 0 {
                    s += QUEEN_OPPOSITE_ROOK;
                }
                if file & forward_ranks(side, rank_of(sq)) & p.pc(ROOK, side) != 0 && file & my_pawns == 0 {
                    s += QUEEN_ROOK_BATTERY;
                }
            }
            _ => {}
        }
    }
    s
}


fn threats(p: &Pos, d: &EvalData, side: usize) -> Score {
    let mut s = 0;
    let xside = side ^ 1;

    let covered = d.attacks[xside][PAWN] | (d.two_attacks[xside] & !d.two_attacks[side]);
    let non_pawn_enemies = p.side_bb(xside) & !p.pc(PAWN, xside);
    let weak = !covered & d.all_attacks[side];

    for pt in KNIGHT..=ROOK {
        let mut t = p.side_bb(xside) & d.attacks[side][pt];
        t &= if pt == ROOK { weak } else { non_pawn_enemies | weak };
        while t != 0 {
            let attacked = p.piece_on(lsb(t));
            t &= t - 1;
            s += match pt {
                KNIGHT => KNIGHT_THREATS[attacked],
                BISHOP => BISHOP_THREATS[attacked],
                _ => ROOK_THREATS[attacked],
            };
        }
    }

    if weak & d.attacks[side][KING] & p.side_bb(xside) != 0 {
        s += KING_THREAT;
    }

    s += PAWN_THREAT * popcount(non_pawn_enemies & d.attacks[side][PAWN]);
    s += HANGING_THREAT * popcount(p.side_bb(xside) & !d.all_attacks[xside] & d.all_attacks[side]);

    let mut pushes = !p.occ & up(p.pc(PAWN, side), side);
    let third = if side == WHITE { RANK_3 } else { RANK_6 };
    pushes |= !p.occ & up(pushes & third, side);
    pushes &= d.all_attacks[side] | !d.all_attacks[xside];
    let push_attacks = pawn_attacks_bb(pushes, side) & non_pawn_enemies;
    s += PAWN_PUSH_THREAT * popcount(push_attacks) + PAWN_PUSH_THREAT_PINNED * popcount(push_attacks & d.pinned);

    if p.pc(QUEEN, xside) != 0 {
        let q = lsb(p.pc(QUEEN, xside));
        let not_ours = !p.pc(PAWN, side) & !covered;
        let knight_hits = knight_attacks(q) & d.attacks[side][KNIGHT] & not_ours;
        let bishop_hits = bishop_attacks(q, p.occ) & d.attacks[side][BISHOP] & not_ours & d.two_attacks[side];
        let rook_hits = rook_attacks(q, p.occ) & d.attacks[side][ROOK] & not_ours & d.two_attacks[side];
        s += KNIGHT_CHECK_QUEEN * popcount(knight_hits)
            + BISHOP_CHECK_QUEEN * popcount(bishop_hits)
            + ROOK_CHECK_QUEEN * popcount(rook_hits);
    }
    s
}

fn king_safety(p: &Pos, d: &EvalData, side: usize) -> Score {
    let mut s = 0;
    let mut shelter = 0;
    let xside = side ^ 1;
    let ksq = d.king_sq[side];
    let behind_king = forward_ranks(xside, rank_of(ksq));

    let our_pawns = p.pc(PAWN, side) & !d.attacks[xside][PAWN] & !behind_king;
    let their_pawns = p.pc(PAWN, xside) & !behind_king;

    // Our most backward / their most advanced pawn on a file, as 7 - relative rank.
    let rank_code = |b: Bitboard| -> usize {
        if b == 0 {
            0
        } else if side == WHITE {
            7 - rank_of(lsb(b))
        } else {
            rank_of(msb(b))
        }
    };

    let [lo, hi] = SHELTER_STORM_FILES[file_of(ksq)];
    for file in lo..=hi {
        let af = edge_distance(file);
        let pawn_rank = rank_code(our_pawns & file_mask(file));
        shelter += PAWN_SHELTER[af][pawn_rank];

        let their_rank = rank_code(their_pawns & file_mask(file));
        if pawn_rank != 0 && pawn_rank == their_rank + 1 {
            shelter += BLOCKED_PAWN_STORM[their_rank];
        } else {
            shelter += PAWN_STORM[af][their_rank];
        }
    }

    let rights = if side == WHITE { p.b.castling & 0x3 } else { p.b.castling & 0xC };
    shelter += CAN_CASTLE * rights.count_ones() as i32;

    let king_area = d.king_area[side];
    let weak = d.all_attacks[xside]
        & !d.two_attacks[side]
        & (!d.all_attacks[side] | d.attacks[side][QUEEN] | d.attacks[side][KING]);
    let vulnerable = (!d.all_attacks[side] | (weak & d.two_attacks[xside])) & !p.side_bb(xside);

    let knight_checks = knight_attacks(ksq) & d.attacks[xside][KNIGHT] & !p.side_bb(xside);
    let bishop_checks = bishop_attacks(ksq, p.occ) & d.attacks[xside][BISHOP] & !p.side_bb(xside);
    let rook_checks = rook_attacks(ksq, p.occ) & d.attacks[xside][ROOK] & !p.side_bb(xside);
    let queen_checks = queen_attacks(ksq, p.occ) & d.attacks[xside][QUEEN] & !p.side_bb(xside);

    let unsafe_checks = popcount((knight_checks | bishop_checks | rook_checks) & !vulnerable);

    let danger = d.ks_attack_weight[xside] * d.ks_attacker_count[xside]
        + KS_KNIGHT_CHECK * popcount(knight_checks & vulnerable)
        + KS_BISHOP_CHECK * popcount(bishop_checks & vulnerable)
        + KS_ROOK_CHECK * popcount(rook_checks & vulnerable)
        + KS_QUEEN_CHECK * popcount(queen_checks & vulnerable)
        + KS_UNSAFE_CHECK * unsafe_checks
        + KS_WEAK_SQS * popcount(weak & king_area)
        + KS_PINNED * popcount(d.pinned & p.side_bb(side))
        + KS_ENEMY_QUEEN * (p.pc(QUEEN, xside) == 0) as i32
        + KS_KNIGHT_DEFENSE * (d.attacks[side][KNIGHT] & king_area != 0) as i32;

    if danger > 0 {
        s += self::s(-danger * danger / 1024, -danger / 32);
    }

    s + shelter
}

fn space(p: &Pos, d: &EvalData, side: usize) -> Score {
    let xside = side ^ 1;
    let mut space = down(p.pc(PAWN, side), side);
    space |= down(space, side) | down(down(space, side), side);
    space &= !(p.pc(PAWN, side) | d.attacks[xside][PAWN] | (d.two_attacks[xside] & !d.two_attacks[side]));
    space &= CENTER_FILES;

    let pieces = popcount(p.side_bb(side));
    // Files a-d only, as in Berserk (the weight was tuned with it).
    let open_files = 8 - popcount(fill_north(p.both(PAWN)) & (0xF << 56));
    let w = (pieces - open_files).max(0);
    let scalar = popcount(space) * w * w;
    s(SPACE * scalar / 1024, 0)
}

fn imbalance(p: &Pos, side: usize) -> Score {
    let xside = side ^ 1;
    let mut s = 0;
    for i in KNIGHT..KING {
        let ours = p.count(i, side);
        if ours == 0 {
            continue;
        }
        for j in PAWN..i {
            s += IMBALANCE[i][j] * ours * p.count(j, xside);
        }
    }
    s
}

fn complexity(p: &Pos, eg_value: i32) -> Score {
    let sign = eg_value.signum();
    if sign == 0 {
        return 0;
    }
    let all_pawns = p.both(PAWN);
    let pawns = popcount(all_pawns);
    let both_sides = (all_pawns & QUEEN_SIDE != 0 && all_pawns & KING_SIDE != 0) as i32;
    let c = pawns * COMPLEXITY_PAWNS + both_sides * COMPLEXITY_PAWNS_BOTH_SIDES + COMPLEXITY_OFFSET;
    s(0, sign * c.max(-eg_value.abs()))
}

// ---------------------------------------------------------------------------------------------
// Pawn cache
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct PawnEntry {
    white: Bitboard,
    black: Bitboard,
    passed: Bitboard,
    score: Score,
}

/// Per-thread cache of pawn-structure scores (they depend on the pawns only).
pub struct PawnCache {
    entries: Box<[PawnEntry]>,
}

const PAWN_CACHE_SIZE: usize = 1 << 12;

impl Default for PawnCache {
    fn default() -> Self {
        Self::new()
    }
}

impl PawnCache {
    pub fn new() -> Self {
        // An all-zero entry matches only "no pawns", which `evaluate` never looks up.
        PawnCache { entries: vec![PawnEntry::default(); PAWN_CACHE_SIZE].into_boxed_slice() }
    }

    #[inline]
    fn slot(white: Bitboard, black: Bitboard) -> usize {
        let h = white.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ black.wrapping_mul(0xC2B2_AE3D_27D4_EB4F).rotate_left(31);
        (h.wrapping_mul(0xFF51_AFD7_ED55_8CCD) >> (64 - 12)) as usize
    }
}

fn pawn_structure(p: &Pos, d: &mut EvalData, cache: Option<&mut PawnCache>) -> Score {
    let (white, black) = (p.pc(PAWN, WHITE), p.pc(PAWN, BLACK));
    let Some(cache) = cache else {
        return pawn_eval(p, d, WHITE) - pawn_eval(p, d, BLACK);
    };
    let e = &mut cache.entries[PawnCache::slot(white, black)];
    if e.white == white && e.black == black {
        d.passed_pawns = e.passed;
        return e.score;
    }
    let score = pawn_eval(p, d, WHITE) - pawn_eval(p, d, BLACK);
    *e = PawnEntry { white, black, passed: d.passed_pawns, score };
    score
}

/// Static evaluation from the side to move's point of view.
pub fn evaluate(board: &Board) -> i32 {
    evaluate_impl(board, None)
}

/// [`evaluate`] with a pawn cache: the same result, faster.
pub fn evaluate_cached(board: &Board, cache: &mut PawnCache) -> i32 {
    evaluate_impl(board, Some(cache))
}

fn evaluate_impl(board: &Board, cache: Option<&mut PawnCache>) -> i32 {
    let p = Pos { b: board, occ: board.occupied() };

    if p.is_material_draw() {
        return 0;
    }
    if popcount(p.occ) == 3 {
        if let Some(v) = evaluate_kxk(&p) {
            return v;
        }
    } else if p.both(PAWN) == 0 {
        return evaluate_material_only(&p);
    }
    let sf_endgames = feature(FEAT_SF_ENDGAMES);
    if sf_endgames {
        if let Some(v) = endgame::evaluate_special(&p) {
            return v;
        }
    }

    let mut d = EvalData::new(&p);

    let mut sc = material(&p, WHITE) - material(&p, BLACK);
    sc += pawn_structure(&p, &mut d, cache);
    sc += imbalance(&p, WHITE) - imbalance(&p, BLACK);

    if (mg(sc) + eg(sc)).abs() / 2 < 1024 {
        for pt in KNIGHT..=KING {
            sc += piece_eval(&p, &mut d, pt, WHITE);
            sc -= piece_eval(&p, &mut d, pt, BLACK);
        }
        sc += passer_eval(&p, &d, WHITE) - passer_eval(&p, &d, BLACK);
        sc += threats(&p, &d, WHITE) - threats(&p, &d, BLACK);
        sc += king_safety(&p, &d, WHITE) - king_safety(&p, &d, BLACK);
        sc += space(&p, &d, WHITE) - space(&p, &d, BLACK);
    }

    sc += complexity(&p, eg(sc));

    let phase = p.phase();
    let mut res = (phase * mg(sc) + (128 - phase) * eg(sc)) / 128;
    let strong = if res >= 0 { WHITE } else { BLACK };
    res = res * p.scale(strong) / MAX_SCALE;
    if sf_endgames {
        let sf = endgame::scale_factor(&p, strong);
        if sf != endgame::NORMAL {
            res = res * sf / endgame::NORMAL;
        }
    }

    let stm_res = if board.side == Color::White { res } else { -res };
    let v = (TEMPO + stm_res) * EVAL_SCALE.load(core::sync::atomic::Ordering::Relaxed) / 100;
    v.clamp(-EVAL_LIMIT, EVAL_LIMIT)
}

/// Term-by-term breakdown of the evaluation (White's point of view), for the `eval`
/// command. Special endgames are reported as such.
pub fn trace(board: &Board) -> String {
    use core::fmt::Write as _;
    let p = Pos { b: board, occ: board.occupied() };
    let mut out = String::new();
    let special = p.is_material_draw()
        || (popcount(p.occ) == 3 && evaluate_kxk(&p).is_some())
        || (popcount(p.occ) != 3 && p.both(PAWN) == 0)
        || (feature(FEAT_SF_ENDGAMES) && endgame::evaluate_special(&p).is_some());
    if special {
        let _ = writeln!(out, "special endgame evaluation");
    } else {
        let mut d = EvalData::new(&p);
        let cp = |v: i32| v as f64 / 100.0;
        let mut rows: Vec<(&str, Score, Score)> = Vec::new();
        rows.push(("Material+PSQT", material(&p, WHITE), material(&p, BLACK)));
        rows.push(("Pawns", pawn_eval(&p, &mut d, WHITE), pawn_eval(&p, &mut d, BLACK)));
        rows.push(("Imbalance", imbalance(&p, WHITE), imbalance(&p, BLACK)));
        let names = ["", "Knights", "Bishops", "Rooks", "Queens", "King mobility"];
        for pt in KNIGHT..=KING {
            let w = piece_eval(&p, &mut d, pt, WHITE);
            let b = piece_eval(&p, &mut d, pt, BLACK);
            rows.push((names[pt], w, b));
        }
        rows.push(("Passed pawns", passer_eval(&p, &d, WHITE), passer_eval(&p, &d, BLACK)));
        rows.push(("Threats", threats(&p, &d, WHITE), threats(&p, &d, BLACK)));
        rows.push(("King safety", king_safety(&p, &d, WHITE), king_safety(&p, &d, BLACK)));
        rows.push(("Space", space(&p, &d, WHITE), space(&p, &d, BLACK)));
        let _ = writeln!(out, "      Term     |    White    |    Black    |    Total");
        let _ = writeln!(out, "               |   MG    EG  |   MG    EG  |   MG    EG");
        let _ = writeln!(out, "---------------+-------------+-------------+------------");
        let mut sum = 0;
        for (name, w, b) in rows {
            let t = w - b;
            sum += t;
            let _ = writeln!(
                out,
                "{name:>14} | {:5.2} {:5.2} | {:5.2} {:5.2} | {:5.2} {:5.2}",
                cp(mg(w)), cp(eg(w)), cp(mg(b)), cp(eg(b)), cp(mg(t)), cp(eg(t))
            );
        }
        let c = complexity(&p, eg(sum));
        let _ = writeln!(out, "{:>14} |             |             | {:5.2} {:5.2}", "Complexity", cp(mg(c)), cp(eg(c)));
        sum += c;
        let _ = writeln!(out, "---------------+-------------+-------------+------------");
        let _ = writeln!(out, "{:>14} |             |             | {:5.2} {:5.2}", "Total", cp(mg(sum)), cp(eg(sum)));
        let phase = p.phase();
        let res = (phase * mg(sum) + (128 - phase) * eg(sum)) / 128;
        let strong = if res >= 0 { WHITE } else { BLACK };
        let _ = writeln!(out, "phase {phase}/128, scale {}/128 for {}", p.scale(strong), if strong == WHITE { "White" } else { "Black" });
        if feature(FEAT_SF_ENDGAMES) {
            let _ = writeln!(out, "endgame scale factor {}/64", endgame::scale_factor(&p, strong));
        }
    }
    let v = evaluate(board);
    let white = if board.side == Color::White { v } else { -v };
    let _ = writeln!(out, "final (with tempo, side to move): {v}; White's view: {white}");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_fen(fen: &str) -> i32 {
        evaluate(&Board::from_fen(fen).unwrap())
    }

    /// Swap colours and flip the board vertically.
    fn colour_flip(fen: &str) -> String {
        let parts: Vec<&str> = fen.split_whitespace().collect();
        let board: String = parts[0]
            .split('/')
            .rev()
            .map(|rank| {
                rank.chars()
                    .map(|c| if c.is_ascii_uppercase() { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("/");
        let side = if parts[1] == "w" { "b" } else { "w" };
        let castling: String = if parts[2] == "-" {
            "-".into()
        } else {
            let mut c: Vec<char> = parts[2]
                .chars()
                .map(|c| if c.is_ascii_uppercase() { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() })
                .collect();
            c.sort_by_key(|c| (c.is_ascii_lowercase(), *c));
            c.into_iter().collect()
        };
        format!("{board} {side} {castling} - 0 1")
    }

    const FENS: &[&str] = &[
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
        "r1bq1rk1/pp2bppp/2n1pn2/3p4/2PP4/2N1PN2/PP3PPP/R2QKB1R w KQ - 0 8",
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R b KQkq - 0 1",
        "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
        "r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/3P1N2/PPP2PPP/RNBQK2R w KQkq - 4 5",
        "6k1/5pp1/7p/8/3B4/8/5PPP/6K1 w - - 0 1",
        "8/8/4k3/8/3PK3/8/8/8 w - - 0 1",
        "2r3k1/1q3ppp/p3p3/1p1nP3/3P4/P2Q1N2/1P3PPP/2R3K1 b - - 0 24",
        "r4rk1/1b2qppp/p1n1pn2/1p6/3P4/P1NBPN2/1P3PPP/R2Q1RK1 w - - 0 14",
    ];

    #[test]
    fn colour_flip_is_exact() {
        for fen in FENS {
            assert_eq!(eval_fen(fen), eval_fen(&colour_flip(fen)), "{fen}");
        }
    }

    #[test]
    fn startpos_is_tempo() {
        assert_eq!(eval_fen(FENS[0]), TEMPO);
    }

    #[test]
    fn score_packing() {
        for (a, b) in [(0, 0), (1, -1), (-1, 1), (-1894, -1387), (325, 1596), (-32000, 32000)] {
            let x = s(a, b);
            assert_eq!((mg(x), eg(x)), (a, b));
            let y = x * 3 - s(a, b) * 2;
            assert_eq!((mg(y), eg(y)), (a, b));
        }
    }

    #[test]
    fn material_draws_and_kxk() {
        assert_eq!(eval_fen("8/8/4k3/8/8/3NK3/8/8 w - - 0 1"), 0);
        assert_eq!(eval_fen("8/8/4k3/8/8/2BBK3/8/8 w - - 0 1") > 5000, true, "KBBK is a win");
        assert!(eval_fen("8/8/4k3/8/8/3QK3/8/8 w - - 0 1") > 9000);
        assert!(eval_fen("8/8/4k3/8/8/3QK3/8/8 b - - 0 1") < -9000);
        // KPK: Kd5 + Pd4 vs Kd7, White to move is a draw; Black to move a win.
        assert_eq!(eval_fen("8/3k4/8/3K4/3P4/8/8/8 w - - 0 1"), 0);
        assert!(eval_fen("8/3k4/8/3K4/3P4/8/8/8 b - - 0 1") < -8000);
    }

    /// Positions from random games: the pawn cache changes nothing, and the eval stays
    /// colour-symmetric with every experimental feature on.
    #[test]
    fn cache_and_features_are_consistent() {
        use crate::movegen::MoveGen;
        use crate::moves::MoveList;
        let mut rng = 0x2545_F491_4F6C_DD1Du64;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let mut cache = PawnCache::new();
        let mut checked = 0;
        for game in 0..40 {
            let mut b = Board::from_fen(FENS[game % FENS.len()]).unwrap();
            for _ in 0..120 {
                let mut l = MoveList::new();
                MoveGen::generate_all(&b, &mut l);
                if l.is_empty() {
                    break;
                }
                if !b.in_check() {
                    let fen = b.to_fen();
                    let flipped = Board::from_fen(&colour_flip(&fen)).unwrap();
                    for features in [0, u32::MAX] {
                        FEATURES.store(features, core::sync::atomic::Ordering::Relaxed);
                        let plain = evaluate(&b);
                        assert_eq!(plain, evaluate_cached(&b, &mut cache), "cache: {fen}");
                        assert_eq!(plain, evaluate(&flipped), "flip (features {features}): {fen}");
                    }
                    FEATURES.store(FEATURES_DEFAULT, core::sync::atomic::Ordering::Relaxed);
                    checked += 1;
                }
                b.make_move(l[(next() % l.len() as u64) as usize]);
            }
        }
        assert!(checked > 2000);
    }

    #[test]
    fn up_a_queen_is_winning() {
        assert!(eval_fen("rnb1kbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1") > 800);
    }
}
