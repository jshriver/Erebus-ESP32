//! NNUE for the erebus-esp32 net (erebus-trainer-esp32):
//!
//! ```text
//! (768x16hm -> 512) x 2 -> 32 -> 32 -> 1, 8 output buckets, SCReLU everywhere
//! ```
//!
//! * Inputs: HalfKAv2_hm. 768 piece-square features times 16 king buckets per
//!   perspective. Kings on files e-h mirror the board horizontally, so a perspective's
//!   accumulator depends on its king's *slot* = bucket + 16 * mirrored (0..32).
//! * Feature transformer: i16, QA = 255. The 512-wide accumulators are kept
//!   incrementally, one pair per ply.
//! * L1 (1024 -> 32): i8 weights (QB = 64), integer dot product of the squared,
//!   clamped accumulators, skipping zero inputs. Bias f32.
//! * L2 (32 -> 32) and output (32 -> 1): i8 weights (QB = 64) applied in f32.
//!   Output * 400 = centipawns.
//!
//! Every float operation runs in a fixed order with no fused multiply-add, so a PC
//! and the ESP32 produce bit-identical evals.

use core::cell::Cell;

use alloc::sync::Arc;

use crate::prelude::*;
use crate::sync::SpinLock;

use crate::board::{Board, Color, Piece};

/// Accumulator width per perspective.
pub const HL: usize = 512;
const L1: usize = 32;
const L2: usize = 32;
const OUTPUT_BUCKETS: usize = 8;
const KING_BUCKETS: usize = 16;
/// Accumulator slots per perspective: 16 king buckets times mirrored or not.
const KING_SLOTS: usize = 2 * KING_BUCKETS;
const INPUTS: usize = 768 * KING_BUCKETS;

const QA: i32 = 255;
const QB: i32 = 64;
const SCALE: f32 = 400.0;

/// Converts the L1 integer sum (inputs at QA^2, weights at QB) to floats.
const L1_SCALE: f32 = 1.0 / (QA * QA * QB) as f32;
/// The i8 L2 / output weights are stored times QB.
const INV_QB: f32 = 1.0 / QB as f32;

/// King square -> bucket for the a-d half of the board, rank 1 first. Files e-h
/// mirror onto it. MUST equal `HALFKA_BUCKET_LAYOUT` in erebus-trainer-esp32's
/// src/inputs.rs.
#[rustfmt::skip]
const BUCKET_LAYOUT: [u8; 32] = [
     0,  1,  2,  3,
     4,  5,  6,  7,
     8,  9, 10, 11,
     8,  9, 10, 11,
    12, 13, 14, 15,
    12, 13, 14, 15,
    12, 13, 14, 15,
    12, 13, 14, 15,
];

/// Perspective-relative king square -> slot (bucket, plus 16 when the king is on
/// files e-h, which mirrors every feature horizontally). Built the way bullet's
/// `ChessBucketsMirrored::new` expands the layout.
const KING_SLOT: [u8; 64] = {
    let mut t = [0u8; 64];
    let mut sq = 0;
    while sq < 64 {
        let file = sq % 8;
        let mirrored = file > 3;
        let half_file = if mirrored { 7 - file } else { file };
        t[sq] = BUCKET_LAYOUT[(sq / 8) * 4 + half_file] + if mirrored { KING_BUCKETS as u8 } else { 0 };
        sq += 1;
    }
    t
};

// ================= File format =================
//
// bullet's quantised.bin, in order (little-endian):
//   l0w    i16  [INPUTS][HL]                        one HL-wide row per feature
//   l0b    i16  [HL]
//   l1w    i8   [OUTPUT_BUCKETS * L1][2 * HL]       row per output neuron
//   l1b    f32  [OUTPUT_BUCKETS * L1]
//   l2w    i8   [OUTPUT_BUCKETS * L2][L1]
//   l2b    f32  [OUTPUT_BUCKETS * L2]
//   l_outw i8   [OUTPUT_BUCKETS][L2]
//   l_outb f32  [OUTPUT_BUCKETS]
// then padded to a multiple of 64 bytes with "bulletbullet...".

const N_L0W: usize = INPUTS * HL;
const N_L1W: usize = OUTPUT_BUCKETS * L1 * 2 * HL;
const N_L2W: usize = OUTPUT_BUCKETS * L2 * L1;
const N_OUTW: usize = OUTPUT_BUCKETS * L2;

/// Bytes of weights in a net file.
pub const NET_BYTES: usize = (N_L0W + HL) * 2
    + N_L1W + N_L2W + N_OUTW
    + (OUTPUT_BUCKETS * L1 + OUTPUT_BUCKETS * L2 + OUTPUT_BUCKETS) * 4;
/// bullet's padding after the weights. Checking for it confirms the file is this
/// architecture: any other net has weights in these bytes.
const PAD_BYTES: usize = (64 - NET_BYTES % 64) % 64;
/// Size of a net file as bullet writes it.
pub const NET_FILE_BYTES: usize = NET_BYTES + PAD_BYTES;

const _: () = assert!(PAD_BYTES > 0, "no bullet padding to identify the net by; add a header check");

/// The weights are read straight into memory, which assumes little-endian.
const _: () = assert!(cfg!(target_endian = "little"), "net loading assumes a little-endian target");

#[cfg(feature = "embed-net")]
const EMBEDDED_NET: &[u8] = include_bytes!(env!("EREBUS_NET_PATH"));

pub struct Net {
    /// Feature transformer, one HL-wide row per feature.
    l0w: AlignedBuf<i16>,
    l0b: AlignedBuf<i16>,
    /// L1 weights re-laid out input-major per bucket: [bucket][input 0..2*HL][output 0..L1],
    /// so a nonzero input reads one contiguous 32-byte row.
    l1w: AlignedBuf<i8>,
    l1b: AlignedBuf<f32>,
    /// L2 weights as floats (i8 / QB, exact): [bucket][output][input].
    l2w: AlignedBuf<f32>,
    l2b: AlignedBuf<f32>,
    /// Output weights as floats: [bucket][input].
    outw: AlignedBuf<f32>,
    outb: AlignedBuf<f32>,
}

static NET: SpinLock<Option<Arc<Net>>> = SpinLock::new(None);

#[cfg(feature = "embed-net")]
pub fn load_embedded() {
    let net = parse_net(EMBEDDED_NET).unwrap_or_else(|e| {
        panic!("embedded NNUE net ({}) failed to load: {e}", env!("EREBUS_NET_PATH"))
    });
    *NET.lock() = Some(Arc::new(net));
}

#[cfg(feature = "std")]
pub fn load(path: &str) -> Result<(), String> {
    let buf = std::fs::read(path).map_err(|e| format!("reading '{path}': {e}"))?;
    load_bytes(&buf)
}

/// Load a net from a byte buffer holding a whole net file.
pub fn load_bytes(buf: &[u8]) -> Result<(), String> {
    let net = parse_net(buf)?;
    *NET.lock() = Some(Arc::new(net));
    Ok(())
}

/// Load a net from any byte source: `read(offset, buf)` must fill `buf` with the
/// net file's bytes starting at `offset`. The big feature-transformer block is read
/// straight into its final buffer, so no second copy of the net is ever held. This
/// is how the firmware streams the net out of its flash partition.
pub fn load_from(read: &mut NetReader<'_>) -> Result<(), String> {
    let net = parse_from(read)?;
    *NET.lock() = Some(Arc::new(net));
    Ok(())
}

pub fn current_net() -> Option<Arc<Net>> {
    NET.lock().clone()
}

// ================= Loading =================

/// A 64-byte aligned, fixed-length buffer of plain numbers, so weight rows start
/// on a cache line.
pub struct AlignedBuf<T: Copy> {
    buf: Vec<Align64>,
    len: usize,
    _t: core::marker::PhantomData<T>,
}

#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct Align64([u8; 64]);

/// Plain numbers for which every bit pattern (in particular all-zero) is valid.
pub trait Plain: Copy {}
impl Plain for i8 {}
impl Plain for i16 {}
impl Plain for f32 {}

impl<T: Plain> AlignedBuf<T> {
    fn zeroed(len: usize) -> Self {
        let bytes = len * core::mem::size_of::<T>();
        AlignedBuf { buf: vec![Align64([0; 64]); bytes.div_ceil(64)], len, _t: core::marker::PhantomData }
    }

    fn as_bytes_mut(&mut self) -> &mut [u8] {
        let bytes = self.len * core::mem::size_of::<T>();
        // SAFETY: buf holds at least `bytes` bytes, and any bytes are a valid T.
        unsafe { core::slice::from_raw_parts_mut(self.buf.as_mut_ptr() as *mut u8, bytes) }
    }
}

impl<T: Copy> From<Vec<T>> for AlignedBuf<T> {
    fn from(v: Vec<T>) -> Self {
        let bytes = core::mem::size_of_val(v.as_slice());
        let mut buf = vec![Align64([0; 64]); bytes.div_ceil(64)];
        // SAFETY: buf holds at least `bytes` bytes; T is plain data.
        unsafe { core::ptr::copy_nonoverlapping(v.as_ptr() as *const u8, buf.as_mut_ptr() as *mut u8, bytes) };
        AlignedBuf { buf, len: v.len(), _t: core::marker::PhantomData }
    }
}

impl<T: Copy> core::ops::Deref for AlignedBuf<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        // SAFETY: the buffer holds `len` initialised T values, 64-byte aligned.
        unsafe { core::slice::from_raw_parts(self.buf.as_ptr() as *const T, self.len) }
    }
}

/// A source of net-file bytes: fill the buffer from the given byte offset.
pub type NetReader<'a> = dyn FnMut(usize, &mut [u8]) -> Result<(), String> + 'a;

fn read_block<T: Plain>(read: &mut NetReader<'_>, offset: &mut usize, n: usize) -> Result<AlignedBuf<T>, String> {
    let mut block = AlignedBuf::<T>::zeroed(n);
    read(*offset, block.as_bytes_mut())?;
    *offset += n * core::mem::size_of::<T>();
    Ok(block)
}

fn parse_net(buf: &[u8]) -> Result<Net, String> {
    if buf.len() < NET_FILE_BYTES {
        return Err(format!(
            "net file is {} bytes, an erebus-esp32 net ((768x16hm -> {HL}) x 2 -> {L1} -> {L2} -> 1, \
             {OUTPUT_BUCKETS} output buckets) is {NET_FILE_BYTES}. Is this a quantised.bin from \
             erebus-trainer-esp32?",
            buf.len()
        ));
    }
    parse_from(&mut |off: usize, out: &mut [u8]| {
        out.copy_from_slice(&buf[off..off + out.len()]);
        Ok(())
    })
}

fn parse_from(read: &mut NetReader<'_>) -> Result<Net, String> {
    // Identify the file first, before reading 12 MB of weights: bullet's padding
    // must follow the weights exactly.
    let mut pad = [0u8; PAD_BYTES];
    read(NET_BYTES, &mut pad)?;
    if pad.iter().enumerate().any(|(i, &b)| b != b"bullet"[i % 6]) {
        return Err(format!(
            "no bullet padding at byte {NET_BYTES}: this is not an erebus-esp32 net \
             ((768x16hm -> {HL}) x 2 -> {L1} -> {L2} -> 1, {NET_FILE_BYTES} bytes). An older \
             Erebus net, or a different architecture?"
        ));
    }

    let mut off = 0usize;
    let l0w = read_block::<i16>(read, &mut off, N_L0W)?;
    let l0b = read_block::<i16>(read, &mut off, HL)?;
    let l1w = read_block::<i8>(read, &mut off, N_L1W)?;
    let l1b = read_block::<f32>(read, &mut off, OUTPUT_BUCKETS * L1)?;
    let l2w = read_block::<i8>(read, &mut off, N_L2W)?;
    let l2b = read_block::<f32>(read, &mut off, OUTPUT_BUCKETS * L2)?;
    let outw = read_block::<i8>(read, &mut off, N_OUTW)?;
    let outb = read_block::<f32>(read, &mut off, OUTPUT_BUCKETS)?;
    debug_assert_eq!(off, NET_BYTES);

    let floats: [&[f32]; 3] = [&l1b, &l2b, &outb];
    if floats.iter().any(|v| v.iter().any(|x| !x.is_finite())) {
        return Err("the float biases (l1b, l2b, l_outb) contain NaN or infinity -- the net is \
                    corrupt or diverged in training"
            .to_string());
    }

    let nz = l0w.iter().filter(|&&x| x != 0).count();
    if (nz as f64) < 0.01 * l0w.len() as f64 {
        return Err(format!(
            "feature-transformer weights are {:.3}% non-zero ({nz}/{} values) -- this is not a \
             trained net. Every position would evaluate to the same constant.",
            nz as f64 * 100.0 / l0w.len() as f64,
            l0w.len(),
        ));
    }

    // L1: [bucket*L1 + o][i] -> [bucket][i][o].
    let mut l1w_t = vec![0i8; N_L1W];
    for b in 0..OUTPUT_BUCKETS {
        for o in 0..L1 {
            for i in 0..2 * HL {
                l1w_t[(b * 2 * HL + i) * L1 + o] = l1w[(b * L1 + o) * 2 * HL + i];
            }
        }
    }

    let dequant = |w: &[i8]| -> Vec<f32> { w.iter().map(|&x| x as f32 * INV_QB).collect() };

    Ok(Net {
        l0w,
        l0b,
        l1w: l1w_t.into(),
        l1b,
        l2w: dequant(&l2w).into(),
        l2b,
        outw: dequant(&outw).into(),
        outb,
    })
}

// ================= Features =================

/// Accumulator slot (0..32) for `perspective` with its king on `king_sq`.
#[inline(always)]
pub fn king_bucket(perspective: Color, king_sq: u8) -> u8 {
    let rel = match perspective {
        Color::White => king_sq,
        Color::Black => king_sq ^ 56,
    };
    KING_SLOT[rel as usize]
}

#[inline(always)]
pub fn output_bucket(piece_count: u32) -> usize {
    const DIV: u32 = 32u32.div_ceil(OUTPUT_BUCKETS as u32);
    ((piece_count.saturating_sub(2) / DIV) as usize).min(OUTPUT_BUCKETS - 1)
}

#[inline(always)]
fn feature_index(perspective: Color, slot: u8, piece: Piece, piece_color: Color, sq: u8) -> usize {
    feature_index_raw(perspective, slot, piece as usize, piece_color as usize, sq)
}

/// bullet's `ChessBucketsMirrored` over `Chess768`, written for an absolute board:
/// `768 * bucket + ((384 * theirs + 64 * piece + relative square) ^ mirror)`.
#[inline(always)]
fn feature_index_raw(perspective: Color, slot: u8, piece: usize, piece_color: usize, sq: u8) -> usize {
    let (rel_color, rel_sq) = match perspective {
        Color::White => (piece_color, sq as usize),
        Color::Black => (piece_color ^ 1, (sq ^ 56) as usize),
    };
    let mirror = if slot as usize >= KING_BUCKETS { 7 } else { 0 };
    768 * (slot as usize % KING_BUCKETS) + ((384 * rel_color + 64 * piece + rel_sq) ^ mirror)
}

#[inline(always)]
fn weight_row(net: &Net, feature: usize) -> &[i16] {
    let base = feature * HL;
    &net.l0w[base..base + HL]
}

// ================= Accumulators =================

#[derive(Clone, PartialEq, Eq, Debug)]
#[repr(C, align(64))]
pub struct Accumulator {
    pub v: [i16; HL],

    /// King slot the accumulator was built for (see [`king_bucket`]).
    pub bucket: u8,
}

impl Accumulator {
    pub fn zeroed() -> Self {
        Accumulator { v: [0; HL], bucket: 0 }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DualAccumulator {
    pub white: Accumulator,
    pub black: Accumulator,
}

impl DualAccumulator {
    pub fn zeroed() -> Self {
        DualAccumulator { white: Accumulator::zeroed(), black: Accumulator::zeroed() }
    }

    #[inline(always)]
    pub fn get(&self, perspective: Color) -> &Accumulator {
        match perspective {
            Color::White => &self.white,
            Color::Black => &self.black,
        }
    }

    #[inline(always)]
    pub fn get_mut(&mut self, perspective: Color) -> &mut Accumulator {
        match perspective {
            Color::White => &mut self.white,
            Color::Black => &mut self.black,
        }
    }
}

pub type FeatDelta = (Piece, Color, u8, bool);

#[derive(Clone)]
struct Pending {
    feats:   [FeatDelta; 4],
    n:       u8,

    refresh: u8,

    buckets: [u8; 2],

    pieces:  [[u64; 6]; 2],
}

impl Pending {
    fn empty() -> Self {
        Pending {
            feats:   [(Piece::Pawn, Color::White, 0, false); 4],
            n:       0,
            refresh: 0,
            buckets: [0; 2],
            pieces:  [[0; 6]; 2],
        }
    }
}

/// One accumulator pair per ply, computed lazily: a move only records its feature
/// changes, and `current` brings the stack up to date when an eval is needed.
#[derive(Clone)]
pub struct AccStack {
    accs: Vec<DualAccumulator>,

    meta: Vec<Pending>,
    top: usize,

    clean: usize,
}

impl Default for AccStack {
    fn default() -> Self {
        Self::new()
    }
}

impl AccStack {
    pub fn new() -> Self {
        AccStack { accs: vec![DualAccumulator::zeroed()], meta: vec![Pending::empty()], top: 0, clean: 0 }
    }

    pub fn reset(&mut self, net: &Net, sq_piece: &[Option<(Piece, Color)>; 64]) {
        self.top = 0;
        self.clean = 0;
        refresh_all(net, sq_piece, &mut self.accs[0]);
        self.meta[0].buckets = [self.accs[0].white.bucket, self.accs[0].black.bucket];
    }

    #[inline(always)]
    pub fn bucket(&self, perspective: Color) -> u8 {
        self.meta[self.top].buckets[perspective as usize]
    }

    #[inline]
    pub fn push(&mut self, feats: &[FeatDelta], refresh: u8, buckets: [u8; 2], pieces: &[[u64; 6]; 2]) {
        if self.top + 1 == self.accs.len() {
            self.accs.push(DualAccumulator::zeroed());
            self.meta.push(Pending::empty());
        }
        self.top += 1;
        let m = &mut self.meta[self.top];
        m.feats[..feats.len()].copy_from_slice(feats);
        m.n = feats.len() as u8;
        m.refresh = refresh;
        m.buckets = buckets;
        if refresh != 0 {
            m.pieces = *pieces;
        }
    }

    #[inline]
    pub fn pop(&mut self) -> bool {
        if self.top == 0 {
            return false;
        }
        self.top -= 1;
        self.clean = self.clean.min(self.top);
        true
    }

    #[inline]
    pub fn current(&mut self, net: &Net, cache: &mut BucketCache) -> &DualAccumulator {
        while self.clean < self.top {
            let i = self.clean + 1;
            let (done, pending) = self.accs.split_at_mut(i);
            let (parent, child) = (&done[i - 1], &mut pending[0]);
            let m = &self.meta[i];
            for persp in [Color::White, Color::Black] {
                let acc = child.get_mut(persp);
                if m.refresh & (1 << persp as u8) != 0 {
                    refresh_cached(net, cache, &m.pieces, persp, acc);
                } else {
                    update_from_parent(net, persp, parent.get(persp), acc, &m.feats[..m.n as usize]);
                }
            }
            self.clean = i;
        }
        &self.accs[self.top]
    }
}

const EVAL_CACHE_BITS: u32 = 16;

#[derive(Clone)]
pub struct EvalCache {
    slots: Box<[Cell<u64>]>,
}

impl Default for EvalCache {
    fn default() -> Self {
        Self::new()
    }
}

impl EvalCache {
    pub fn new() -> Self {
        EvalCache { slots: (0..1usize << EVAL_CACHE_BITS).map(|_| Cell::new(0)).collect() }
    }

    pub fn clear(&mut self) {
        for s in self.slots.iter() {
            s.set(0);
        }
    }

    #[inline(always)]
    fn slot(&self, hash: u64) -> &Cell<u64> {
        &self.slots[hash as usize & ((1usize << EVAL_CACHE_BITS) - 1)]
    }

    #[inline(always)]
    fn probe(&self, hash: u64) -> Option<i32> {
        let e = self.slot(hash).get();
        (e >> 32 == hash >> 32 && e != 0).then_some(e as u32 as i32)
    }

    #[inline(always)]
    fn store(&self, hash: u64, eval: i32) {
        self.slot(hash).set((hash & 0xFFFF_FFFF_0000_0000) | eval as u32 as u64);
    }
}

// ================= Accumulator arithmetic =================

#[inline]
fn acc_add(acc: &mut [i16], row: &[i16]) {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    unsafe { return acc_addsub_avx2(acc, row, false) }
    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2"), feature = "std"))]
    if std::is_x86_feature_detected!("avx2") {
        unsafe { return acc_addsub_avx2(acc, row, false) }
    }
    #[cfg(target_arch = "aarch64")]
    unsafe { return acc_addsub_neon(acc, row, false) }
    #[allow(unreachable_code)]
    acc_addsub_scalar(acc, row, false)
}

#[inline]
fn acc_sub(acc: &mut [i16], row: &[i16]) {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    unsafe { return acc_addsub_avx2(acc, row, true) }
    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2"), feature = "std"))]
    if std::is_x86_feature_detected!("avx2") {
        unsafe { return acc_addsub_avx2(acc, row, true) }
    }
    #[cfg(target_arch = "aarch64")]
    unsafe { return acc_addsub_neon(acc, row, true) }
    #[allow(unreachable_code)]
    acc_addsub_scalar(acc, row, true)
}

fn acc_addsub_scalar(acc: &mut [i16], row: &[i16], sub: bool) {
    let n = acc.len().min(row.len());
    if sub {
        for h in 0..n { acc[h] = acc[h].wrapping_sub(row[h]); }
    } else {
        for h in 0..n { acc[h] = acc[h].wrapping_add(row[h]); }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn acc_addsub_avx2(acc: &mut [i16], row: &[i16], sub: bool) {
    use core::arch::x86_64::*;
    let n = acc.len().min(row.len());
    let mut h = 0;
    while h + 16 <= n {
        let a = _mm256_loadu_si256(acc.as_ptr().add(h) as *const __m256i);
        let r = _mm256_loadu_si256(row.as_ptr().add(h) as *const __m256i);
        let s = if sub { _mm256_sub_epi16(a, r) } else { _mm256_add_epi16(a, r) };
        _mm256_storeu_si256(acc.as_mut_ptr().add(h) as *mut __m256i, s);
        h += 16;
    }
    if sub {
        while h < n { acc[h] = acc[h].wrapping_sub(row[h]); h += 1; }
    } else {
        while h < n { acc[h] = acc[h].wrapping_add(row[h]); h += 1; }
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn acc_addsub_neon(acc: &mut [i16], row: &[i16], sub: bool) {
    use core::arch::aarch64::*;
    let n = acc.len().min(row.len());
    let mut h = 0;
    while h + 8 <= n {
        let a = vld1q_s16(acc.as_ptr().add(h));
        let r = vld1q_s16(row.as_ptr().add(h));
        let s = if sub { vsubq_s16(a, r) } else { vaddq_s16(a, r) };
        vst1q_s16(acc.as_mut_ptr().add(h), s);
        h += 8;
    }
    if sub {
        while h < n { acc[h] = acc[h].wrapping_sub(row[h]); h += 1; }
    } else {
        while h < n { acc[h] = acc[h].wrapping_add(row[h]); h += 1; }
    }
}

pub fn refresh_one(
    net: &Net,
    sq_piece: &[Option<(Piece, Color)>; 64],
    perspective: Color,
    acc: &mut Accumulator,
) {
    let king_sq = sq_piece
        .iter()
        .position(|&s| s == Some((Piece::King, perspective)))
        .unwrap_or(0) as u8;
    let slot = king_bucket(perspective, king_sq);
    acc.bucket = slot;

    acc.v.copy_from_slice(&net.l0b);
    for (sq, entry) in sq_piece.iter().enumerate() {
        let Some((piece, color)) = *entry else { continue };
        let f = feature_index(perspective, slot, piece, color, sq as u8);
        acc_add(&mut acc.v, weight_row(net, f));
    }

    #[cfg(debug_assertions)]
    {
        let mut wide = [0i32; HL];
        for h in 0..HL { wide[h] = net.l0b[h] as i32; }
        for (sq, entry) in sq_piece.iter().enumerate() {
            if let Some((piece, color)) = *entry {
                let f = feature_index(perspective, slot, piece, color, sq as u8);
                let row = weight_row(net, f);
                for h in 0..HL { wide[h] += row[h] as i32; }
            }
        }
        for h in 0..HL {
            debug_assert!(
                wide[h] > i16::MIN as i32 + 256 && wide[h] < i16::MAX as i32 - 256,
                "NNUE hidden unit {h} = {} is within 256 of the i16 boundary -- this net is too \
                 hot for i16 accumulators", wide[h],
            );
            debug_assert_eq!(wide[h] as i16, acc.v[h], "i16 accumulator diverged at unit {h}");
        }
    }
}

/// Per-slot cache of the last accumulator built there ("Finny table"): a refresh
/// then only applies the pieces that changed since.
#[derive(Clone)]
pub struct BucketCache {
    entries: Box<[CacheEntry; 2 * KING_SLOTS]>,
}

#[derive(Clone)]
#[repr(C, align(64))]
struct CacheEntry {
    acc: [i16; HL],

    pieces: [[u64; 6]; 2],
    valid: bool,
}

impl Default for BucketCache {
    fn default() -> Self {
        Self::new()
    }
}

impl BucketCache {
    pub fn new() -> Self {
        let empty = CacheEntry { acc: [0; HL], pieces: [[0; 6]; 2], valid: false };
        BucketCache { entries: Box::new(core::array::from_fn(|_| empty.clone())) }
    }

    pub fn clear(&mut self) {
        for e in self.entries.iter_mut() {
            e.valid = false;
        }
    }
}

pub fn refresh_cached(
    net: &Net,
    cache: &mut BucketCache,
    pieces: &[[u64; 6]; 2],
    perspective: Color,
    acc: &mut Accumulator,
) {
    let king_sq = pieces[perspective as usize][Piece::King as usize].trailing_zeros() as u8;
    let slot = king_bucket(perspective, king_sq);
    let e = &mut cache.entries[perspective as usize * KING_SLOTS + slot as usize];
    if !e.valid {
        e.acc.copy_from_slice(&net.l0b);
        e.pieces = [[0; 6]; 2];
        e.valid = true;
    }
    for color in 0..2 {
        for piece in 0..6 {
            let now = pieces[color][piece];
            let old = e.pieces[color][piece];
            let mut added = now & !old;
            while added != 0 {
                let sq = added.trailing_zeros() as u8;
                added &= added - 1;
                acc_add(&mut e.acc, weight_row(net, feature_index_raw(perspective, slot, piece, color, sq)));
            }
            let mut removed = old & !now;
            while removed != 0 {
                let sq = removed.trailing_zeros() as u8;
                removed &= removed - 1;
                acc_sub(&mut e.acc, weight_row(net, feature_index_raw(perspective, slot, piece, color, sq)));
            }
            e.pieces[color][piece] = now;
        }
    }
    acc.v.copy_from_slice(&e.acc);
    acc.bucket = slot;
}

pub fn update_from_parent(
    net: &Net,
    perspective: Color,
    parent: &Accumulator,
    child: &mut Accumulator,
    feats: &[(Piece, Color, u8, bool)],
) {
    let slot = parent.bucket;
    let mut adds: [&[i16; HL]; 2] = [&[0; HL]; 2];
    let mut subs: [&[i16; HL]; 2] = [&[0; HL]; 2];
    let (mut na, mut ns) = (0, 0);
    for &(p, c, sq, add) in feats {
        let row: &[i16; HL] = weight_row(net, feature_index(perspective, slot, p, c, sq))
            .try_into()
            .unwrap();
        if add && na < 2 {
            adds[na] = row;
            na += 1;
        } else if !add && ns < 2 {
            subs[ns] = row;
            ns += 1;
        } else {
            unreachable!("update_from_parent: unexpected feature list {feats:?}");
        }
    }
    child.bucket = slot;
    let (src, dst) = (&parent.v, &mut child.v);
    match (na, ns) {
        (1, 1) => fused::<1, 1>(dst, src, adds[0], adds[1], subs[0], subs[1]),
        (1, 2) => fused::<1, 2>(dst, src, adds[0], adds[1], subs[0], subs[1]),
        (2, 2) => fused::<2, 2>(dst, src, adds[0], adds[1], subs[0], subs[1]),
        (2, 1) => fused::<2, 1>(dst, src, adds[0], adds[1], subs[0], subs[1]),
        (1, 0) => fused::<1, 0>(dst, src, adds[0], adds[1], subs[0], subs[1]),
        (0, 1) => fused::<0, 1>(dst, src, adds[0], adds[1], subs[0], subs[1]),
        _ => fused::<0, 0>(dst, src, adds[0], adds[1], subs[0], subs[1]),
    }
}

#[inline(always)]
fn fused<const NA: usize, const NS: usize>(
    dst: &mut [i16; HL],
    src: &[i16; HL],
    a0: &[i16; HL],
    a1: &[i16; HL],
    s0: &[i16; HL],
    s1: &[i16; HL],
) {
    for h in 0..HL {
        let mut v = src[h];
        if NA > 0 { v = v.wrapping_add(a0[h]); }
        if NA > 1 { v = v.wrapping_add(a1[h]); }
        if NS > 0 { v = v.wrapping_sub(s0[h]); }
        if NS > 1 { v = v.wrapping_sub(s1[h]); }
        dst[h] = v;
    }
}

pub fn refresh_all(
    net: &Net,
    sq_piece: &[Option<(Piece, Color)>; 64],
    dual: &mut DualAccumulator,
) {
    refresh_one(net, sq_piece, Color::White, &mut dual.white);
    refresh_one(net, sq_piece, Color::Black, &mut dual.black);
}

// ================= Forward pass =================

/// Nonzero inputs summed in i32 before spilling to i64. One term is at most
/// 255^2 * 128 = 8 323 200, so 256 of them stay below i32::MAX.
const FLUSH_INPUTS: usize = 256;
const _: () = assert!(FLUSH_INPUTS as i64 * (QA * QA) as i64 * 128 <= i32::MAX as i64);

/// L1 integer sums: out[o] = sum_i clamp(x_i, 0, QA)^2 * w[i][o], over the
/// side-to-move accumulator then the other one. Zero inputs (most of them, after
/// the clamp) are skipped. `w` is one bucket's input-major [2*HL][L1] block.
#[inline]
fn l1_forward(us: &[i16; HL], them: &[i16; HL], w: &[i8], out: &mut [i64; L1]) {
    debug_assert!(w.len() >= 2 * HL * L1);
    let mut sum = [0i32; L1];
    *out = [0; L1];
    let mut pending = 0usize;
    for (half, src) in [us, them].into_iter().enumerate() {
        for (i, &x) in src.iter().enumerate() {
            let c = (x as i32).clamp(0, QA);
            if c == 0 {
                continue;
            }
            let sq = c * c;
            let row = &w[(half * HL + i) * L1..][..L1];
            for o in 0..L1 {
                sum[o] += sq * row[o] as i32;
            }
            pending += 1;
            if pending == FLUSH_INPUTS {
                for o in 0..L1 {
                    out[o] += sum[o] as i64;
                }
                sum = [0; L1];
                pending = 0;
            }
        }
    }
    for o in 0..L1 {
        out[o] += sum[o] as i64;
    }
}

#[inline(always)]
fn screlu_f(x: f32) -> f32 {
    let c = x.clamp(0.0, 1.0);
    c * c
}

/// Everything after the L1 integer sums, in f32 in a fixed order.
fn float_layers(net: &Net, ob: usize, s: &[i64; L1]) -> i32 {
    let l1b = &net.l1b[ob * L1..(ob + 1) * L1];
    let mut h1 = [0f32; L1];
    for o in 0..L1 {
        h1[o] = screlu_f(s[o] as f32 * L1_SCALE + l1b[o]);
    }

    let l2w = &net.l2w[ob * L2 * L1..(ob + 1) * L2 * L1];
    let l2b = &net.l2b[ob * L2..(ob + 1) * L2];
    let outw = &net.outw[ob * L2..(ob + 1) * L2];
    let mut out = net.outb[ob];
    for j in 0..L2 {
        let row = &l2w[j * L1..(j + 1) * L1];
        let mut x = l2b[j];
        for o in 0..L1 {
            x += row[o] * h1[o];
        }
        out += outw[j] * screlu_f(x);
    }

    (out * SCALE) as i32
}

pub fn evaluate_with_net(net: &Net, acc: &DualAccumulator, stm: Color, piece_count: u32) -> i32 {
    let (us, them) = match stm {
        Color::White => (&acc.white, &acc.black),
        Color::Black => (&acc.black, &acc.white),
    };
    let ob = output_bucket(piece_count);
    let mut s = [0i64; L1];
    l1_forward(&us.v, &them.v, &net.l1w[ob * 2 * HL * L1..(ob + 1) * 2 * HL * L1], &mut s);
    float_layers(net, ob, &s)
}

pub fn evaluate(board: &mut Board) -> i32 {
    let hash = board.hash;
    if let Some(e) = board.eval_cache().probe(hash) {
        return e;
    }
    let stm = board.side;
    let piece_count = board.occupied().count_ones();
    let (net, acc) = board.nnue_state().expect("NNUE net not loaded");
    let e = evaluate_with_net(net, acc, stm, piece_count);
    board.eval_cache().store(hash, e);
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board_from(fen: &str) -> Board {
        Board::from_fen(fen).expect("valid fen")
    }

    fn xorshift(seed: u64) -> impl FnMut() -> u64 {
        let mut s = seed;
        move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        }
    }

    #[test]
    fn embedded_net_parses() {
        if let Err(e) = parse_net(EMBEDDED_NET) {
            panic!("{e}");
        }
    }

    #[test]
    fn file_size_matches_trainer_readme() {
        // erebus-trainer-esp32 README: "Total ≈ 12.86 MB".
        assert_eq!(NET_BYTES, 12_856_608);
        assert_eq!(NET_FILE_BYTES, 12_856_640);
    }

    #[test]
    fn rejects_other_files() {
        let junk = vec![7u8; NET_FILE_BYTES];
        let e = parse_net(&junk).err().expect("junk must not parse");
        assert!(e.contains("bullet padding"), "{e}");
        assert!(parse_net(&junk[..1000]).is_err());
    }

    #[test]
    fn output_bucket_matches_material_count() {
        for count in 2..=32u32 {
            assert_eq!(output_bucket(count), ((count - 2) / 4) as usize, "count {count}");
        }
    }

    #[test]
    fn king_slots_follow_the_trainer_layout() {
        // bullet: buckets[(sq / 8) * 4 + [0,1,2,3,3,2,1,0][sq % 8]], mirrored if file > 3.
        for sq in 0..64usize {
            let bucket = BUCKET_LAYOUT[(sq / 8) * 4 + [0, 1, 2, 3, 3, 2, 1, 0][sq % 8]];
            let mirrored = sq % 8 > 3;
            assert_eq!(KING_SLOT[sq], bucket + if mirrored { 16 } else { 0 }, "sq {sq}");
        }
        for sq in 0..64u8 {
            assert_eq!(king_bucket(Color::White, sq), king_bucket(Color::Black, sq ^ 56));
        }
        assert_eq!(king_bucket(Color::White, 4), 3 + 16); // e1: like d1, mirrored
        assert_eq!(king_bucket(Color::White, 6), 1 + 16); // g1: like b1, mirrored
        assert_eq!(king_bucket(Color::White, 2), 2);      // c1
        assert_eq!(king_bucket(Color::Black, 60), 3 + 16); // e8 for Black = e1
    }

    /// bullet's feature extraction, transcribed literally: build bulletformat's
    /// side-to-move-relative board, then apply `ChessBucketsMirrored` over `Chess768`.
    fn bullet_features(b: &Board) -> (Vec<usize>, Vec<usize>) {
        let stm = b.side;
        let flip = |sq: u8| if stm == Color::Black { sq ^ 56 } else { sq };
        let expanded: Vec<usize> =
            (0..64).map(|i| BUCKET_LAYOUT[(i / 8) * 4 + [0, 1, 2, 3, 3, 2, 1, 0][i % 8]] as usize).collect();
        let mut our_ksq = 0u8;
        let mut opp_ksq = 0u8;
        let mut pieces = Vec::new(); // (colour bit: 0 ours / 1 theirs, piece, stm-relative square)
        for sq in 0..64u8 {
            if let Some((p, c)) = b.sq_piece[sq as usize] {
                let theirs = (c != stm) as usize;
                pieces.push((theirs, p as usize, flip(sq) as usize));
                if p == Piece::King {
                    if theirs == 0 { our_ksq = flip(sq) } else { opp_ksq = flip(sq) ^ 56 }
                }
            }
        }
        let get = |ksq: u8| (if ksq % 8 > 3 { 7 } else { 0 }, 768 * expanded[ksq as usize]);
        let (stm_flip, stm_bucket) = get(our_ksq);
        let (ntm_flip, ntm_bucket) = get(opp_ksq);
        let (mut s, mut n) = (Vec::new(), Vec::new());
        for (c, pc, sq) in pieces {
            let f_stm = [0, 384][c] + 64 * pc + sq;
            let f_ntm = [384, 0][c] + 64 * pc + (sq ^ 56);
            s.push(stm_bucket + (f_stm ^ stm_flip));
            n.push(ntm_bucket + (f_ntm ^ ntm_flip));
        }
        s.sort();
        n.sort();
        (s, n)
    }

    fn engine_features(b: &Board, persp: Color) -> Vec<usize> {
        let k = b.sq_piece.iter().position(|&s| s == Some((Piece::King, persp))).unwrap() as u8;
        let slot = king_bucket(persp, k);
        let mut v: Vec<usize> = (0..64u8)
            .filter_map(|sq| b.sq_piece[sq as usize].map(|(p, c)| feature_index(persp, slot, p, c, sq)))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn features_match_bullet() {
        for fen in [
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1",
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R b KQkq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            "8/8/3k4/8/8/4K3/8/R6r b - - 0 1",
            "2kr3r/ppp2ppp/8/8/8/8/PPP2PPP/2KR3R w - - 0 1",
            "6k1/8/8/8/8/8/8/1K6 b - - 0 1",
        ] {
            let b = board_from(fen);
            let (s, n) = bullet_features(&b);
            assert_eq!(engine_features(&b, b.side), s, "stm features, {fen}");
            assert_eq!(engine_features(&b, b.side.flip()), n, "ntm features, {fen}");
            assert!(s.iter().chain(&n).all(|&f| f < INPUTS));
        }
    }

    #[test]
    fn simd_matches_scalar() {
        let mut next = xorshift(0x9E3779B97F4A7C15);
        for trial in 0..64 {
            let mut acc_ref = [0i16; HL];
            for v in acc_ref.iter_mut() {
                *v = ((next() % 4096) as i32 - 1024) as i16;
            }
            let mut acc_simd = acc_ref;
            let row: Vec<i16> = (0..HL).map(|_| (next() % 512) as i16 - 256).collect();
            let sub = trial & 1 == 0;
            acc_addsub_scalar(&mut acc_ref, &row, sub);
            if sub { acc_sub(&mut acc_simd, &row) } else { acc_add(&mut acc_simd, &row) }
            assert_eq!(acc_ref, acc_simd, "trial {trial}");
        }
    }

    #[test]
    fn l1_forward_matches_dense() {
        let mut next = xorshift(0x2545F4914F6CDD1D);
        let dense = |us: &[i16; HL], them: &[i16; HL], w: &[i8]| -> [i64; L1] {
            let mut out = [0i64; L1];
            for o in 0..L1 {
                for i in 0..2 * HL {
                    let x = if i < HL { us[i] } else { them[i - HL] };
                    let c = (x as i64).clamp(0, QA as i64);
                    out[o] += c * c * w[i * L1 + o] as i64;
                }
            }
            out
        };
        for trial in 0..40 {
            let zero_pct = [0u64, 50, 88, 99, 100][trial % 5];
            let mut halves = [[0i16; HL]; 2];
            for v in halves.iter_mut().flatten() {
                *v = if next() % 100 < zero_pct { -5 } else { (next() % 400) as i16 - 50 };
            }
            let w: Vec<i8> = (0..2 * HL * L1).map(|_| next() as i8).collect();
            let mut got = [0i64; L1];
            l1_forward(&halves[0], &halves[1], &w, &mut got);
            assert_eq!(got, dense(&halves[0], &halves[1], &w), "trial {trial}");
        }
        // Worst case for the i32 partial sums: every input saturated, extreme weights.
        for wv in [i8::MIN, i8::MAX] {
            let w = vec![wv; 2 * HL * L1];
            let mut got = [0i64; L1];
            l1_forward(&[i16::MAX; HL], &[QA as i16; HL], &w, &mut got);
            assert_eq!(got, [2 * HL as i64 * (QA * QA) as i64 * wv as i64; L1]);
        }
    }

    /// The whole forward pass from the raw file layout, written as plainly as
    /// possible: accumulators from bullet's feature list, then the layers as the
    /// trainer defines them (with the quantised weights dequantised).
    fn reference_eval(file: &[u8], b: &Board) -> f32 {
        let i16_at = |i: usize| i16::from_le_bytes([file[2 * i], file[2 * i + 1]]) as f32;
        let mut off = 0;
        let l0w = off; off += N_L0W * 2;
        let l0b = off; off += HL * 2;
        let l1w = off; off += N_L1W;
        let l1b = off; off += OUTPUT_BUCKETS * L1 * 4;
        let l2w = off; off += N_L2W;
        let l2b = off; off += OUTPUT_BUCKETS * L2 * 4;
        let outw = off; off += N_OUTW;
        let outb = off;
        let i8_at = |p: usize| file[p] as i8 as f32 / QB as f32;
        let f32_at = |p: usize| f32::from_le_bytes(file[p..p + 4].try_into().unwrap());

        let (s, n) = bullet_features(b);
        let ft = |feats: &[usize]| -> Vec<f32> {
            (0..HL)
                .map(|h| {
                    let mut v = i16_at(l0b / 2 + h);
                    for &f in feats { v += i16_at(l0w / 2 + f * HL + h); }
                    screlu_f(v / QA as f32)
                })
                .collect()
        };
        let input: Vec<f32> = [ft(&s), ft(&n)].concat();
        let ob = output_bucket(b.occupied().count_ones());
        let h1: Vec<f32> = (0..L1)
            .map(|o| {
                let row = (ob * L1 + o) * 2 * HL;
                let x: f32 = (0..2 * HL).map(|i| input[i] * i8_at(l1w + row + i)).sum();
                screlu_f(x + f32_at(l1b + 4 * (ob * L1 + o)))
            })
            .collect();
        let h2: Vec<f32> = (0..L2)
            .map(|j| {
                let row = (ob * L2 + j) * L1;
                let x: f32 = (0..L1).map(|o| h1[o] * i8_at(l2w + row + o)).sum();
                screlu_f(x + f32_at(l2b + 4 * (ob * L2 + j)))
            })
            .collect();
        let out: f32 = (0..L2).map(|j| h2[j] * i8_at(outw + ob * L2 + j)).sum::<f32>() + f32_at(outb + 4 * ob);
        out * SCALE
    }

    #[test]
    fn forward_pass_matches_reference() {
        load_embedded();
        for fen in [
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R b KQkq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            "2kr3r/ppp2ppp/8/8/8/8/PPP2PPP/2KR3R b - - 0 1",
        ] {
            let mut b = board_from(fen);
            let want = reference_eval(EMBEDDED_NET, &b);
            let got = evaluate(&mut b);
            // The reference sums in a different order (and in floats from the start).
            assert!((got as f32 - want).abs() <= 2.0, "{fen}: engine {got}, reference {want}");
        }
    }

    #[test]
    #[ignore]
    fn bench_eval() {
        use std::hint::black_box;
        use std::time::Instant;
        load_embedded();
        let path = std::env::var("EREBUS_BENCH_FENS").expect("set EREBUS_BENCH_FENS");
        let mut boards: Vec<Board> = std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter_map(Board::from_fen)
            .take(64)
            .collect();
        let net_arc = current_net().unwrap();
        let net = &*net_arc;
        let reps = 2000;
        let n = (reps * boards.len()) as f64;
        let mut time = |name: &str, f: &mut dyn FnMut(&mut Board)| {
            let t = Instant::now();
            for _ in 0..reps {
                for b in boards.iter_mut() {
                    f(black_box(b));
                }
            }
            println!("{name:<13}: {:7.1} ns", t.elapsed().as_nanos() as f64 / n);
        };

        time("forward pass", &mut |b| {
            black_box(evaluate(b));
        });
        time("full rebuild", &mut |b| {
            let mut acc = Accumulator::zeroed();
            refresh_one(net, &b.sq_piece, Color::White, &mut acc);
            black_box(&acc);
        });
    }

    fn assert_acc_fresh(b: &mut Board) {
        let sq_piece = b.sq_piece;
        let (net, acc) = b.nnue_state().unwrap();
        let mut want = DualAccumulator::zeroed();
        refresh_all(net, &sq_piece, &mut want);
        assert!(*acc == want, "lazy accumulator differs from a full refresh");
    }

    fn lazy_walk(b: &mut Board, depth: u32, visited: &mut u64) {
        use crate::movegen::MoveGen;
        use crate::moves::MoveList;

        *visited += 1;
        if depth == 0 || visited.is_multiple_of(3) {
            assert_acc_fresh(b);
        }
        if depth == 0 {
            return;
        }
        let mut moves = MoveList::new();
        MoveGen::generate_all(b, &mut moves);
        for i in 0..moves.len() {
            b.make_move(moves[i]);
            lazy_walk(b, depth - 1, visited);
            b.unmake_move();
        }
        if visited.is_multiple_of(5) {
            assert_acc_fresh(b);
        }
    }

    #[test]
    fn lazy_accumulators_match_refresh() {
        load_embedded();
        for (fen, depth) in [
            ("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1", 3),
            ("rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8", 3),
            // Kings walking across the d/e line exercise the mirrored slots.
            ("8/8/3k4/8/8/4K3/8/R6r w - - 0 1", 4),
            ("8/8/8/2k2K2/8/8/8/8 w - - 0 1", 5),
        ] {
            let mut b = board_from(fen);
            let mut visited = 0;
            lazy_walk(&mut b, depth, &mut visited);
            assert_acc_fresh(&mut b);
        }
    }

    #[test]
    fn lazy_accumulators_survive_a_long_line() {
        load_embedded();
        let mut b = board_from("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1");
        let shuffle = ["g1f3", "g8f6", "f3g1", "f6g8"];
        let plies = 300;
        for i in 0..plies {
            let mv = b.find_uci_move(shuffle[i % 4]).expect("legal shuffle move");
            b.make_move(mv);
            if i % 50 == 0 {
                assert_acc_fresh(&mut b);
            }
        }
        assert_acc_fresh(&mut b);
        for i in 0..plies {
            b.unmake_move();
            if i % 7 == 0 {
                assert_acc_fresh(&mut b);
            }
        }
        assert_acc_fresh(&mut b);
    }

    /// With no castling rights, mirroring the board left-right must not change the
    /// eval at all: the features are horizontally mirrored by construction.
    #[test]
    fn horizontal_mirror_is_exact() {
        load_embedded();
        let mirror_fen = |fen: &str| -> String {
            let mut parts: Vec<String> = fen.split(' ').map(str::to_string).collect();
            parts[0] = parts[0].split('/').map(|r| {
                let mut cells = Vec::new();
                for ch in r.chars() {
                    match ch.to_digit(10) {
                        Some(d) => cells.extend(std::iter::repeat_n('1', d as usize)),
                        None => cells.push(ch),
                    }
                }
                cells.reverse();
                cells.into_iter().collect::<String>()
            }).collect::<Vec<_>>().join("/");
            parts.join(" ")
        };
        for fen in [
            "r1bq1rk1/pp2bppp/2n1pn2/3p4/2PP4/2N1PN2/PP3PPP/R2QKB1R w - - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            "2kr3r/ppp2ppp/2n5/8/3P4/8/PPP2PPP/2KR3R b - - 0 1",
            "6k1/5ppp/8/8/8/8/5PPP/6K1 w - - 0 1",
        ] {
            let a = evaluate(&mut board_from(fen));
            let b = evaluate(&mut board_from(&mirror_fen(fen)));
            assert_eq!(a, b, "{fen} vs its mirror");
        }
    }

    /// Swapping colours (flip ranks, swap case, other side to move) must not change
    /// the side-to-move-relative eval either.
    #[test]
    fn colour_flip_is_exact() {
        load_embedded();
        let flip_fen = |fen: &str| -> String {
            let parts: Vec<&str> = fen.split(' ').collect();
            let board = parts[0].split('/').rev().map(|r| {
                r.chars().map(|c| if c.is_ascii_uppercase() { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() })
                    .collect::<String>()
            }).collect::<Vec<_>>().join("/");
            let stm = if parts[1] == "w" { "b" } else { "w" };
            format!("{board} {stm} - - 0 1")
        };
        for fen in [
            "r1bq1rk1/pp2bppp/2n1pn2/3p4/2PP4/2N1PN2/PP3PPP/R2QKB1R w - - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 b - - 0 1",
        ] {
            let a = evaluate(&mut board_from(fen));
            let b = evaluate(&mut board_from(&flip_fen(fen)));
            assert_eq!(a, b, "{fen} vs its colour flip");
        }
    }

    #[test]
    fn startpos_eval_is_small() {
        load_embedded();
        let e = evaluate(&mut board_from("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"));
        assert!(e.abs() < 150, "startpos eval {e} out of sane range");
    }

    #[test]
    fn massive_material_advantage_is_detected() {
        load_embedded();
        let e = evaluate(&mut board_from("4k3/8/8/8/8/8/8/QQQQK3 w - - 0 1"));
        assert!(e > 800, "QQQQ vs k should be winning for White, got {e}");
        let e = evaluate(&mut board_from("4k3/8/8/8/8/8/8/QQQQK3 b - - 0 1"));
        assert!(e < -800, "QQQQ vs k, Black to move, got {e}");
    }
}
