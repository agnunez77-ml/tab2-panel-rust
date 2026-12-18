//! Memoria virtual con mapa identico (virtual = fisica) y caches.
//! Solo se mapea lo que el kernel usa: cualquier otro acceso da error visible.
use crate::io::rd;

extern "C" {
    static mut _ttb: [u32; 4096];
    fn mmu_on(table: *const u32);
}

static mut ON: bool = false;

const RAM: u32 = 0x1C0E; // normal, con cache de escritura diferida
const FB: u32 = 0x1C12; // normal sin cache, no ejecutable: la lee el video
const DEV: u32 = 0xC16; // dispositivo, no ejecutable

/// (direccion, cantidad de secciones de 1 MB, atributos)
const MAP: [(u32, u32, u32); 5] = [
    (0x9000_0000, 12, RAM),
    (0xBEF0_0000, 8, FB),
    (0x4800_0000, 4, DEV),
    (0x4A00_0000, 4, DEV),
    (0x5800_0000, 1, DEV),
];

const L2_CONTROL: usize = 0x4824_2100;

pub fn cache_is_on() -> bool { unsafe { (&raw const ON).read_volatile() } }

pub fn cache_on() -> Result<(), &'static [u8]> {
    if cache_is_on() { return Ok(()); }
    // Con la L2 encendida podria haber datos viejos del bootloader.
    if rd(L2_CONTROL) & 1 == 1 { return Err(b"CACHE L2 YA ENCENDIDA: NO SE ACTIVA"); }
    unsafe {
        let t = (&raw mut _ttb).cast::<u32>();
        for i in 0..4096 { t.add(i).write_volatile(0); }
        for (a, n, attr) in MAP {
            for i in 0..n {
                let base = a + (i << 20);
                t.add((base >> 20) as usize).write_volatile(base | attr);
            }
        }
        (&raw mut ON).write_volatile(true);
        mmu_on(t);
    }
    Ok(())
}
