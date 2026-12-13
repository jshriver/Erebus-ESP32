//! Console output that works with and without `std`. Use these instead of
//! `println!` / `eprintln!` in code that must also build for bare metal.

/// Print a line on the UCI console (stdout on a PC, the serial port on a board).
macro_rules! outln {
    () => { $crate::sys::out_str("\n") };
    ($($arg:tt)*) => { $crate::sys::out_fmt(format_args!("{}\n", format_args!($($arg)*))) };
}

/// Print a diagnostic line (stderr on a PC; on a board it shares the serial port,
/// so keep such lines GUI-safe, e.g. `info string ...`).
macro_rules! errln {
    ($($arg:tt)*) => { $crate::sys::err_fmt(format_args!("{}\n", format_args!($($arg)*))) };
}
