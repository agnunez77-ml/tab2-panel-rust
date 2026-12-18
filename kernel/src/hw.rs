//! Botones y tactil de la GT-P3110. Los accesos al hardware los provee quien
//! incluya este modulo en `crate::io` (el kernel directo, la prueba por /dev/mem).
//! Pines y valores leidos de la tablet el 2026-12-17; protocolo Melfas MMS-136
//! segun el codigo publico del kernel de Samsung (mms136.c).
use crate::io::{rd, ticks, wr, wr16};

const GPIO1: usize = 0x4A31_0000; // GPIO 0-31
const GPIO2: usize = 0x4805_5000; // GPIO 32-63
const GPIO5: usize = 0x4805_B000; // GPIO 128-159
const OE: usize = 0x134; // 1 = entrada
const IN: usize = 0x138;
const CLEAR: usize = 0x190;
const SET: usize = 0x194;

const POWER: u32 = 1 << 3; // activo en alto
const VOL_DOWN: u32 = 1 << 8; // activo en bajo
const VOL_UP: u32 = 1 << 30; // activo en bajo
const TSP_INT: u32 = 1 << (46 - 32); // en bajo: hay datos
const TSP_LDO: u32 = 1 << (54 - 32);
const SCL: u32 = 1 << (130 - 128);
const SDA: u32 = 1 << (131 - 128);
const TSP_ADDR: u8 = 0x48;

pub fn ms(n: u32) {
    let s = ticks();
    let t = n * 32768 / 1000 + 1;
    while ticks().wrapping_sub(s) < t {}
}

fn set_bits(a: usize, m: u32) { wr(a, rd(a) | m) }
fn clr_bits(a: usize, m: u32) { wr(a, rd(a) & !m) }

#[derive(Clone, Copy, PartialEq)]
pub struct Keys { pub power: bool, pub up: bool, pub down: bool }

pub fn keys_init() {
    set_bits(GPIO1 + OE, POWER | VOL_DOWN | VOL_UP);
    for pad in [0x4A31_E046, 0x4A31_E056, 0x4A31_E05C] { wr16(pad, 0x4103); }
    ms(2);
}

pub fn keys() -> Keys {
    let v = rd(GPIO1 + IN);
    Keys { power: v & POWER != 0, up: v & VOL_UP == 0, down: v & VOL_DOWN == 0 }
}

/// Cada lectura de periferico tarda ~0,1-0,2 us: da un I2C de ~100 kHz sin
/// depender de la frecuencia del procesador.
fn half() { for _ in 0..24 { rd(GPIO5 + OE); } }

// Colector abierto: la salida vale siempre 0 y se conmuta la direccion.
fn low(pin: u32) { clr_bits(GPIO5 + OE, pin) }
fn release(pin: u32) { set_bits(GPIO5 + OE, pin) }
fn high(pin: u32) -> bool { rd(GPIO5 + IN) & pin != 0 }

/// Suelta SCL y espera que suba (el chip puede estirar el reloj).
fn scl_up() -> Result<(), u8> {
    release(SCL);
    let s = ticks();
    while !high(SCL) {
        if ticks().wrapping_sub(s) > 330 { return Err(1); }
    }
    half();
    Ok(())
}

fn start() -> Result<(), u8> {
    release(SDA);
    half();
    scl_up()?;
    if !high(SDA) { return Err(2); }
    low(SDA);
    half();
    low(SCL);
    half();
    Ok(())
}

fn stop() -> Result<(), u8> {
    low(SDA);
    half();
    scl_up()?;
    release(SDA);
    half();
    Ok(())
}

fn bit_out(b: bool) -> Result<(), u8> {
    if b { release(SDA) } else { low(SDA) }
    half();
    scl_up()?;
    low(SCL);
    Ok(())
}

fn bit_in() -> Result<bool, u8> {
    release(SDA);
    half();
    scl_up()?;
    let b = high(SDA);
    low(SCL);
    Ok(b)
}

fn byte_out(v: u8) -> Result<(), u8> {
    for i in (0..8).rev() { bit_out(v >> i & 1 == 1)?; }
    if bit_in()? { Err(3) } else { Ok(()) }
}

fn i2c_write(data: &[u8]) -> Result<(), u8> {
    let r = (|| {
        start()?;
        byte_out(TSP_ADDR << 1)?;
        for b in data { byte_out(*b)?; }
        Ok(())
    })();
    let s = stop();
    r.and(s)
}

fn i2c_read(reg: u8, out: &mut [u8]) -> Result<(), u8> {
    i2c_write(&[reg])?;
    ms(0);
    let n = out.len();
    let r = (|| {
        start()?;
        byte_out(TSP_ADDR << 1 | 1)?;
        for (i, o) in out.iter_mut().enumerate() {
            let mut v = 0u8;
            for _ in 0..8 { v = v << 1 | bit_in()? as u8; }
            *o = v;
            bit_out(i + 1 == n)?; // ACK salvo en el ultimo byte
        }
        Ok(())
    })();
    let s = stop();
    r.and(s)
}

/// Libera el bus si el chip quedo a mitad de un byte.
fn bus_clear() {
    release(SDA);
    for _ in 0..9 {
        if scl_up().is_err() { break; }
        low(SCL);
        half();
    }
    let _ = stop();
}

#[derive(Clone, Copy)]
pub struct Touch { pub id: usize, pub down: bool, pub x: i32, pub y: i32 }

pub const NO_TOUCH: Touch = Touch { id: 0, down: false, x: 0, y: 0 };

/// Enciende el chip y lo deja informando toques. Errores: 1 SCL trabado,
/// 2 SDA trabado, 3 el chip no responde.
pub fn touch_init() -> Result<(), u8> {
    wr16(0x4A10_006C, 0x0103); // GPIO 46, entrada
    wr16(0x4A10_007C, 0x0003); // GPIO 54, salida
    set_bits(GPIO2 + OE, TSP_INT);
    clr_bits(0x4A10_0604, 1 << 24 | 1 << 8); // resistencias de subida del I2C3
    wr(GPIO5 + CLEAR, SCL | SDA);
    low(SCL);
    low(SDA);
    wr16(0x4A10_012A, 0x0103); // GPIO 130
    wr16(0x4A10_012C, 0x0103); // GPIO 131
    wr(GPIO2 + CLEAR, TSP_LDO);
    clr_bits(GPIO2 + OE, TSP_LDO);
    ms(200);
    wr(GPIO2 + SET, TSP_LDO);
    release(SCL);
    release(SDA);
    ms(250);
    bus_clear();
    i2c_write(&[0x01, 0x02]) // modo activo, aviso por interrupcion
}

/// Devuelve cuantos eventos dejo en `out`; 0 si no hay novedades.
pub fn touch_poll(out: &mut [Touch; 10]) -> Result<usize, u8> {
    if rd(GPIO2 + IN) & TSP_INT != 0 { return Ok(0); }
    let mut len = [0u8; 1];
    i2c_read(0x0F, &mut len)?;
    let n = len[0] as usize;
    if n == 0 { return Ok(0); }
    if n > 60 || n % 6 != 0 { return Err(4); }
    let mut b = [0u8; 60];
    i2c_read(0x10, &mut b[..n])?;
    let mut c = 0;
    for e in b[..n].chunks_exact(6) {
        let id = (e[0] & 15) as usize;
        let tx = ((e[1] & 0x0F) as i32) << 8 | e[2] as i32;
        let ty = ((e[1] & 0xF0) as i32) << 4 | e[3] as i32;
        if id == 0 || id > 10 || tx > 1023 || ty > 599 { return Err(5); }
        // El chip ya informa en horizontal, igual que la pantalla. (Linux lo gira
        out[c] = Touch { id: id - 1, down: e[0] & 0x80 != 0, x: tx, y: ty };
        c += 1;
    }
    Ok(c)
}

/// Deja el I2C3 como lo tenia Linux. Solo lo usa la prueba.
#[allow(dead_code)]
pub fn touch_release() {
    release(SCL);
    release(SDA);
    wr16(0x4A10_012A, 0x0100);
    wr16(0x4A10_012C, 0x0100);
}
