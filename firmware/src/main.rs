//! Erebus on an ESP32-S31: bare metal, `no_std`, UCI over UART0 (GPIO58 TX / GPIO59 RX).
//!
//! Boot: internal + PSRAM heaps -> UART (polled RX) -> KPK bitbase -> UCI loop.
//! The evaluation is hand-crafted, so there is no net to load.
#![no_std]
#![no_main]

extern crate alloc;

use core::cell::RefCell;
use core::fmt::Write as _;

use alloc::format;
use critical_section::Mutex;
use esp_hal::clock::CpuClock;
use esp_hal::main;
use esp_hal::time::Instant;
use esp_hal::uart::{self, RxConfig, Uart, UartInterrupt};
use esp_hal::Blocking;

esp_bootloader_esp_idf::esp_app_desc!();

/// UART0 speed. The emulator ignores it; on a board, match the serial bridge.
const BAUD: u32 = 115_200;
/// Internal-SRAM heap, taken from RAM the 2nd-stage bootloader used. Small hot
/// allocations land here first; big ones (TT, search tables) fall through to PSRAM.
const INTERNAL_HEAP: usize = 60 * 1024;

// ---------------------------------------------------------------- console ----

static SERIAL: Mutex<RefCell<Option<Uart<'static, Blocking>>>> = Mutex::new(RefCell::new(None));

/// Bytes received by the UART interrupt, not yet taken by the engine. Large enough
/// for a long `position ... moves ...` line arriving while a search is running.
const RX_CAP: usize = 8 * 1024;

struct Ring {
    buf:  [u8; RX_CAP],
    head: usize,
    len:  usize,
}

static RX: Mutex<RefCell<Ring>> = Mutex::new(RefCell::new(Ring { buf: [0; RX_CAP], head: 0, len: 0 }));

/// Move whatever the UART FIFO holds into the ring. Called whenever the engine asks
/// for a byte (and from the RX interrupt, if enabled).
fn drain_fifo(cs: critical_section::CriticalSection<'_>) {
    let mut serial = SERIAL.borrow_ref_mut(cs);
    let Some(uart) = serial.as_mut() else { return };
    let mut rx = RX.borrow_ref_mut(cs);
    let mut chunk = [0u8; 64];
    // An RX error (e.g. FIFO overflow) is reported once and leaves the FIFO as it was,
    // so read again rather than stop: a FIFO left full keeps the level-triggered RX
    // interrupt asserted forever. The bound only guards against a stuck error flag.
    for _ in 0..1024 {
        let n = match uart.read_buffered(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => continue,
        };
        for &b in &chunk[..n] {
            if rx.len < RX_CAP {
                let tail = (rx.head + rx.len) % RX_CAP;
                rx.buf[tail] = b;
                rx.len += 1;
            }
        }
    }
    uart.clear_interrupts(UartInterrupt::RxFifoFull | UartInterrupt::RxTimeout);
}

/// Opt-in (`--features uart-rx-irq`): with esp-hal 1.2.3 on the S31 (at least under
/// esp-emu) raising this interrupt hangs the core before the handler runs, so by
/// default the engine polls the FIFO instead (every 16 nodes while searching).
#[cfg(feature = "uart-rx-irq")]
#[esp_hal::handler]
fn uart_isr() {
    critical_section::with(drain_fifo);
}

fn write_bytes(mut data: &[u8]) {
    // One short critical section per FIFO refill, so RX interrupts are never held
    // off for the whole line.
    while !data.is_empty() {
        let n = critical_section::with(|cs| match SERIAL.borrow_ref_mut(cs).as_mut() {
            Some(uart) => uart.write(data).unwrap_or(data.len()),
            None => data.len(),
        });
        data = &data[n..];
    }
}

// ----------------------------------------------- hooks the engine links to ----

#[unsafe(no_mangle)]
pub fn erebus_now_micros() -> u64 {
    Instant::now().duration_since_epoch().as_micros()
}

#[unsafe(no_mangle)]
pub fn erebus_write(s: &str) {
    // UCI wants "\n"; serial terminals are happier with "\r\n" and GUIs accept both.
    let mut rest = s;
    while let Some(i) = rest.find('\n') {
        write_bytes(&rest.as_bytes()[..i]);
        write_bytes(b"\r\n");
        rest = &rest[i + 1..];
    }
    write_bytes(rest.as_bytes());
}

#[unsafe(no_mangle)]
pub fn erebus_read_byte() -> Option<u8> {
    critical_section::with(|cs| {
        drain_fifo(cs);
        let mut rx = RX.borrow_ref_mut(cs);
        if rx.len == 0 {
            return None;
        }
        let b = rx.buf[rx.head];
        rx.head = (rx.head + 1) % RX_CAP;
        rx.len -= 1;
        Some(b)
    })
}

/// Panic output straight into the UART0 TX FIFO registers: works even when the panic
/// happened while the driver was borrowed (e.g. inside the RX interrupt).
struct PanicConsole;

impl core::fmt::Write for PanicConsole {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let regs = esp_hal::peripherals::UART0::regs();
        for &b in s.as_bytes() {
            while regs.status().read().txfifo_cnt().bits() >= 120 {}
            regs.fifo().write(|w| unsafe { w.rxfifo_rd_byte().bits(b) });
        }
        Ok(())
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    let _ = writeln!(PanicConsole, "\r\ninfo string PANIC: {info}\r");
    loop {
        core::hint::spin_loop();
    }
}

// ------------------------------------------------------------------- boot ----

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));

    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: INTERNAL_HEAP);
    esp_alloc::psram_allocator!(peripherals.PSRAM, esp_hal::psram);

    let config = uart::Config::default()
        .with_baudrate(BAUD)
        .with_rx(RxConfig::default().with_fifo_full_threshold(32).with_timeout(2));
    #[allow(unused_mut)]
    let mut uart = Uart::new(peripherals.UART0, config)
        .expect("UART0 config")
        .with_tx(peripherals.GPIO58)
        .with_rx(peripherals.GPIO59);
    #[cfg(feature = "uart-rx-irq")]
    uart.set_interrupt_handler(uart_isr);
    critical_section::with(|cs| {
        #[cfg(feature = "uart-rx-irq")]
        uart.listen(UartInterrupt::RxFifoFull | UartInterrupt::RxTimeout);
        SERIAL.borrow_ref_mut(cs).replace(uart);
    });

    let stats = esp_alloc::HEAP.stats();
    erebus_write(&format!(
        "info string {} on ESP32-S31, heap {} KB free\n",
        erebus::uci::ENGINE_NAME,
        stats.size / 1024,
    ));

    // Build the KPK bitbase now rather than in the middle of the first search.
    let t0 = Instant::now();
    erebus::eval::init_kpk();
    erebus_write(&format!("info string KPK bitbase built in {} ms\n", t0.elapsed().as_millis()));

    let mut engine = erebus::uci_bare::BareUci::new();
    erebus_write("info string ready\n");
    engine.run();

    // `quit`: there is nothing to return to, so start over.
    esp_hal::system::software_reset()
}
