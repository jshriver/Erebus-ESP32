//! Platform layer: a monotonic clock, console output and (bare metal only) console input.
//!
//! With `std` these use the OS. Without it, the firmware must define these functions
//! (any crate in the final binary may provide them):
//!
//! ```ignore
//! #[unsafe(no_mangle)] pub fn erebus_now_micros() -> u64 { ... }        // monotonic clock
//! #[unsafe(no_mangle)] pub fn erebus_write(s: &str) { ... }             // console out
//! #[unsafe(no_mangle)] pub fn erebus_read_byte() -> Option<u8> { ... }  // console in, non-blocking
//! ```

pub use core::time::Duration;

/// A point in time, in microseconds since an arbitrary start.
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Instant(u64);

impl Instant {
    #[inline]
    pub fn now() -> Self {
        Instant(now_micros())
    }

    #[inline]
    pub fn elapsed(&self) -> Duration {
        Duration::from_micros(now_micros().saturating_sub(self.0))
    }

    #[inline]
    pub fn duration_since(&self, earlier: Instant) -> Duration {
        Duration::from_micros(self.0.saturating_sub(earlier.0))
    }
}

#[cfg(feature = "std")]
mod imp {
    use std::io::Write;
    use std::sync::OnceLock;

    static EPOCH: OnceLock<std::time::Instant> = OnceLock::new();

    #[inline]
    pub fn now_micros() -> u64 {
        EPOCH.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64
    }

    pub fn out_fmt(args: core::fmt::Arguments) {
        let mut out = std::io::stdout().lock();
        let _ = out.write_fmt(args);
        let _ = out.flush();
    }

    pub fn err_fmt(args: core::fmt::Arguments) {
        let _ = std::io::stderr().lock().write_fmt(args);
    }

    /// Wait politely while nothing else can happen.
    pub fn idle() {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[cfg(not(feature = "std"))]
mod imp {
    unsafe extern "Rust" {
        fn erebus_now_micros() -> u64;
        fn erebus_write(s: &str);
        fn erebus_read_byte() -> Option<u8>;
    }

    #[inline]
    pub fn now_micros() -> u64 {
        unsafe { erebus_now_micros() }
    }

    pub fn out_fmt(args: core::fmt::Arguments) {
        match args.as_str() {
            Some(s) => out_str(s),
            None => out_str(&alloc::fmt::format(args)),
        }
    }

    pub fn out_str(s: &str) {
        unsafe { erebus_write(s) }
    }

    pub fn err_fmt(args: core::fmt::Arguments) {
        out_fmt(args)
    }

    pub fn read_byte() -> Option<u8> {
        unsafe { erebus_read_byte() }
    }

    pub fn idle() {
        core::hint::spin_loop();
    }
}

pub use imp::*;

#[cfg(feature = "std")]
pub fn out_str(s: &str) {
    out_fmt(format_args!("{s}"))
}
