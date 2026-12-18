//! Registro en memoria que se lee desde Android despues de reiniciar.
//! Usa el final de la reserva de video del bootloader: Linux no la toca.
use crate::io::wr;

const BASE: usize = 0xBF60_0000;
const MAX: usize = 0xF000;
static mut LEN: usize = 0;

fn byte(b: u8) {
    unsafe {
        let n = (&raw const LEN).read_volatile();
        if n >= MAX { return; }
        ((BASE + 16 + n) as *mut u8).write_volatile(b);
        (&raw mut LEN).write_volatile(n + 1);
        wr(BASE + 8, n as u32 + 1);
    }
}

pub fn init() {
    unsafe { (&raw mut LEN).write_volatile(0) };
    wr(BASE + 8, 0);
    wr(BASE, 0x3242_4154); // "TAB2"
    wr(BASE + 4, 0x3147_4F4C); // "LOG1"
}

pub fn text(t: &[u8]) { for b in t { byte(*b); } }
pub fn line(t: &[u8]) { text(t); byte(b'\n'); }

fn num(name: &[u8], mut v: u32, base: u32, min: usize) {
    text(name);
    byte(b'=');
    let mut b = [0u8; 10];
    let mut i = b.len();
    while i > 0 && (v > 0 || b.len() - i < min) {
        i -= 1;
        b[i] = b"0123456789abcdef"[(v % base) as usize & 15];
        v /= base;
    }
    line(&b[i..]);
}
/// Contadores para medir donde se va el tiempo (en ticks de 32768 Hz).
pub mod stat {
    use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
    pub static RX_FRAMES: AtomicU32 = AtomicU32::new(0);
    pub static RX_TICKS: AtomicU32 = AtomicU32::new(0);
    pub static POLLS: AtomicU32 = AtomicU32::new(0);
    pub static POLL_TICKS: AtomicU32 = AtomicU32::new(0);
    pub static TLS_TICKS: AtomicU32 = AtomicU32::new(0);
    pub static STACK_TICKS: AtomicU32 = AtomicU32::new(0);
    pub static TX_FRAMES: AtomicU32 = AtomicU32::new(0);
    pub static NO_CREDIT: AtomicU32 = AtomicU32::new(0);
    pub fn add(c: &AtomicU32, v: u32) { c.fetch_add(v, Relaxed); }
    pub fn get(c: &AtomicU32) -> u32 { c.load(Relaxed) }
    pub fn all() -> [u32; 8] { [&RX_FRAMES, &RX_TICKS, &POLLS, &POLL_TICKS, &TLS_TICKS, &STACK_TICKS, &TX_FRAMES, &NO_CREDIT].map(get) }
}

pub fn hex(name: &[u8], v: u32) { num(name, v, 16, 8) }
pub fn dec(name: &[u8], v: u32) { num(name, v, 10, 1) }
