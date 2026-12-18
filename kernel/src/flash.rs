//! Memoria interna (eMMC, modulo MMC2), por sondeo, 1 bit a 24 MHz.
//! Solo escribe en los ultimos 16 KB de la particion KERNEL (boot), y unicamente
//! despues de comprobar que esa particion contiene este mismo kernel.
use crate::hw::ms;
use crate::io::{rd, ticks, wr};

/// KERNEL = mmcblk0p5, verificada en la tablet el 2026-12-17: inicio 73728, 16384 sectores.
const PART: u32 = 73728;
/// Zona anterior, al final de RECOVERY (mmcblk0p6, inicio 90112): solo se lee, para migrar.
const OLD_TAIL: u32 = 90112 + 16384 - 32;
const SIZE: u32 = 16384;
/// Zona propia: los ultimos 32 sectores.
pub const ROOM: u32 = 32;
const TAIL: u32 = PART + SIZE - ROOM;

const CLKCTRL: usize = 0x4A00_9330;
const B: usize = 0x480B_4000;
const CON: usize = B + 0x12C;
const BLK: usize = B + 0x204;
const ARG: usize = B + 0x208;
const CMD: usize = B + 0x20C;
const RSP: usize = B + 0x210;
const DATA: usize = B + 0x220;
const PSTATE: usize = B + 0x224;
const HCTL: usize = B + 0x228;
const SYSCTL: usize = B + 0x22C;
const STAT: usize = B + 0x230;
const IE: usize = B + 0x234;
const ERRORS: u32 = 0x017F_0000;
const CHECK: u32 = 3 << 19;
const R1: u32 = CHECK | 2 << 16;
const RCA: u32 = 2 << 16;

static mut READY: bool = false;

enum Dir<'a> { None, Read(&'a mut [u8; 512]), Write(&'a [u8; 512]) }

fn until(limit: u32, f: impl Fn() -> bool) -> bool {
    let s = ticks();
    while !f() { if ticks().wrapping_sub(s) > limit * 33 + 2 { return false; } }
    true
}

fn clock(div: u32) -> Result<(), u32> {
    wr(SYSCTL, rd(SYSCTL) & !4);
    wr(SYSCTL, rd(SYSCTL) & !(0x3FF << 6 | 0xF << 16) | div << 6 | 14 << 16 | 1);
    if !until(20, || rd(SYSCTL) & 2 != 0) { return Err(3); }
    wr(SYSCTL, rd(SYSCTL) | 4);
    Ok(())
}

fn recover() {
    wr(SYSCTL, rd(SYSCTL) | 3 << 25);
    crate::sdio::us(60);
    until(20, || rd(SYSCTL) & 3 << 25 == 0);
    wr(STAT, !0);
}

fn command(index: u32, arg: u32, flags: u32, dir: Dir) -> Result<u32, u32> {
    let r = raw(index, arg, flags, dir);
    if r.is_err() { recover(); }
    r
}

fn raw(index: u32, arg: u32, flags: u32, dir: Dir) -> Result<u32, u32> {
    if !until(100, || rd(PSTATE) & 3 == 0) { return Err(1); }
    wr(STAT, !0);
    let data = match dir { Dir::None => 0, Dir::Read(_) => 1 << 21 | 1 << 4, Dir::Write(_) => 1 << 21 };
    if data != 0 { wr(BLK, 512); }
    wr(ARG, arg);
    wr(CMD, index << 24 | flags | data);
    let wait = |bit: u32| -> Result<(), u32> {
        let s = ticks();
        loop {
            let st = rd(STAT);
            if st & ERRORS != 0 { return Err(st); }
            if st & bit != 0 { wr(STAT, bit); return Ok(()); }
            if ticks().wrapping_sub(s) > 32768 { return Err(1); }
        }
    };
    wait(1)?;
    let rsp = rd(RSP);
    match dir {
        Dir::None => {}
        Dir::Read(b) => {
            wait(1 << 5)?;
            for w in b.chunks_exact_mut(4) { w.copy_from_slice(&rd(DATA).to_le_bytes()); }
            wait(2)?;
        }
        Dir::Write(b) => {
            wait(1 << 4)?;
            for w in b.chunks_exact(4) { wr(DATA, u32::from_le_bytes([w[0], w[1], w[2], w[3]])); }
            wait(2)?;
        }
    }
    Ok(rsp)
}

fn start() -> Result<(), u32> {
    wr(CLKCTRL, rd(CLKCTRL) & !3 | 2);
    if !until(50, || rd(CLKCTRL) >> 16 & 3 == 0) { return Err(2); }
    recover();
    wr(CON, 1); // linea de comandos en colector abierto durante la identificacion
    wr(HCTL, 5 << 9);
    wr(HCTL, 5 << 9 | 1 << 8); // 1,8 V, un bit
    if !until(50, || rd(HCTL) & 1 << 8 != 0) { return Err(2); }
    clock(240)?;
    wr(IE, 0x017F_0033);
    command(0, 0, 0, Dir::None)?;
    ms(2);
    let mut ocr = 0;
    for _ in 0..100 {
        ocr = command(1, 0x40FF_8080, 2 << 16, Dir::None)?;
        if ocr >> 31 == 1 { break; }
        ms(10);
    }
    // Se exige direccionamiento por sectores: es lo que suponen PART y TAIL.
    if ocr >> 30 != 3 { return Err(0xE100_0000 | ocr >> 24); }
    command(2, 0, 1 << 16, Dir::None)?;
    command(3, RCA, R1, Dir::None)?;
    wr(CON, 0);
    clock(4)?;
    command(7, RCA, R1, Dir::None)?;
    settle()
}

/// Espera que termine de grabar y vuelva al estado normal, sin errores.
fn settle() -> Result<(), u32> {
    let s = ticks();
    loop {
        let st = command(13, RCA, R1, Dir::None)?;
        if st & 0xFDFF_A000 != 0 { return Err(st); }
        if st & 1 << 8 != 0 && st >> 9 & 15 == 4 { return Ok(()); }
        if ticks().wrapping_sub(s) > 32768 { return Err(1); }
    }
}

fn sector(lba: u32, b: &mut [u8; 512]) -> Result<(), u32> { command(17, lba, R1, Dir::Read(b)).map(|_| ()) }

/// Prepara la memoria y comprueba que KERNEL tiene este mismo kernel.
pub fn init() -> Result<(), u32> {
    start()?;
    let mut b = [0u8; 512];
    sector(PART, &mut b)?;
    if &b[..8] != b"ANDROID!" { return Err(0xE200_0000); }
    let size = u32::from_le_bytes([b[8], b[9], b[10], b[11]]);
    if size > (SIZE - ROOM - 64) * 512 { return Err(0xE300_0000); }
    // El codigo empieza en la pagina siguiente (2048 bytes) y no cambia al correr.
    for k in [4, 12, 600] {
        sector(PART + k, &mut b)?;
        let mine = (0x9000_0000 + (k as usize - 4) * 512) as *const u8;
        if (0..512).any(|i| unsafe { mine.add(i).read_volatile() } != b[i]) { return Err(0xE400_0000 | k); }
    }
    unsafe { (&raw mut READY).write(true) };
    Ok(())
}
pub fn ready() -> bool { unsafe { (&raw const READY).read() } }

/// `n`: sector dentro de la zona propia.
pub fn read(n: u32, b: &mut [u8; 512]) -> Result<(), u32> {
    if !ready() || n >= ROOM { return Err(4); }
    sector(TAIL + n, b)
}
/// Lectura de la zona anterior (solo para migrar lo guardado).
pub fn read_old(n: u32, b: &mut [u8; 512]) -> Result<(), u32> {
    if !ready() || n >= ROOM { return Err(4); }
    sector(OLD_TAIL + n, b)
}
pub fn write(n: u32, b: &[u8; 512]) -> Result<(), u32> {
    if !ready() || n >= ROOM { return Err(4); }
    let st = command(24, TAIL + n, R1, Dir::Write(b))?;
    if st & 0xFDFF_A000 != 0 { return Err(st); }
    settle()
}
