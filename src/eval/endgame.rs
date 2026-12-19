//! Endgame knowledge from Stockfish 16's classical evaluation (`endgame.cpp`,
//! `material.cpp`; GPL-3.0): exact evaluations for a few material signatures and
//! scale factors that recognise drawn or drawish endings.
//!
//! Scale factors are out of [`NORMAL`] (64): 0 is a dead draw, 128 doubles the score.

use super::*;

pub const NORMAL: i32 = 64;
const DRAW: i32 = 0;
const MAX: i32 = 128;

// Stockfish values, used by the formulas below (its units are close to ours).
const PAWN_EG: i32 = 208;
const ROOK_EG: i32 = 1380;
const QUEEN_EG: i32 = 2682;
const KNIGHT_MG: i32 = 781;
const BISHOP_MG: i32 = 825;
const ROOK_MG: i32 = 1276;
const QUEEN_MG: i32 = 2538;

/// Non-pawn material in Stockfish middlegame units.
fn npm(p: &Pos, side: usize) -> i32 {
    p.count(KNIGHT, side) * KNIGHT_MG + p.count(BISHOP, side) * BISHOP_MG + p.count(ROOK, side) * ROOK_MG + p.count(QUEEN, side) * QUEEN_MG
}

#[inline]
fn opposite_colors(a: usize, b: usize) -> bool {
    ((rank_of(a) + file_of(a) + rank_of(b) + file_of(b)) & 1) == 1
}

#[inline]
fn push_to_edge(s: usize) -> i32 {
    let rd = edge_distance(rank_of(s)) as i32;
    let fd = edge_distance(file_of(s)) as i32;
    90 - (7 * fd * fd / 2 + 7 * rd * rd / 2)
}

#[inline]
fn push_close(a: usize, b: usize) -> i32 {
    140 - 20 * distance(a, b)
}

#[inline]
fn forward_file_bb(side: usize, s: usize) -> Bitboard {
    file_mask(file_of(s)) & forward_ranks(side, rank_of(s))
}

#[inline]
fn passed_pawn_span(side: usize, s: usize) -> Bitboard {
    forward_ranks(side, rank_of(s)) & (file_mask(file_of(s)) | adjacent_files(file_of(s)))
}

#[inline]
fn pawn_push(side: usize) -> isize {
    if side == WHITE { 8 } else { -8 }
}

#[inline]
fn offset(s: usize, d: isize) -> usize {
    (s as isize + d) as usize
}

/// Square as if `strong` were White and its (only) pawn on files a-d.
fn normalize(p: &Pos, strong: usize, s: usize) -> usize {
    let pawn = lsb(p.pc(PAWN, strong));
    let s = if file_of(pawn) >= 4 { s ^ 7 } else { s };
    if strong == WHITE { s } else { s ^ 56 }
}

fn is_passed(p: &Pos, side: usize, s: usize) -> bool {
    p.pc(PAWN, side ^ 1) & passed_pawn_span(side, s) == 0
}

/// Material signature helpers: `has(side, knights, bishops, rooks, queens, pawns)`.
fn has(p: &Pos, side: usize, n: i32, b: i32, r: i32, q: i32, pawns: i32) -> bool {
    p.count(KNIGHT, side) == n && p.count(BISHOP, side) == b && p.count(ROOK, side) == r && p.count(QUEEN, side) == q && p.count(PAWN, side) == pawns
}

/// Exact evaluations (side-to-move relative) for KRKP, KQKP and KNNKP.
pub fn evaluate_special(p: &Pos) -> Option<i32> {
    for strong in [WHITE, BLACK] {
        let weak = strong ^ 1;
        if !has(p, weak, 0, 0, 0, 0, 1) {
            continue;
        }
        let sk = p.king_sq(strong);
        let wk = p.king_sq(weak);
        let wp = lsb(p.pc(PAWN, weak));
        let stm = p.stm();
        let result = if has(p, strong, 0, 0, 1, 0, 0) {
            // KR vs KP
            let rook = lsb(p.pc(ROOK, strong));
            let queening = file_of(wp) + if weak == WHITE { 56 } else { 0 };
            let push = offset(wp, pawn_push(weak));
            if forward_file_bb(strong, sk) & bit(wp as u8) != 0 {
                ROOK_EG - distance(sk, wp)
            } else if distance(wk, wp) >= 3 + (stm == weak) as i32 && distance(wk, rook) >= 3 {
                ROOK_EG - distance(sk, wp)
            } else if relative_rank(strong, wk) <= 2
                && distance(wk, wp) == 1
                && relative_rank(strong, sk) >= 3
                && distance(sk, wp) > 2 + (stm == strong) as i32
            {
                80 - 8 * distance(sk, wp)
            } else {
                200 - 8 * (distance(sk, push) - distance(wk, push) - distance(wp, queening))
            }
        } else if has(p, strong, 0, 0, 0, 1, 0) {
            // KQ vs KP: a pawn on the 7th on a rook or bishop file next to its king can hold.
            let mut r = push_close(sk, wk);
            if relative_rank(weak, wp) != 6
                || distance(wk, wp) != 1
                || (FILE_B | FILE_D | FILE_E | FILE_G) & bit(wp as u8) != 0
            {
                r += QUEEN_EG - PAWN_EG;
            }
            r
        } else if has(p, strong, 2, 0, 0, 0, 0) {
            // KNN vs KP: drawish, with mating chances while the pawn is far back.
            PAWN_EG + 2 * push_to_edge(wk) - 10 * relative_rank(weak, wp) as i32
        } else {
            continue;
        };
        return Some(if strong == stm { result } else { -result });
    }
    None
}

/// Scale factor for `strong` (the side the evaluation favours), [`NORMAL`] if none applies.
pub fn scale_factor(p: &Pos, strong: usize) -> i32 {
    let weak = strong ^ 1;
    let (npm_s, npm_w) = (npm(p, strong), npm(p, weak));
    let (ps, pw) = (p.count(PAWN, strong), p.count(PAWN, weak));

    // Fixed material signatures.
    if has(p, weak, 0, 0, 1, 0, 0) {
        if has(p, strong, 0, 0, 1, 0, 1) {
            return krpkr(p, strong);
        }
        if has(p, strong, 0, 0, 1, 0, 2) {
            // Fall through to the generic rules below.
        }
    }
    if has(p, weak, 0, 1, 0, 0, 0) {
        if has(p, strong, 0, 0, 1, 0, 1) {
            if let Some(sf) = krpkb(p, strong) {
                return sf;
            }
        } else if has(p, strong, 0, 1, 0, 0, 1) {
            return kbpkb(p, strong);
        } else if has(p, strong, 0, 1, 0, 0, 2) {
            if let Some(sf) = kbppkb(p, strong) {
                return sf;
            }
        }
    }
    if has(p, weak, 1, 0, 0, 0, 0) && has(p, strong, 0, 1, 0, 0, 1) {
        return kbpkn(p, strong);
    }
    if has(p, weak, 0, 0, 1, 0, 1) && has(p, strong, 0, 0, 1, 0, 2) {
        if let Some(sf) = krppkrp(p, strong) {
            return sf;
        }
    }

    // Generic signatures.
    if npm_s == BISHOP_MG && ps >= 1 {
        if let Some(sf) = kbpsk(p, strong) {
            return sf;
        }
    } else if ps == 0 && npm_s == QUEEN_MG && p.count(ROOK, weak) == 1 && pw >= 1 {
        if let Some(sf) = kqkrps(p, strong) {
            return sf;
        }
    }

    if npm_s + npm_w == 0 {
        if pw == 0 && ps >= 2 {
            if let Some(sf) = kpsk(p, strong) {
                return sf;
            }
        } else if ps == 1 && pw == 1 {
            if let Some(sf) = kpkp(p, strong) {
                return sf;
            }
        }
    }

    // Zero pawns and a small material edge: hard to win.
    if ps == 0 && npm_s - npm_w <= BISHOP_MG {
        return if npm_s < ROOK_MG { DRAW } else if npm_w <= BISHOP_MG { 4 } else { 14 };
    }

    NORMAL
}

fn kbpsk(p: &Pos, strong: usize) -> Option<i32> {
    let weak = strong ^ 1;
    let strong_pawns = p.pc(PAWN, strong);
    let all_pawns = p.both(PAWN);
    let bishop = lsb(p.pc(BISHOP, strong));
    let wk = p.king_sq(weak);
    let sk = p.king_sq(strong);

    // All our pawns on one rook file, the wrong bishop and the defender in the corner.
    if strong_pawns & !FILE_A == 0 || strong_pawns & !FILE_H == 0 {
        let queening = file_of(lsb(strong_pawns)) + if strong == WHITE { 56 } else { 0 };
        if opposite_colors(queening, bishop) && distance(queening, wk) <= 1 {
            return Some(DRAW);
        }
    }

    // All pawns on the b- or g-file, ours blocked on the 7th by theirs.
    if (all_pawns & !FILE_B == 0 || all_pawns & !FILE_G == 0) && npm(p, weak) == 0 && p.count(PAWN, weak) >= 1 {
        let weak_pawns = p.pc(PAWN, weak);
        // Their least advanced pawn, i.e. the one furthest up the board for `strong`.
        let wp = if strong == WHITE { msb(weak_pawns) } else { lsb(weak_pawns) };
        if relative_rank(strong, wp) == 6
            && strong_pawns & bit(offset(wp, pawn_push(weak)) as u8) != 0
            && (opposite_colors(bishop, wp) || strong_pawns.count_ones() == 1)
        {
            let strong_dist = distance(wp, sk);
            let weak_dist = distance(wp, wk);
            if relative_rank(strong, wk) >= 6 && weak_dist <= 2 && weak_dist <= strong_dist {
                return Some(DRAW);
            }
        }
    }
    None
}

fn kqkrps(p: &Pos, strong: usize) -> Option<i32> {
    let weak = strong ^ 1;
    let sk = p.king_sq(strong);
    let wk = p.king_sq(weak);
    let rook = lsb(p.pc(ROOK, weak));
    if relative_rank(weak, wk) <= 1
        && relative_rank(weak, sk) >= 3
        && relative_rank(weak, rook) == 2
        && p.pc(PAWN, weak) & king_attacks(wk) & pawn_attacks_bb(bit(rook as u8), strong) != 0
    {
        return Some(DRAW);
    }
    None
}

fn krpkr(p: &Pos, strong: usize) -> i32 {
    let weak = strong ^ 1;
    let sk = normalize(p, strong, p.king_sq(strong));
    let sr = normalize(p, strong, lsb(p.pc(ROOK, strong)));
    let sp = normalize(p, strong, lsb(p.pc(PAWN, strong)));
    let wk = normalize(p, strong, p.king_sq(weak));
    let wr = normalize(p, strong, lsb(p.pc(ROOK, weak)));

    let pawn_file = file_of(sp);
    let pawn_rank = rank_of(sp);
    let queening = 56 + pawn_file;
    let tempo = (p.stm() == strong) as i32;
    let fdist = |a: usize, b: usize| (file_of(a) as i32 - file_of(b) as i32).abs();
    let (h5, a7, a8, g7, h7) = (square(b'h', b'5'), square(b'a', b'7'), square(b'a', b'8'), square(b'g', b'7'), square(b'h', b'7'));

    if pawn_rank <= 4 && distance(wk, queening) <= 1 && sk <= h5 && (rank_of(wr) == 5 || (pawn_rank <= 2 && rank_of(sr) != 5)) {
        return DRAW;
    }
    if pawn_rank == 5
        && distance(wk, queening) <= 1
        && rank_of(sk) as i32 + tempo <= 5
        && (rank_of(wr) == 0 || (tempo == 0 && fdist(wr, sp) >= 3))
    {
        return DRAW;
    }
    if pawn_rank >= 5 && wk == queening && rank_of(wr) == 0 && (tempo == 0 || distance(sk, sp) >= 2) {
        return DRAW;
    }
    if sp == a7
        && sr == a8
        && (wk == h7 || wk == g7)
        && file_of(wr) == 0
        && (rank_of(wr) <= 2 || file_of(sk) >= 3 || rank_of(sk) <= 4)
    {
        return DRAW;
    }
    if pawn_rank <= 4 && wk == sp + 8 && distance(sk, sp) - tempo >= 2 && distance(sk, wr) - tempo >= 2 {
        return DRAW;
    }
    if pawn_rank == 6
        && pawn_file != 0
        && file_of(sr) == pawn_file
        && sr != queening
        && distance(sk, queening) < distance(wk, queening) - 2 + tempo
        && distance(sk, queening) < distance(wk, sr) + tempo
    {
        return MAX - 2 * distance(sk, queening);
    }
    if pawn_file != 0
        && file_of(sr) == pawn_file
        && sr < sp
        && distance(sk, queening) < distance(wk, queening) - 2 + tempo
        && distance(sk, sp + 8) < distance(wk, sp + 8) - 2 + tempo
        && (distance(wk, sr) + tempo >= 3
            || (distance(sk, queening) < distance(wk, sr) + tempo && distance(sk, sp + 8) < distance(wk, sp) + tempo))
    {
        return MAX - 8 * distance(sp, queening) - 2 * distance(sk, queening);
    }
    if pawn_rank <= 3 && wk > sp {
        if file_of(wk) == file_of(sp) {
            return 10;
        }
        if fdist(wk, sp) == 1 && distance(sk, wk) > 2 {
            return 24 - 2 * distance(sk, wk);
        }
    }
    NORMAL
}

fn krpkb(p: &Pos, strong: usize) -> Option<i32> {
    let weak = strong ^ 1;
    if p.both(PAWN) & (FILE_A | FILE_H) == 0 {
        return None;
    }
    let wk = p.king_sq(weak);
    let wb = lsb(p.pc(BISHOP, weak));
    let sk = p.king_sq(strong);
    let sp = lsb(p.pc(PAWN, strong));
    let rank = relative_rank(strong, sp);
    let push = pawn_push(strong);

    if rank == 4 && !opposite_colors(wb, sp) {
        let d = distance(offset(sp, 3 * push), wk);
        return Some(if d <= 2 && !(d == 0 && wk == offset(sk, 2 * push)) { 24 } else { 48 });
    }
    if rank == 5
        && distance(offset(sp, 2 * push), wk) <= 1
        && bishop_attacks(wb, 0) & bit(offset(sp, push) as u8) != 0
        && (file_of(wb) as i32 - file_of(sp) as i32).abs() >= 2
    {
        return Some(8);
    }
    None
}

fn krppkrp(p: &Pos, strong: usize) -> Option<i32> {
    let weak = strong ^ 1;
    let sp1 = lsb(p.pc(PAWN, strong));
    let sp2 = msb(p.pc(PAWN, strong));
    let wk = p.king_sq(weak);
    if is_passed(p, strong, sp1) || is_passed(p, strong, sp2) {
        return None;
    }
    let pawn_rank = relative_rank(strong, sp1).max(relative_rank(strong, sp2));
    let fdist = |a: usize, b: usize| (file_of(a) as i32 - file_of(b) as i32).abs();
    if fdist(wk, sp1) <= 1 && fdist(wk, sp2) <= 1 && relative_rank(strong, wk) > pawn_rank {
        return Some(7 * pawn_rank as i32);
    }
    None
}

fn kpsk(p: &Pos, strong: usize) -> Option<i32> {
    let weak = strong ^ 1;
    let wk = p.king_sq(weak);
    let strong_pawns = p.pc(PAWN, strong);
    if strong_pawns & !(FILE_A | FILE_H) == 0 && strong_pawns & !passed_pawn_span(weak, wk) == 0 {
        return Some(DRAW);
    }
    None
}

fn kbpkb(p: &Pos, strong: usize) -> i32 {
    let weak = strong ^ 1;
    let sp = lsb(p.pc(PAWN, strong));
    let sb = lsb(p.pc(BISHOP, strong));
    let wb = lsb(p.pc(BISHOP, weak));
    let wk = p.king_sq(weak);
    if forward_file_bb(strong, sp) & bit(wk as u8) != 0 && (opposite_colors(wk, sb) || relative_rank(strong, wk) <= 5) {
        return DRAW;
    }
    if opposite_colors(sb, wb) {
        return DRAW;
    }
    NORMAL
}

fn kbppkb(p: &Pos, strong: usize) -> Option<i32> {
    let weak = strong ^ 1;
    let sb = lsb(p.pc(BISHOP, strong));
    let wb = lsb(p.pc(BISHOP, weak));
    if !opposite_colors(sb, wb) {
        return None;
    }
    let wk = p.king_sq(weak);
    let sp1 = lsb(p.pc(PAWN, strong));
    let sp2 = msb(p.pc(PAWN, strong));
    let push = pawn_push(strong);
    let (block1, block2) = if relative_rank(strong, sp1) > relative_rank(strong, sp2) {
        (offset(sp1, push), rank_of(sp1) * 8 + file_of(sp2))
    } else {
        (offset(sp2, push), rank_of(sp2) * 8 + file_of(sp1))
    };
    let fdist = (file_of(sp1) as i32 - file_of(sp2) as i32).abs();
    let rdist = (rank_of(sp1) as i32 - rank_of(sp2) as i32).abs();
    match fdist {
        0 => {
            if file_of(wk) == file_of(block1) && relative_rank(strong, wk) >= relative_rank(strong, block1) && opposite_colors(wk, sb) {
                Some(DRAW)
            } else {
                None
            }
        }
        1 => {
            let guards = |s: usize| wb == s || bishop_attacks(s, p.occ) & p.pc(BISHOP, weak) != 0;
            if wk == block1 && opposite_colors(wk, sb) && (guards(block2) || rdist >= 2) {
                Some(DRAW)
            } else if wk == block2 && opposite_colors(wk, sb) && guards(block1) {
                Some(DRAW)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn kbpkn(p: &Pos, strong: usize) -> i32 {
    let weak = strong ^ 1;
    let sp = lsb(p.pc(PAWN, strong));
    let sb = lsb(p.pc(BISHOP, strong));
    let wk = p.king_sq(weak);
    if file_of(wk) == file_of(sp)
        && relative_rank(strong, sp) < relative_rank(strong, wk)
        && (opposite_colors(wk, sb) || relative_rank(strong, wk) <= 5)
    {
        return DRAW;
    }
    NORMAL
}

fn kpkp(p: &Pos, strong: usize) -> Option<i32> {
    let weak = strong ^ 1;
    let sk = normalize(p, strong, p.king_sq(strong));
    let wk = normalize(p, strong, p.king_sq(weak));
    let sp = normalize(p, strong, lsb(p.pc(PAWN, strong)));
    if rank_of(sp) >= 4 && file_of(sp) != 0 {
        return None;
    }
    // Probe KPK with their pawn removed (squares are already normalised to White).
    let stm = if p.stm() == strong { Color::White } else { Color::Black };
    if kpk::is_win(Color::White, sk as u8, sp as u8, wk as u8, stm) { None } else { Some(DRAW) }
}

#[cfg(test)]
mod tests {
    use crate::board::Board;

    fn sf(fen: &str) -> i32 {
        let b = Board::from_fen(fen).unwrap();
        let p = super::Pos { b: &b, occ: b.occupied() };
        super::scale_factor(&p, 0)
    }

    #[test]
    fn recognises_draws() {
        // Wrong rook pawn: h8 is dark, the bishop light, the defender in the corner.
        assert_eq!(sf("7k/8/8/8/8/3B4/7P/6K1 w - - 0 1"), 0, "KBPK wrong bishop");
        // Same with the right (dark) bishop: no scaling.
        assert_eq!(sf("7k/8/8/8/8/4B3/7P/6K1 w - - 0 1"), 64);
        // KBPKB with opposite bishops.
        assert_eq!(sf("8/8/4k3/8/3P2b1/2B5/8/4K3 w - - 0 1"), 0);
        // KRPKR: Philidor's third-rank defence.
        assert_eq!(sf("3k4/8/r7/3P4/8/8/8/R5K1 w - - 0 1"), 0);
        // KNK v K: no pawns, a minor up: draw.
        assert_eq!(sf("8/8/4k3/8/8/2N5/8/4K3 w - - 0 1"), 0);
    }
}
