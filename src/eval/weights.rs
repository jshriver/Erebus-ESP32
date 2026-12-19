//! Evaluation weights.
//!
//! The starting point is the Texel-tuned weight set of Berserk 4.7.0's hand-crafted
//! evaluation (Jay Honnold, GPL-3.0), whose structure `eval.rs` follows. Tables are
//! kept in Berserk's layout so the two can be compared line by line:
//!
//! * 32-entry PSQTs are indexed `(7 - relative_rank) * 4 + min(file, 7 - file)`, so
//!   the first row is the far (8th) rank as seen by the side that owns the piece.
//! * "Adjusted rank" tables (`PASSED_PAWN`, `CONNECTED_PAWN`, `PAWN_SHELTER`, ...) are
//!   indexed by `7 - relative_rank`: index 1 is the 7th rank, index 6 the 2nd.
//! * A score packs a middlegame and an endgame value (see [`Score`]).

use super::{s, Score};

pub const MATERIAL_VALUES: [Score; 6] = [s(100, 100), s(325, 325), s(325, 325), s(550, 550), s(1000, 1000), s(0, 0)];

pub const BISHOP_PAIR: Score = s(21, 103);

/// `[enemy king on the same half (files a-d / e-h) as the piece][square index]`.
#[rustfmt::skip]
pub const PAWN_PSQT: [[Score; 32]; 2] = [[
    s(   0,   0), s(   0,   0), s(   0,   0), s(   0,   0),
    s( 126, 226), s( 112, 264), s(  77, 257), s( 114, 216),
    s( 108, 184), s(  83, 203), s(  97, 146), s( 101, 114),
    s( 105, 163), s( 103, 146), s(  80, 129), s(  76, 114),
    s(  98, 133), s(  89, 134), s(  84, 120), s(  96, 112),
    s(  90, 123), s(  89, 127), s(  89, 119), s(  90, 127),
    s(  96, 128), s( 105, 130), s( 104, 127), s( 106, 121),
    s(   0,   0), s(   0,   0), s(   0,   0), s(   0,   0),
], [
    s(   0,   0), s(   0,   0), s(   0,   0), s(   0,   0),
    s( 179, 169), s(  68, 183), s( 183, 167), s( 100, 223),
    s( 126, 126), s( 131, 114), s( 147,  86), s( 111, 104),
    s(  93, 123), s( 111, 120), s(  87, 105), s( 105, 103),
    s(  80, 114), s(  92, 120), s(  87, 109), s( 107, 106),
    s(  56, 112), s(  95, 114), s(  92, 114), s(  99, 122),
    s(  63, 122), s( 112, 121), s( 103, 124), s( 104, 136),
    s(   0,   0), s(   0,   0), s(   0,   0), s(   0,   0),
]];

#[rustfmt::skip]
pub const KNIGHT_PSQT: [[Score; 32]; 2] = [[
    s(-186,  83), s(-201, 115), s(-171, 134), s(-117, 109),
    s(-105, 123), s( -86, 129), s( -57, 117), s( -50, 117),
    s( -38,  99), s( -48, 112), s( -54, 125), s( -64, 131),
    s( -53, 128), s( -46, 125), s( -33, 125), s( -42, 134),
    s( -53, 124), s( -49, 122), s( -31, 134), s( -40, 136),
    s( -77,  98), s( -66, 100), s( -53, 106), s( -58, 125),
    s( -89, 100), s( -70,  97), s( -65, 105), s( -56, 105),
    s(-111, 102), s( -73, 102), s( -70, 104), s( -63, 114),
], [
    s(-227, -93), s(-259,  80), s(-122,  68), s( -48, 100),
    s( -68,  52), s(  -2,  82), s( -34, 112), s( -60, 117),
    s( -16,  73), s( -65,  95), s(  -2,  72), s( -29, 107),
    s( -32, 111), s( -33, 108), s( -24, 117), s( -36, 131),
    s( -44, 123), s( -49, 118), s( -25, 133), s( -42, 146),
    s( -52,  95), s( -38,  91), s( -46,  99), s( -43, 120),
    s( -56,  98), s( -42,  96), s( -57, 100), s( -57, 102),
    s( -67, 106), s( -78, 105), s( -58,  98), s( -52, 112),
]];

#[rustfmt::skip]
pub const BISHOP_PSQT: [[Score; 32]; 2] = [[
    s( -29, 167), s( -44, 182), s( -33, 168), s( -57, 186),
    s(   0, 165), s( -15, 148), s(  27, 155), s(   5, 177),
    s(  19, 168), s(  25, 164), s( -12, 147), s(  25, 157),
    s(  13, 163), s(  43, 159), s(  29, 164), s(  28, 183),
    s(  36, 148), s(  24, 164), s(  39, 160), s(  47, 158),
    s(  32, 140), s(  54, 153), s(  33, 136), s(  39, 154),
    s(  41, 135), s(  36, 105), s(  50, 127), s(  28, 145),
    s(  26, 110), s(  52, 130), s(  37, 153), s(  41, 151),
], [
    s( -62, 117), s(  52, 149), s( -37, 154), s( -74, 163),
    s(  10, 114), s( -28, 146), s(  -4, 166), s(  24, 148),
    s(  49, 153), s(  18, 157), s(  15, 150), s(  26, 161),
    s(  14, 153), s(  41, 155), s(  48, 162), s(  45, 162),
    s(  54, 126), s(  43, 152), s(  48, 162), s(  43, 163),
    s(  49, 131), s(  64, 141), s(  45, 137), s(  41, 167),
    s(  48, 106), s(  49, 106), s(  48, 140), s(  40, 146),
    s(  50,  84), s(  37, 162), s(  31, 157), s(  48, 149),
]];

#[rustfmt::skip]
pub const ROOK_PSQT: [[Score; 32]; 2] = [[
    s(-129, 294), s(-122, 301), s(-117, 301), s(-150, 303),
    s(-122, 285), s(-131, 299), s(-114, 297), s( -91, 278),
    s(-143, 297), s(-107, 292), s(-118, 292), s(-114, 286),
    s(-131, 306), s(-120, 303), s(-100, 303), s(-105, 281),
    s(-133, 298), s(-129, 300), s(-123, 293), s(-115, 289),
    s(-139, 286), s(-127, 272), s(-122, 275), s(-121, 275),
    s(-132, 263), s(-129, 269), s(-117, 266), s(-112, 259),
    s(-132, 277), s(-124, 268), s(-123, 272), s(-115, 261),
], [
    s( -53, 274), s(-134, 317), s(-179, 317), s(-115, 293),
    s( -85, 262), s( -85, 276), s( -98, 277), s(-121, 278),
    s(-114, 268), s( -56, 264), s( -88, 263), s( -74, 259),
    s(-113, 278), s( -74, 277), s( -91, 272), s( -89, 276),
    s(-131, 269), s(-108, 270), s(-115, 273), s(-102, 278),
    s(-117, 240), s( -91, 238), s(-110, 248), s(-104, 262),
    s(-112, 241), s( -86, 224), s(-107, 239), s(-104, 247),
    s(-128, 251), s(-102, 246), s(-118, 248), s(-105, 247),
]];

#[rustfmt::skip]
pub const QUEEN_PSQT: [[Score; 32]; 2] = [[
    s( -83, 496), s(   5, 400), s(  50, 398), s(  40, 429),
    s(  -4, 429), s(  25, 380), s(  37, 419), s(  29, 427),
    s(  30, 396), s(  41, 382), s(  39, 406), s(  56, 413),
    s(  26, 416), s(  35, 431), s(  43, 429), s(  37, 433),
    s(  35, 389), s(  22, 440), s(  28, 426), s(  19, 451),
    s(  26, 374), s(  31, 392), s(  29, 409), s(  22, 410),
    s(  30, 340), s(  28, 353), s(  35, 355), s(  34, 371),
    s(  14, 361), s(  12, 360), s(  17, 364), s(  20, 368),
], [
    s(  89, 391), s( 157, 371), s( -54, 492), s(  65, 385),
    s(  75, 379), s(  61, 381), s(  55, 401), s(  26, 442),
    s(  78, 371), s(  71, 350), s(  80, 386), s(  63, 411),
    s(  33, 414), s(  49, 420), s(  66, 386), s(  44, 434),
    s(  41, 387), s(  43, 402), s(  47, 404), s(  25, 448),
    s(  38, 348), s(  51, 368), s(  45, 391), s(  27, 406),
    s(  50, 306), s(  53, 299), s(  48, 323), s(  38, 367),
    s(  48, 323), s(   8, 361), s(  14, 341), s(  24, 348),
]];

#[rustfmt::skip]
pub const KING_PSQT: [[Score; 32]; 2] = [[
    s( 250,-196), s(  78, -65), s(  -4, -46), s( 126, -77),
    s(-136,  67), s(-155, 133), s( -86,  96), s( -31,  49),
    s(  -8,  43), s( -77, 117), s( -24,  96), s( -80,  98),
    s(  -9,  36), s( -25,  85), s( -56,  82), s( -62,  69),
    s( -32,  14), s( -11,  47), s(   9,  35), s( -53,  37),
    s( -20, -20), s(  -4,  17), s( -14,  12), s( -35,   6),
    s(  11, -42), s( -22,  19), s( -27,   0), s( -34,  -9),
    s(  25,-106), s(  26, -55), s(  14, -59), s( -42, -56),
], [
    s( -42,-169), s(-246,  30), s(  -8, -54), s( -29, -72),
    s(-230,  14), s(-105, 116), s(-153, 100), s( 155,   9),
    s(-112,  24), s(  27, 112), s( 139,  89), s(  38,  94),
    s( -86,   9), s(   5,  74), s(   6,  85), s( -14,  72),
    s( -82,  -5), s( -55,  45), s(   2,  41), s( -26,  41),
    s(  -5, -21), s(  19,  20), s(  -2,  19), s(   0,  13),
    s(  15, -23), s(   8,  22), s( -12,  10), s( -28,  -2),
    s(  23, -75), s(  21, -23), s(   4, -35), s( -31, -49),
]];

/// Outposts on relative ranks 6, 5, 4 (rows), files a-d mirrored (columns).
#[rustfmt::skip]
pub const KNIGHT_POST_PSQT: [Score; 12] = [
    s( -54,  15), s(   5,  22), s(  32,  34), s(  67,  45),
    s(  15,  -1), s(  42,  22), s(  33,  32), s(  47,  45),
    s(  24,  -4), s(  37,  13), s(  21,  18), s(  22,  23),
];

#[rustfmt::skip]
pub const BISHOP_POST_PSQT: [Score; 12] = [
    s( -10,   4), s(  26,   3), s(  66,  16), s(  68,   8),
    s(   4,  -1), s(  25,  14), s(  46,   5), s(  57,  12),
    s(  -5,  20), s(  46,   8), s(  34,  13), s(  44,  24),
];

#[rustfmt::skip]
pub const KNIGHT_MOBILITIES: [Score; 9] = [
    s(-133,  26), s( -87, 115), s( -68, 160), s( -53, 175),
    s( -44, 190), s( -35, 203), s( -26, 209), s( -17, 211),
    s(  -7, 203),
];

#[rustfmt::skip]
pub const BISHOP_MOBILITIES: [Score; 14] = [
    s(  -3, 117), s(  21, 150), s(  39, 177), s(  45, 200),
    s(  54, 209), s(  58, 225), s(  60, 232), s(  63, 236),
    s(  62, 241), s(  68, 242), s(  76, 241), s(  85, 236),
    s(  87, 244), s( 101, 227),
];

#[rustfmt::skip]
pub const ROOK_MOBILITIES: [Score; 15] = [
    s( -90, -29), s(-113, 235), s( -92, 273), s( -88, 274),
    s( -91, 297), s( -85, 305), s( -92, 313), s( -88, 313),
    s( -84, 320), s( -78, 326), s( -75, 330), s( -81, 340),
    s( -76, 344), s( -70, 352), s( -65, 348),
];

#[rustfmt::skip]
pub const QUEEN_MOBILITIES: [Score; 28] = [
    s(-1894,-1387), s( -93,-254), s( -31, 223), s(  -9, 383),
    s(   6, 427), s(  16, 441), s(  13, 477), s(  16, 503),
    s(  19, 521), s(  24, 528), s(  26, 534), s(  33, 536),
    s(  30, 544), s(  36, 543), s(  34, 548), s(  42, 540),
    s(  41, 546), s(  38, 549), s(  46, 538), s(  58, 511),
    s(  71, 478), s(  78, 454), s( 108, 422), s( 126, 354),
    s( 102, 355), s( 161, 267), s(  35, 252), s( 325,   3),
];

#[rustfmt::skip]
pub const KING_MOBILITIES: [Score; 9] = [
    s(   5, -22), s(   2,  11), s(  -1,  16),
    s(  -1,  15), s(  -1,   8), s(  -2,  -6),
    s(  -1,  -9), s(   2, -21), s(   4, -58),
];

pub const MINOR_BEHIND_PAWN: Score = s(6, 14);
pub const KNIGHT_OUTPOST_REACHABLE: Score = s(11, 22);
pub const BISHOP_OUTPOST_REACHABLE: Score = s(7, 7);
pub const BISHOP_TRAPPED: Score = s(-121, -289);
pub const ROOK_TRAPPED: Score = s(-43, -30);
pub const BAD_BISHOP_PAWNS: Score = s(-1, -5);
pub const DRAGON_BISHOP: Score = s(25, 21);
pub const ROOK_OPEN_FILE_OFFSET: Score = s(11, 11);
pub const ROOK_OPEN_FILE: Score = s(30, 18);
pub const ROOK_SEMI_OPEN: Score = s(18, 7);
pub const ROOK_TO_OPEN: Score = s(18, 23);
pub const QUEEN_OPPOSITE_ROOK: Score = s(-16, 2);
pub const QUEEN_ROOK_BATTERY: Score = s(4, 57);

pub const DEFENDED_PAWN: Score = s(13, 10);
pub const DOUBLED_PAWN: Score = s(19, -42);
pub const ISOLATED_PAWN: [Score; 4] = [s(1, -12), s(-1, -17), s(-6, -7), s(2, -10)];
pub const OPEN_ISOLATED_PAWN: Score = s(-6, -12);
pub const BACKWARDS_PAWN: Score = s(-8, -18);

/// `[file a-d mirrored][7 - relative rank]`.
#[rustfmt::skip]
pub const CONNECTED_PAWN: [[Score; 8]; 4] = [
    [s(0, 0), s(70, 20), s(-1, 34), s(0, 9), s(-1, -1), s(3, 2), s(4, -4), s(0, 0)],
    [s(0, 0), s(77, 31), s(19, 43), s(6, 15), s(12, 3), s(8, 0), s(0, 2), s(0, 0)],
    [s(0, 0), s(83, 85), s(35, 48), s(14, 15), s(6, 4), s(6, 4), s(1, -3), s(0, 0)],
    [s(0, 0), s(60, 92), s(32, 54), s(12, 18), s(7, 10), s(6, 6), s(8, 5), s(0, 0)],
];

#[rustfmt::skip]
pub const CANDIDATE_PASSER: [Score; 8] = [
    s(   0,   0), s(   0,   0), s( 224, 168), s(  20,  96),
    s( -13,  80), s( -23,  55), s( -38,  27), s(   0,   0),
];
pub const CANDIDATE_EDGE_DISTANCE: Score = s(4, -18);

#[rustfmt::skip]
pub const PASSED_PAWN: [Score; 8] = [
    s(   0,   0), s( 157, 251), s(  55, 217), s(  19, 133),
    s( -12,  89), s( -15,  45), s( -10,  43), s(   0,   0),
];
pub const PASSED_PAWN_EDGE_DISTANCE: Score = s(-1, -12);
pub const PASSED_PAWN_KING_PROXIMITY: Score = s(-9, 26);
pub const PASSED_PAWN_ADVANCE_DEFENDED: [Score; 5] = [s(0, 0), s(73, 309), s(10, 163), s(6, 56), s(11, 10)];
pub const PASSED_PAWN_ENEMY_SLIDER_BEHIND: Score = s(29, -135);
pub const PASSED_PAWN_SQ_RULE: Score = s(0, 440);
pub const PASSED_PAWN_UNSUPPORTED: Score = s(-28, -5);
pub const PASSED_PAWN_OUTSIDE_V_KNIGHT: Score = s(-8, 105);

/// Indexed by the attacked piece type (pawn .. king).
pub const KNIGHT_THREATS: [Score; 6] = [s(0, 22), s(-5, 54), s(38, 44), s(94, 16), s(80, -53), s(0, 0)];
pub const BISHOP_THREATS: [Score; 6] = [s(4, 23), s(26, 42), s(-66, 81), s(78, 25), s(69, 25), s(121, 1596)];
pub const ROOK_THREATS: [Score; 6] = [s(0, 26), s(34, 49), s(38, 63), s(5, 21), s(56, -50), s(261, 1128)];
pub const KING_THREAT: Score = s(14, 39);
pub const PAWN_THREAT: Score = s(95, 45);
pub const PAWN_PUSH_THREAT: Score = s(21, 23);
pub const PAWN_PUSH_THREAT_PINNED: Score = s(21, 127);
pub const HANGING_THREAT: Score = s(11, 24);
pub const KNIGHT_CHECK_QUEEN: Score = s(15, -1);
pub const BISHOP_CHECK_QUEEN: Score = s(24, 24);
pub const ROOK_CHECK_QUEEN: Score = s(22, 6);

pub const SPACE: i32 = 131;

/// `[our piece type][their piece type]`, lower triangle.
#[rustfmt::skip]
pub const IMBALANCE: [[Score; 5]; 5] = [
    [s(0, 0), s(0, 0), s(0, 0), s(0, 0), s(0, 0)],
    [s(10, 29), s(0, 0), s(0, 0), s(0, 0), s(0, 0)],
    [s(6, 23), s(-6, -29), s(0, 0), s(0, 0), s(0, 0)],
    [s(5, 44), s(-34, -10), s(-8, 5), s(0, 0), s(0, 0)],
    [s(57, 65), s(-71, 69), s(-28, 128), s(-263, 247), s(0, 0)],
];

/// `[file a-d mirrored][7 - relative rank of our most backward shelter pawn, 0 = none]`.
#[rustfmt::skip]
pub const PAWN_SHELTER: [[Score; 8]; 4] = [
    [s(-25, -3), s(33, 107), s(-5, 62), s(-16, 9), s(9, -6), s(42, -33), s(38, -59), s(0, 0)],
    [s(-51, 1), s(-10, 83), s(-23, 57), s(-36, 24), s(-30, 7), s(29, -23), s(38, -38), s(0, 0)],
    [s(-26, -12), s(-2, 100), s(-42, 46), s(-16, 11), s(-15, -4), s(-5, -10), s(32, -22), s(0, 0)],
    [s(-45, 22), s(19, 80), s(-72, 44), s(-38, 38), s(-32, 29), s(-20, 16), s(-32, 26), s(0, 0)],
];

/// `[file a-d mirrored][7 - relative rank of their most advanced pawn, 0 = none]`.
#[rustfmt::skip]
pub const PAWN_STORM: [[Score; 8]; 4] = [
    [s(-25, -13), s(-28, -3), s(-26, -7), s(-32, 6), s(-66, 36), s(65, 89), s(318, 89), s(0, 0)],
    [s(-16, 2), s(3, -6), s(3, -5), s(-13, 10), s(-32, 23), s(-33, 91), s(111, 153), s(0, 0)],
    [s(27, -5), s(29, -12), s(25, -5), s(9, 3), s(-12, 16), s(-42, 78), s(71, 113), s(0, 0)],
    [s(-4, -6), s(5, -14), s(18, -13), s(5, -13), s(-19, 1), s(-29, 53), s(-61, 150), s(0, 0)],
];

#[rustfmt::skip]
pub const BLOCKED_PAWN_STORM: [Score; 8] = [
    s(-11, -46), s(43, -58), s(21, -41), s(20, -35), s(6, -31), s(7, -100), s(0, 0), s(0, 0),
];

pub const CAN_CASTLE: Score = s(47, -20);

pub const COMPLEXITY_PAWNS: i32 = 2;
pub const COMPLEXITY_PAWNS_BOTH_SIDES: i32 = 83;
pub const COMPLEXITY_OFFSET: i32 = -106;

/// King-danger units (not scores), indexed by attacker type (pawn .. queen).
pub const KS_ATTACKER_WEIGHTS: [i32; 5] = [0, 33, 32, 19, 25];
pub const KS_WEAK_SQS: i32 = 78;
pub const KS_PINNED: i32 = 74;
pub const KS_KNIGHT_CHECK: i32 = 279;
pub const KS_BISHOP_CHECK: i32 = 311;
pub const KS_ROOK_CHECK: i32 = 272;
pub const KS_QUEEN_CHECK: i32 = 213;
pub const KS_UNSAFE_CHECK: i32 = 57;
pub const KS_ENEMY_QUEEN: i32 = -190;
pub const KS_KNIGHT_DEFENSE: i32 = -87;

pub const TEMPO: i32 = 43;
