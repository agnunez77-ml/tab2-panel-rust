//! Numeros aleatorios. El OMAP4430 no deja usar su generador desde aca: se
//! junta la variacion entre dos relojes independientes (el del procesador y el
//! cristal de 32 kHz) y los tiempos del WiFi y de los toques.
use crate::io::ticks;
use sha1::{Digest, Sha1};

static mut POOL: [u8; 20] = [0; 20];

pub fn cycles() -> u32 {
    let c: u32;
    unsafe {
        core::arch::asm!("mcr p15, 0, {0}, c9, c12, 0", "mcr p15, 0, {1}, c9, c12, 1", "mrc p15, 0, {2}, c9, c13, 0",
            in(reg) 1u32, in(reg) 1u32 << 31, out(reg) c);
    }
    c
}

fn mix(tag: u8, data: &[u8]) -> [u8; 20] {
    let mut h = Sha1::new();
    h.update([tag]);
    h.update(unsafe { (&raw const POOL).read() });
    h.update(data);
    h.finalize().into()
}

pub fn add(v: u32) {
    let mut b = [0u8; 12];
    b[..4].copy_from_slice(&v.to_le_bytes());
    b[4..8].copy_from_slice(&cycles().to_le_bytes());
    b[8..].copy_from_slice(&ticks().to_le_bytes());
    let p = mix(0, &b);
    unsafe { (&raw mut POOL).write(p) };
}

/// 1024 muestras del ciclo exacto en que cambia el cristal (~31 ms).
pub fn gather() {
    for _ in 0..1024 {
        let t = ticks();
        while ticks() == t {}
        add(cycles());
    }
}

pub fn fill(out: &mut [u8]) {
    add(out.len() as u32);
    for (i, c) in out.chunks_mut(20).enumerate() {
        c.copy_from_slice(&mix(1, &(i as u32).to_le_bytes())[..c.len()]);
    }
    let p = mix(2, &[]);
    unsafe { (&raw mut POOL).write(p) };
}

#[no_mangle]
unsafe extern "Rust" fn __getrandom_v03_custom(d: *mut u8, n: usize) -> Result<(), getrandom::Error> {
    fill(core::slice::from_raw_parts_mut(d, n));
    Ok(())
}
