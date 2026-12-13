//! Single-core UCI loop for bare metal (no threads, no stdin).
//!
//! Console bytes come from `sys::read_byte()`. The search runs on the calling core;
//! while it runs, the searcher polls the console (see [`crate::search::InputPoll`]) so
//! `stop`, `ponderhit` and `isready` still work. Any other command that arrives
//! mid-search is queued and handled after `bestmove`.

use core::sync::atomic::{AtomicBool, Ordering};

use alloc::collections::VecDeque;
use alloc::sync::Arc;

use crate::prelude::*;
use crate::board::Board;
use crate::search::{SearchTables, Searcher};
use crate::sync::{AtomicU64, SpinLock};
use crate::sys::{self, Instant};
use crate::syzygy::SyzygyTb;
use crate::tt::TranspositionTable;
use crate::uci::{
    apply_global_option, bestmove_line, cmd_eval, cmd_perft, cmd_position, cmd_uci,
    parse_hash_mb, parse_limits, parse_move_overhead, parse_multipv, parse_setoption,
    HASH_DEFAULT_MB, MOVE_OVERHEAD_DEFAULT,
};

/// Longest accepted command line. `position startpos moves ...` for a 300-ply game
/// is ~1.5 KB; anything past this is dropped rather than growing without bound.
const MAX_LINE: usize = 16 * 1024;

struct Input {
    partial: String,
    queue:   VecDeque<String>,
}

static INPUT: SpinLock<Input> = SpinLock::new(Input { partial: String::new(), queue: VecDeque::new() });

/// Move every pending console byte into `partial`, completing lines into `queue`.
fn pump(input: &mut Input) {
    while let Some(b) = sys::read_byte() {
        match b {
            b'\n' | b'\r' => {
                if !input.partial.trim().is_empty() {
                    let line = core::mem::take(&mut input.partial);
                    input.queue.push_back(line);
                } else {
                    input.partial.clear();
                }
            }
            _ if input.partial.len() < MAX_LINE => input.partial.push(b as char),
            _ => {}
        }
    }
}

/// Block until a full command line is available.
fn next_line() -> String {
    loop {
        {
            let mut input = INPUT.lock();
            pump(&mut input);
            if let Some(line) = input.queue.pop_front() {
                return line;
            }
        }
        sys::idle();
    }
}

/// Mid-search console handling. `isready`, `stop` and `ponderhit` act at once (the
/// latter two can only mean the running search). Everything else waits, in order,
/// for the search to finish.
fn poll_during_search(stop: &AtomicBool, ponderhit: &AtomicBool) {
    let mut input = INPUT.lock();
    pump(&mut input);
    if input.queue.is_empty() {
        return;
    }
    let mut deferred = VecDeque::new();
    while let Some(line) = input.queue.pop_front() {
        let cmd = line.split_whitespace().next().unwrap_or("");
        match cmd {
            "isready" => outln!("readyok"),
            "stop" => stop.store(true, Ordering::Relaxed),
            "ponderhit" => ponderhit.store(true, Ordering::Relaxed),
            "quit" => {
                stop.store(true, Ordering::Relaxed);
                deferred.push_back(line);
            }
            _ => deferred.push_back(line),
        }
    }
    input.queue = deferred;
}

pub struct BareUci {
    board:         Board,
    tt:            Arc<TranspositionTable>,
    tb:            Arc<Option<SyzygyTb>>,
    tables:        Option<SearchTables>,
    stop:          Arc<AtomicBool>,
    ponderhit:     Arc<AtomicBool>,
    nodes:         Arc<AtomicU64>,
    tbhits:        Arc<AtomicU64>,
    hash_mb:       usize,
    ponder:        bool,
    move_overhead: u64,
    multi_pv:      usize,
    position_at:   Option<Instant>,
}

impl Default for BareUci {
    fn default() -> Self {
        Self::new()
    }
}

impl BareUci {
    /// Needs a net already loaded (`nnue::load_from` / `load_bytes`).
    pub fn new() -> Self {
        BareUci {
            board:         Board::start_pos(),
            tt:            Arc::new(TranspositionTable::new(HASH_DEFAULT_MB)),
            tb:            Arc::new(None),
            tables:        None,
            stop:          Arc::new(AtomicBool::new(false)),
            ponderhit:     Arc::new(AtomicBool::new(false)),
            nodes:         Arc::new(AtomicU64::new(0)),
            tbhits:        Arc::new(AtomicU64::new(0)),
            hash_mb:       HASH_DEFAULT_MB,
            ponder:        false,
            move_overhead: MOVE_OVERHEAD_DEFAULT,
            multi_pv:      1,
            position_at:   None,
        }
    }

    /// Run until `quit`.
    pub fn run(&mut self) {
        loop {
            let line = next_line();
            if !self.handle(&line, Instant::now()) {
                return;
            }
        }
    }

    /// Handle one command line. Returns false on `quit`.
    pub fn handle(&mut self, line: &str, received_at: Instant) -> bool {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some(&cmd) = tokens.first() else { return true };
        let prev_position_at = self.position_at.take();

        match cmd {
            "uci" => cmd_uci(),
            "isready" => outln!("readyok"),
            "ucinewgame" => {
                self.board = Board::start_pos();
                self.tt.clear();
                self.tables = None;
            }
            "setoption" => {
                if let Some((name, value)) = parse_setoption(&tokens) {
                    self.set_option(&name.to_ascii_lowercase(), &value);
                }
            }
            "position" => {
                cmd_position(&mut self.board, &tokens);
                self.position_at = Some(received_at);
            }
            "go" => self.go(&tokens, prev_position_at.unwrap_or(received_at)),
            // Only meaningful while searching; the search loop handles them then.
            "stop" | "ponderhit" => {}
            "quit" => return false,
            "d" => self.board.print(),
            "fen" => outln!("{}", self.board.to_fen()),
            "perft" => cmd_perft(&mut self.board, &tokens),
            "eval" => cmd_eval(&mut self.board),
            "bench" => self.bench(&tokens),
            _ => outln!("info string unknown command: {}", line.trim()),
        }
        true
    }

    fn set_option(&mut self, name: &str, value: &str) {
        match name {
            "hash" => {
                if let Some(mb) = parse_hash_mb(value) {
                    if mb != self.hash_mb {
                        self.resize_hash(mb);
                    }
                }
            }
            "ponder" => self.ponder = value.trim().eq_ignore_ascii_case("true"),
            "multipv" => {
                if let Some(v) = parse_multipv(value) {
                    self.multi_pv = v;
                }
            }
            "moveoverhead" | "move overhead" => {
                if let Some(v) = parse_move_overhead(value) {
                    self.move_overhead = v;
                }
            }
            "threads" | "syzygypath" | "evalfile" => {
                outln!("info string option '{name}' is not supported on this board");
            }
            other => {
                apply_global_option(other, value);
            }
        }
    }

    /// Free the old table before allocating the new one: PSRAM cannot hold both.
    fn resize_hash(&mut self, mb: usize) {
        self.tt = Arc::new(TranspositionTable::new(1));
        self.tt = Arc::new(TranspositionTable::new(mb));
        self.hash_mb = mb;
    }

    fn go(&mut self, tokens: &[&str], start: Instant) {
        self.stop.store(false, Ordering::SeqCst);
        self.ponderhit.store(false, Ordering::SeqCst);
        self.tbhits.store(0, Ordering::SeqCst);
        self.nodes.store(0, Ordering::SeqCst);
        self.tt.new_generation();

        let is_ponder = tokens.contains(&"ponder") && self.ponder;
        let mut limits = parse_limits(tokens, &self.board, is_ponder, self.move_overhead);
        limits.start = Some(start);
        limits.multipv = self.multi_pv;

        let mut searcher = Searcher::new(
            limits,
            Arc::clone(&self.tt),
            Arc::clone(&self.tb),
            Arc::clone(&self.tbhits),
            Arc::clone(&self.nodes),
            Arc::clone(&self.stop),
            Arc::clone(&self.ponderhit),
            self.tables.take().unwrap_or_default(),
            0,
        );
        searcher.set_input_poll(poll_during_search);
        let best = searcher.search(&mut self.board);
        let ponder_mv = searcher.ponder_move();
        self.tables = Some(searcher.into_tables());

        outln!("{}", bestmove_line(&self.board, best, self.ponder.then_some(ponder_mv)));
    }

    /// `bench [depth]`: the desktop bench, for nodes-per-second on this board. The
    /// engine's own table is shrunk meanwhile so two full tables never coexist.
    fn bench(&mut self, tokens: &[&str]) {
        let depth = tokens.get(1).and_then(|d| d.parse().ok()).unwrap_or(crate::bench::DEFAULT_DEPTH);
        let mb = self.hash_mb;
        self.tt = Arc::new(TranspositionTable::new(1));
        crate::bench::run_with_hash(depth, mb);
        self.tt = Arc::new(TranspositionTable::new(mb));
    }
}
