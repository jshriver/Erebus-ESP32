<p align="center">
  <img src="erebus-logo.png" alt="Erebus" width="400">
</p>


# Erebus

A UCI engine that has been a passion project for many years. After many failed attempts in C and C++ (fighting the language), I decided to learn Rust and start from scratch with what I've learned and have a clean slate.  This is the result.  Version 2.1.x  was my initial release and had a barely modified network based on the bullet simple example. Fast to train and learn about NNUE.  Version 2.2.x  is my midlevel attempt, still somewhat simple but much stronger than the mini net.  Goal is to extend this further and eventually implement attack features and other recommendations that modern engines are now using. It is currently rated \#125 on CCRL. 

Enjoy!

Disclosure: AI-assistance.  Initially utilized AI to help with inference code. It also found a bug in my syzygy probing that resulted in the game tree ignoring probe results and instead passed the first legal root move.  Explains some of the funny end games v2.1.1 users might have seen. It also found a 2 line bug that was causing memory alignment issues.

---


### ESP32-S31 (bare metal)

The engine core also builds `no_std` (`--no-default-features`). [`firmware/`](firmware/)
runs it bare metal on an ESP32-S31 (16 MB flash, 32 MB PSRAM), with UCI over UART0. See
[ESP32-S31 (bare metal)](#esp32-s31-bare-metal-no_std) below for flashing, GUI use and the
emulator.

---


## ESP32-S31 (bare metal, `no_std`)

Erebus runs here with no OS: bare metal on an ESP32-S31 with 16 MB flash and 32 MB PSRAM.
It speaks UCI over UART0 (GPIO58 TX, GPIO59 RX, 115200 baud). It uses the same engine
code, evaluation and search as the PC build. Searches give the same node counts as on a PC
with the same hash size.

### How it is put together

The engine in [`src/`](src/) is a library with a `std` feature (on by default):

| | PC (`std`, default) | Board (`default-features = false`) |
|---|---|---|
| Console | stdin / stdout, a reader thread | UART0, polled (`src/uci_bare.rs`) |
| Search | Lazy SMP threads | one core; polls the UART every 16 nodes for `stop` / `ponderhit` / `isready` |
| Evaluation | hand-crafted (no net) | the same; the KPK bitbase is built at boot |
| Syzygy, datagen, genfens | yes | no |
| Hash | default 16 MB, max 1024 | default 16 MB, max 24 MB (in the 32 MB PSRAM) |
| 64-bit atomics | native | `portable-atomic` (RV32 has none) |

The firmware gives the engine a clock, console output and console input through three
functions (`erebus_now_micros`, `erebus_write`, `erebus_read_byte`; see [`src/sys.rs`](src/sys.rs)).

Flash layout ([`firmware/partitions.csv`](firmware/partitions.csv)); the app image can
map only 4 MB of flash, and the rest of the 16 MB is unused:

| Partition | Offset | Size | Holds |
|---|---|---|---|
| nvs | 0x9000 | 24 KB | (unused) |
| factory | 0x10000 | 3.9 MB | firmware |

### Building and flashing

You need stable Rust ≥ 1.95 with the `riscv32imafc-unknown-none-elf` target
(`firmware/rust-toolchain.toml` installs it) and `espflash` 4.x.

```bash
cd firmware
make run           # build, flash firmware + partition table, open the monitor
```

`PORT=/dev/ttyUSB0 make ...` picks the port. Type `uci`, `isready`, `go depth 8`, `bench 6`,
`d` and so on in the monitor.

If your `~/.cargo/config.toml` sets `build.rustflags` (for example `target-cpu=native`), the firmware's
`firmware/.cargo/config.toml` sets `target.<triple>.rustflags`, which takes precedence, so the
x86 flags do not reach this build.

### Using it from a chess GUI

Point the GUI's engine command at the bridge. It joins the GUI to the serial port, waits
until the board is up, and keeps the boot log off the GUI's stdout:

```
/path/to/Erebus-ESP32/firmware/tools/uci-bridge.py /dev/ttyUSB0
```

### Running in the emulator

```bash
cd firmware
make emu        # esp-emu with 32 MB PSRAM; UCI on this terminal
make emu-tcp    # UCI on 127.0.0.1:5555; GUI command: firmware/tools/uci-bridge.py tcp:127.0.0.1:5555
```

`make image` writes the merged 16 MB flash image to `firmware/target/emu/flash.bin`.

The emulator has run all of these:

- boot, `uci` / `isready` / `position` / `go`
- `go infinite` + `stop`
- `isready` answered during a search
- a 38-ply `position ... moves` line sent during a search
- `movetime` and clock-based time management
- the bridge over `--uart-tcp`

A search gives the same nodes, score and PV as the PC build (for example `go depth 7`
from the start position after `e2e4`: 2,979 nodes, score -38, bestmove e7e5).

### Known limits and next steps

- **Speed.** The emulator shows about 18,700 nodes per second (`go depth 11` from the start
  position), against about 7,000 with the NNUE on `main`. Its timing is not exact silicon
  timing, so measure on the board with `bench 6`. The evaluation is plain scalar bitboard
  code; the pawn-structure cache saves about 15 % of the time.
- **UART receive interrupt.** It is off by default (`--features uart-rx-irq` turns it on).
  With esp-hal 1.2.3 on the S31 under esp-emu, the core hangs as soon as the interrupt
  fires, before the handler runs. Polling every 16 nodes takes its place. Worth retrying on
  real silicon or with a newer esp-hal.
- **One core.** The second core could run a Lazy-SMP helper. esp-hal has `CpuControl` for
  the S31. Moving the console to core 0 would also free the search from polling.
- No Syzygy (no filesystem; an SD card would be the way).

---



## Evaluation

This branch (`erebus-esp32-hce`) replaces the NNUE with a hand-crafted evaluation
(HCE), so the engine needs no net and fits easily on a microcontroller.

The evaluation is a port of the classical evaluation of
[Berserk](https://github.com/jhonnold/berserk) 4.7.0 by Jay Honnold, with its
Texel-tuned weights; on random positions it gives bit-for-bit the same scores.
Endgame knowledge from Stockfish 16's classical evaluation is layered on top.
Both are GPL-3.0, like Erebus.

Every term is a tapered middlegame / endgame score, blended by game phase:

| Group | Terms |
|---|---|
| **Material** | Piece values, piece-square tables (one set for pieces on the enemy king's half of the board, one for the other half), bishop pair, second-order material imbalance |
| **Pawns** | Doubled, isolated (more if on an open file), backward, defended, connected / phalanx (by rank and file), candidate passers. Cached per thread by pawn structure |
| **Passed pawns** | Rank and file, king proximity, unsupported, enemy rook or queen behind, safe advance, outside passer against a knight, square rule in pawn endings |
| **Pieces** | Mobility per piece type, knight and bishop outposts (and reachable outposts), minor behind pawn, bad bishop, long-diagonal bishop, trapped bishop and rook, rook on open / semi-open file, queen opposite a rook, queen-rook battery |
| **Threats** | Minor and rook attacks by target type, king attacks, safe pawn attacks and pawn-push threats (more on pinned pieces), hanging pieces, safe knight / slider attacks on the queen |
| **King safety** | Pawn shelter and pawn storms (blocked or not) by file, castling rights, attack units from pieces hitting the king zone, safe and unsafe checks by piece, weak squares, pins, no enemy queen, knight defender |
| **Other** | Space, complexity (adjusts the endgame score), tempo |
| **Endgames** | KPK bitbase (generated at startup), KXK / KBNK mating, insufficient material, generic scaling (opposite bishops, pawn count); from Stockfish: KRKP, KQKP, KNNKP evaluations and KBPsK, KQKRPs, KRPKR, KRPKB, KRPPKRP, KPsK, KBPKB, KBPPKB, KBPKN, KPKP scale factors |

Self-play results at 5+0.05 (UHO_Lichess openings, cutechess-cli):

| Test | Games | Result |
|---|---|---|
| HCE (this branch) vs NNUE (`main`) | 200 | +67 ± 37 Elo |
| Stockfish endgame layer on vs off | 600 | -5 ± 22 Elo (no measurable difference; kept on) |
| Eval scaled ×1.6 (NNUE units) vs ×1.0 | 244 | -33 ± 35 Elo (kept at ×1.0) |
| HCE vs Berserk 4.7 (same eval, stronger search) | 200 | -470 ± 84 Elo |

The last line shows that the search, not the evaluation, now holds Erebus back.
Bench (`erebus bench`, depth 14): 4,274,429 nodes.

---

## Search

| Area | Features |
|---|---|
| **Framework** | Iterative deepening, principal variation search, aspiration windows, triangular PV table |
| **Transposition table** | Lock-free (XOR-verified) shared table, depth-preferred replacement with per-search generation aging, mate scores stored ply-adjusted |
| **Pruning** | Reverse futility, razoring, adaptive null-move, futility, late-move, history, SEE, and mate-distance pruning |
| **Reductions / extensions** | Log-log late-move reductions, internal iterative reductions, check extension |
| **Move ordering** | TT move, promotions, MVV-LVA captures, two killers per ply, counter-move, threat-aware history (`[stm][from][to][from attacked][to attacked]`) with gravity and malus |
| **Draws** | Repetition (first recurrence inside the tree), 50-move rule, insufficient material |
| **Quiescence** | Captures and promotions, SEE filter, TT probe, full evasions when in check |
| **Parallelism** | Lazy SMP: helper threads with staggered start depths share the TT |
| **Endgames** | Syzygy WDL/DTZ probing via `shakmaty-syzygy` |

History and counter-move tables carry over from one move of a game to the
next (decayed at the start of each search). `ucinewgame` clears them.

---

## UCI

### Options

| Option | Type | Default | Notes |
|---|---|---|---|
| `Hash` | spin | 16 | TT size in MB (1–1024) |
| `Threads` | spin | 1 | Search threads (1–512) |
| `Ponder` | check | false | See [Pondering](#pondering) |
| `MultiPV` | spin | 1 | Number of best lines to search and report (1–256), each as `info ... multipv N ...`. Analysis aid: extra lines cost search time. At 1 the output has no `multipv` field |
| `Move Overhead` | spin | 30 | ms reserved per move for GUI / network lag (0–5000); raise it if the engine still loses on time. `MoveOverhead` is accepted too |
| `SyzygyPath` | string | `<empty>` | One or more directories, `;`-separated. Reports `info string Syzygy: found N WDL and N DTZ files, up to K-piece tablebases` |
| `SyzygyProbeDepth` | spin | 1 | Minimum remaining depth for in-search probes (1–100); positions with fewer pieces than `SyzygyProbeLimit` are probed at any depth |
| `Syzygy50MoveRule` | check | `true` | Treat wins and losses that the 50-move rule turns into draws as draws |
| `SyzygyProbeLimit` | spin | 7 | Maximum number of pieces to probe (0–7); 0 disables tablebase use |
| `UCI_Chess960` | check | `false` | Castling in king-takes-rook notation (`e1h1`) for Chess960 GUIs. Castling from any start square works regardless; FENs may use `KQkq` / X-FEN or Shredder-FEN (`HAha`) castling fields |
| `SeePruneDepth` | spin | 3 | Tuning: max depth for SEE pruning (0 disables it) |
| `SeeNoisyMargin` | spin | 120 | Tuning: SEE pruning margin for captures/promotions, cp per ply (depth ≤ 3) |
| `SeeQuietMargin` | spin | 60 | Tuning: SEE pruning margin for quiet moves, cp per ply; 1000 disables it |
| `EvalScale` | spin | 100 | Tuning: evaluation scale in percent (10–400) |
| `EvalFeatures` | spin | 1 | Tuning: bit mask of optional evaluation terms. Bit 0 (1) = Stockfish endgame layer (on by default; 600 games at 5+0.05 measured on vs off at -5 ± 22 Elo, no measurable difference) |

### Commands

All standard commands are supported: `uci`, `isready`, `ucinewgame`,
`position startpos|fen ... [moves ...]`, `go`, `stop`, `ponderhit`,
`setoption`, `quit`.

`go` accepts `wtime` / `btime` / `winc` / `binc` / `movestogo`, `movetime`,
`depth`, `nodes`, `infinite` and `ponder`.

Debug commands (non-standard):

| Command | Output |
|---|---|
| `d` | Print the board |
| `fen` | Print the current FEN |
| `eval` | Term-by-term evaluation table (White, Black, total; middlegame and endgame, in pawns), then the static evaluation, side-to-move relative, in centipawns |
| `perft N` | Perft divide to depth N |

### Info output

Each completed iteration prints `depth`, `score` (`cp` or `mate`), `nodes`,
`nps`, `hashfull`, `tbhits`, `time` and `pv`. Nodes, nps and tbhits are totals
across all search threads.

### Pondering

`bestmove` includes `ponder <move>` when the PV predicts a reply.

- **Standard `go ponder`:** the engine searches until `ponderhit` (switching
  to the normal time limits from that moment) or `stop` (the ponder missed).
  `bestmove` is printed in both cases, as UCI requires.
- **Autonomous pondering:** some controllers never send `go ponder`, for
  example ICS bridges that only relay `position` / `go`. For those, when
  `Ponder` is enabled the engine keeps searching the predicted position on all
  threads after it moves. The next command (other than `isready`) stops it,
  and the warmed TT carries into the real search.

`setoption name Ponder value false` turns off both kinds of pondering.

### Time management

| Parameter | Value |
|---|---|
| Allocation | `(time_left + (increment − overhead) × (movestogo − 1)) / movestogo` (movestogo default 40), capped at `time_left / 5` |
| Soft limit | `0.6 × allocation`, scaled 0.8–1.2× by how far the search score is from the static eval; checked between iterations |
| Hard limit | `2.5 × allocation`, capped at `time_left / 3`; aborts mid-iteration |
| Overhead | `Move Overhead` (default 30 ms) is taken off `time_left` for this move and off the increment for every move after it |

`time_left` here is the clock after the overhead is taken off. When
`movestogo` is below 5, both caps are `time_left / 2` instead. The clock
runs from when `position` (or `go`, if something came in between) arrives,
so the engine's own setup time counts against the move.

`movetime` sets both limits. `infinite`, `depth` and `nodes` searches run
without a clock.

---

## Command-line flags

| Flag | Effect |
|---|---|
| `--threads N` | Starting `Threads` value |
| `--hash MB` | Starting `Hash` value |
| `--syzygy-path PATH` | Load tablebases at startup (same as `SyzygyPath`) |

Flags also accept the `--flag=value` form.

### Training data generation

```
erebus --datagen out.binpack --games 100000 --threads 4 --nodes 5000
```

Plays self-play games from the start position and writes them as Stockfish
binpacks (one `out.t<N>.binpack` per thread, never overwriting an existing
file). Each game is one binpack chain: a few random plies, then searched
moves. Every position is searched, so the random plies get real scores; the stored move is the one played.

| Flag | Default | Effect |
|---|---|---|
| `--games N` | 10000 | Games to play |
| `--nodes N` | 5000 | Soft node budget per move, jittered to N–1.5N |
| `--random-plies N` | 4 | Random legal moves from the start position |
| `--seed N` | clock | RNG seed (thread N uses a derived seed) |
| `--hash MB` | 16 | Transposition table per thread |
| `--syzygy-path PATH` | | End games on a tablebase result |

Repeated openings are rejected, as are openings scoring beyond ±1000.
Adjudication: win at |score| ≥ 2500 for 4 plies; draw from ply 80 at
|score| ≤ 10 for 8 plies; plus mate, stalemate, repetition, 50-move rule,
insufficient material and tablebases. Scores are clamped to ±32000, so mate
and TB scores fall outside the trainer's |score| ≤ 10000 filter.

---

## Source layout

| File | Purpose |
|---|---|
| `main.rs` | Entry point, CLI flags |
| `uci.rs` | UCI loop, time allocation, Lazy SMP and ponder thread management |
| `search.rs` | Iterative deepening, PVS, quiescence, move ordering, pruning |
| `eval.rs` | Hand-crafted evaluation (all terms), pawn cache, score constants |
| `eval/weights.rs` | Evaluation weights |
| `eval/endgame.rs` | Specialised endgame evaluations and scale factors |
| `eval/kpk.rs` | KPK bitbase, built at startup |
| `board.rs` | Position state, FEN, make/unmake |
| `movegen.rs` | Legal move generation (pin/check-aware) and perft |
| `moves.rs` | Move encoding, flags, `MoveList` |
| `bitboard.rs` | Masks, magic bitboards, between/line tables |
| `see.rs` | Static exchange evaluation |
| `tt.rs` | Transposition table |
| `syzygy.rs` | Tablebase probing via `shakmaty-syzygy` |
| `datagen.rs` | Self-play training data generation (binpacks via `sfbinpack`) |
| `zobrist.rs` | Compile-time Zobrist keys |
| `rng.rs` | Small xorshift PRNG (datagen, genfens) |
| `lib.rs` | Library root; `no_std` + `alloc` without the `std` feature |
| `sys.rs` | Clock and console hooks (std, or the firmware's `erebus_*` functions) |
| `sync.rs` | 64-bit atomics shim and a spin lock for `no_std` |
| `uci_bare.rs` | Single-core polled UCI loop used by the firmware |
| `../firmware/` | ESP32-S31 firmware crate (UART, PSRAM heap, boot) |

---

# Appreciation

* All the users of <talkchess.com>, the knowledge and comradery over the years.
* CCRL and it's testers and their dedication to computer chess.
* <https://chessprogramming.org/> for it's wealth of knowledge and ideas
* Niklas Fiekas for the wonderful rust shakmaty and shakmaty-syzygy crates for syzygy probing.
* Ronald de Man for creating the syzygy egtbs.
* Steinar H. Gunderson for hosting the massive syzygy dataset on <https://tablebase.sesse.net/>
* Graham Banks and the entire CCRL team for their years of hardwork and dedication.
* Dr. Bob Hyatt who inspired me to get into this hobby in the late 90s.  Been hooked since.

## License

GPL-3.0; see [LICENSE](LICENSE).
