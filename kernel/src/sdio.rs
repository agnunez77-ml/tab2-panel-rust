//! Controlador SDIO del WiFi: modulo MMC5 del OMAP4430, por sondeo, 4 bits a
//! 24 MHz. Registros segun el manual del OMAP4430 y omap_hsmmc de Linux.
use crate::hw::ms;
use crate::io::{rd, ticks, wr, wr16};

const CLKCTRL: usize = 0x4A00_9560;
const GPIO4_CLKCTRL: usize = 0x4A00_9470;
const GPIO4: usize = 0x4805_9000; // GPIO 96-127
const WL_EN: u32 = 1 << (104 - 96);
const B: usize = 0x480D_5000;
const SYSCONFIG: usize = B + 0x110;
const SYSSTATUS: usize = B + 0x114;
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
const CAPA: usize = B + 0x240;

const CC: u32 = 1;
const TC: u32 = 2;
const BWR: u32 = 1 << 4;
const BRR: u32 = 1 << 5;
const ERRORS: u32 = 0x017F_0000;
const CHECK: u32 = 3 << 19; // verifica indice y CRC de la respuesta

#[derive(Clone, Copy)]
pub enum Dir<'a> { None, Write(&'a [u8]), Read(*mut u8, usize) }

/// Los errores son el registro STAT, o estos codigos propios.
pub const E_TIME: u32 = 1;
pub const E_RESET: u32 = 2;
pub const E_CLOCK: u32 = 3;
pub const E_R5: u32 = 0xE500_0000;

fn until(limit_ms: u32, f: impl Fn() -> bool) -> bool {
    let s = ticks();
    while !f() {
        if ticks().wrapping_sub(s) > limit_ms * 33 + 2 { return false; }
    }
    true
}

pub fn us(n: u32) {
    let s = ticks();
    while ticks().wrapping_sub(s) < n / 30 + 2 {}
}

fn clock(div: u32) -> Result<(), u32> {
    wr(SYSCTL, rd(SYSCTL) & !4);
    wr(SYSCTL, rd(SYSCTL) & !(0x3FF << 6 | 0xF << 16) | div << 6 | 14 << 16 | 1);
    if !until(20, || rd(SYSCTL) & 2 != 0) { return Err(E_CLOCK); }
    wr(SYSCTL, rd(SYSCTL) | 4);
    Ok(())
}

/// Limpia la linea de comandos (bit 25) y la de datos (bit 26) tras un error.
fn recover() {
    wr(SYSCTL, rd(SYSCTL) | 3 << 25);
    us(30);
    until(20, || rd(SYSCTL) & 3 << 25 == 0);
    wr(STAT, !0);
}

/// `flags`: tipo de respuesta (bits 16-17) y verificaciones.
fn command(index: u32, arg: u32, flags: u32, blen: usize, dir: Dir) -> Result<u32, u32> {
    let r = raw(index, arg, flags, blen, dir);
    if r.is_err() { recover(); }
    r
}

fn raw(index: u32, arg: u32, flags: u32, blen: usize, dir: Dir) -> Result<u32, u32> {
    let has_data = !matches!(dir, Dir::None);
    if !until(100, || rd(PSTATE) & if has_data { 3 } else { 1 } == 0) { return Err(E_TIME); }
    wr(STAT, !0);
    let mut c = index << 24 | flags;
    if has_data {
        let n = match dir { Dir::Write(b) => b.len(), Dir::Read(_, n) => n, _ => 0 };
        let blocks = n / blen;
        wr(BLK, (blocks as u32) << 16 | blen as u32);
        c |= 1 << 21;
        if blocks > 1 { c |= 1 << 5 | 2; }
        if let Dir::Read(..) = dir { c |= 1 << 4; }
    }
    wr(ARG, arg);
    wr(CMD, c);
    let wait = |bit: u32| -> Result<(), u32> {
        let s = ticks();
        loop {
            let st = rd(STAT);
            if st & ERRORS != 0 { return Err(st); }
            if st & bit != 0 { wr(STAT, bit); return Ok(()); }
            if ticks().wrapping_sub(s) > 16384 { return Err(E_TIME); }
        }
    };
    wait(CC)?;
    let rsp = rd(RSP);
    match dir {
        Dir::None => {}
        Dir::Write(b) => {
            for block in b.chunks(blen) {
                wait(BWR)?;
                for w in block.chunks(4) {
                    let mut v = [0u8; 4];
                    v[..w.len()].copy_from_slice(w);
                    wr(DATA, u32::from_le_bytes(v));
                }
            }
            wait(TC)?;
        }
        Dir::Read(p, n) => {
            let b = unsafe { core::slice::from_raw_parts_mut(p, n) };
            for block in b.chunks_mut(blen) {
                wait(BRR)?;
                for w in block.chunks_mut(4) {
                    let l = w.len();
                    w.copy_from_slice(&rd(DATA).to_le_bytes()[..l]);
                }
            }
            wait(TC)?;
        }
    }
    Ok(rsp)
}

fn r5(v: u32) -> Result<u32, u32> { if v & 0xCB00 != 0 { Err(E_R5 | v) } else { Ok(v & 0xFF) } }

pub fn read8(func: u32, addr: u32) -> Result<u8, u32> {
    r5(command(52, func << 28 | addr << 9, CHECK | 2 << 16, 0, Dir::None)?).map(|v| v as u8)
}
pub fn write8(func: u32, addr: u32, v: u8) -> Result<(), u32> {
    r5(command(52, 1 << 31 | func << 28 | addr << 9 | v as u32, CHECK | 2 << 16, 0, Dir::None)?).map(|_| ())
}

fn cmd53(func: u32, addr: u32, inc: bool, block: usize, dir: Dir) -> Result<(), u32> {
    let (n, w) = match dir { Dir::Write(b) => (b.len(), 1u32 << 31), Dir::Read(_, n) => (n, 0), _ => return Ok(()) };
    let count = if block > 0 { 1 << 27 | (n / block) as u32 } else { n as u32 & 0x1FF };
    let arg = w | func << 28 | (inc as u32) << 26 | addr << 9 | count;
    r5(command(53, arg, CHECK | 2 << 16, if block > 0 { block } else { n }, dir)?).map(|_| ())
}

/// Bloque de cada funcion: 64 la 1 (registros y RAM) y 512 la 2 (tramas).
fn block_of(func: u32) -> usize { if func == 2 { 512 } else { 64 } }

/// `b` en multiplos de 4. Con `inc` la direccion avanza.
pub fn write(func: u32, mut addr: u32, inc: bool, mut b: &[u8]) -> Result<(), u32> {
    let bs = block_of(func);
    while !b.is_empty() {
        let n = if b.len() >= bs { (b.len() / bs).min(32) * bs } else { b.len() };
        cmd53(func, addr, inc, if b.len() >= bs { bs } else { 0 }, Dir::Write(&b[..n]))?;
        if inc { addr += n as u32; }
        b = &b[n..];
    }
    Ok(())
}
pub fn read(func: u32, mut addr: u32, inc: bool, mut b: &mut [u8]) -> Result<(), u32> {
    let bs = block_of(func);
    while !b.is_empty() {
        let n = if b.len() >= bs { (b.len() / bs).min(32) * bs } else { b.len() };
        let block = if b.len() >= bs { bs } else { 0 };
        cmd53(func, addr, inc, block, Dir::Read(b.as_mut_ptr(), n))?;
        if inc { addr += n as u32; }
        b = &mut b[n..];
    }
    Ok(())
}

/// Corta y da energia al chip, prepara el bus y lo selecciona. Devuelve el OCR.
pub fn init() -> Result<u32, u32> {
    wr(GPIO4_CLKCTRL, rd(GPIO4_CLKCTRL) & !3 | 1);
    wr(CLKCTRL, rd(CLKCTRL) & !3 | 2);
    if !until(50, || rd(CLKCTRL) >> 16 & 3 == 0) { return Err(E_CLOCK); }
    wr16(0x4A10_0096, 0x0003); // GPIO 104, salida
    wr(GPIO4 + 0x190, WL_EN);
    wr(GPIO4 + 0x134, rd(GPIO4 + 0x134) & !WL_EN);
    wr16(0x4A10_0148, 0x0108);
    for i in 0..5 { wr16(0x4A10_014A + i * 2, 0x0118); }
    ms(100);
    wr(GPIO4 + 0x194, WL_EN);
    ms(250);

    wr(SYSCONFIG, 2);
    us(60);
    if !until(100, || rd(SYSSTATUS) & 1 != 0) { return Err(E_RESET); }
    wr(SYSCONFIG, 0x1308); // sin ahorro de energia
    wr(SYSCTL, rd(SYSCTL) | 1 << 24);
    us(60);
    if !until(100, || rd(SYSCTL) & 1 << 24 == 0) { return Err(E_RESET); }
    wr(CAPA, rd(CAPA) | 1 << 26);
    wr(CON, 0);
    wr(HCTL, 5 << 9); // 1,8 V, un solo bit
    wr(HCTL, 5 << 9 | 1 << 8);
    if !until(50, || rd(HCTL) & 1 << 8 != 0) { return Err(E_RESET); }
    clock(120)?; // 400 kHz
    wr(IE, 0x017F_0033);
    wr(CON, 2); // 80 pulsos de reloj iniciales
    wr(CMD, 0);
    until(20, || rd(STAT) & CC != 0);
    wr(CON, 0);
    wr(STAT, !0);

    command(0, 0, 0, 0, Dir::None)?;
    ms(2);
    let ocr = command(5, 0, 2 << 16, 0, Dir::None)?;
    let mut v = 0;
    for _ in 0..100 {
        v = command(5, ocr & 0x00FF_FF00, 2 << 16, 0, Dir::None)?;
        if v >> 31 == 1 { break; }
        ms(10);
    }
    if v >> 31 == 0 { return Err(E_TIME); }
    let rca = command(3, 0, CHECK | 2 << 16, 0, Dir::None)? & 0xFFFF_0000;
    command(7, rca, CHECK | 3 << 16, 0, Dir::None)?;
    write8(0, 7, read8(0, 7)? & !3 | 2)?; // 4 bits
    wr(HCTL, rd(HCTL) | 2);
    clock(2)?; // 24 MHz
    for (base, size) in [(0x110, 64u16), (0x210, 512)] {
        write8(0, base, size as u8)?;
        write8(0, base + 1, (size >> 8) as u8)?;
    }
    Ok(v)
}
