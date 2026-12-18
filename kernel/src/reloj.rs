//! Hora del reloj interno (TWL6032 por I2C1). Solo lee. Android lo lleva en UTC.
use crate::io::{rd, rd16, ticks, wr, wr16};

const B: usize = 0x4807_0000;
const CLK: usize = 0x4A00_94A0;
const STAT: usize = B + 0x28;
const CNT: usize = B + 0x98;
const DATA: usize = B + 0x9C;
const CON: usize = B + 0xA4;
const CHIP: u16 = 0x48;

fn wait(bit: u16) -> Result<(), u32> {
    let t = ticks();
    loop {
        let s = rd16(STAT);
        if s & 3 != 0 { wr16(STAT, s); return Err(0x100 | s as u32); }
        if s & bit != 0 { return Ok(()); }
        if ticks().wrapping_sub(t) > 1600 { return Err(0x200 | bit as u32); }
    }
}

fn init() -> Result<(), u32> {
    wr(CLK, rd(CLK) & !3 | 2);
    let t = ticks();
    while rd(CLK) >> 16 & 3 != 0 { if ticks().wrapping_sub(t) > 1600 { return Err(1); } }
    wr16(CON, 0);
    wr16(B + 0x10, 0x308); // sin ahorro de energia
    wr16(B + 0xB0, 7); // 96 MHz / 8 = 12 MHz
    wr16(B + 0xB4, 53); // 100 kHz
    wr16(B + 0xB8, 55);
    wr16(B + 0x94, 0);
    wr16(CON, 1 << 15);
    Ok(())
}

pub fn read(reg: u8, out: &mut [u8]) -> Result<(), u32> {
    let t = ticks();
    while rd16(STAT) & 1 << 12 != 0 { if ticks().wrapping_sub(t) > 1600 { return Err(2); } }
    wr16(STAT, 0x6FFF);
    wr16(B + 0xAC, CHIP);
    wr16(CNT, 1);
    wr16(CON, 0x8601); // maestro, escribe, inicio
    wait(1 << 4)?;
    wr16(DATA, reg as u16);
    wr16(STAT, 1 << 4);
    wait(1 << 2)?;
    wr16(STAT, 1 << 2);
    wr16(CNT, out.len() as u16);
    wr16(CON, 0x8403); // maestro, lee, inicio y fin
    for o in out.iter_mut() {
        wait(1 << 3)?;
        *o = rd16(DATA) as u8;
        wr16(STAT, 1 << 3);
    }
    wait(1 << 2)?;
    wr16(STAT, 1 << 2);
    Ok(())
}

pub fn write(reg: u8, v: u8) -> Result<(), u32> {
    let t = ticks();
    while rd16(STAT) & 1 << 12 != 0 { if ticks().wrapping_sub(t) > 1600 { return Err(2); } }
    wr16(STAT, 0x6FFF);
    wr16(B + 0xAC, CHIP);
    wr16(CNT, 2);
    wr16(CON, 0x8603);
    for b in [reg, v] {
        wait(1 << 4)?;
        wr16(DATA, b as u16);
        wr16(STAT, 1 << 4);
    }
    wait(1 << 2)?;
    wr16(STAT, 1 << 2);
    Ok(())
}

/// Enciende LDO4 (2,8 V) y LDO5 (1,8 V): luz, movimiento y brujula. Mismos
/// valores que deja Android. Si la salida ya estaba encendida no la cambia.
pub fn sensors_on() -> Result<(), u32> {
    init()?;
    for (base, volt) in [(0x88, 0x13), (0x98, 0x09)] {
        let mut b = [0; 4];
        read(base, &mut b)?;
        crate::log::hex(b"ldo", u32::from_be_bytes(b));
        if b[2] & 3 != 1 {
            write(base + 3, volt)?;
            write(base + 2, 1)?;
        }
        read(base, &mut b)?;
        crate::log::hex(b"  ahora", u32::from_be_bytes(b));
    }
    Ok(())
}

static mut BASE: (u64, u32) = (0, 0);

/// Segundos desde 1970 (UTC). 0 si el reloj no se pudo leer.
pub fn unix() -> u64 {
    let (s, t) = unsafe { (&raw const BASE).read() };
    if s == 0 { 0 } else { s + (ticks().wrapping_sub(t) / 32768) as u64 }
}

/// Lee la hora; hay que repetirlo al menos una vez por dia.
pub fn sync() -> Result<u64, u32> {
    init()?;
    let (mut a, mut b) = ([0u8; 6], [1u8; 6]);
    for _ in 0..4 {
        read(0, &mut a)?;
        read(0, &mut b)?;
        if a == b { break; }
    }
    if a != b { return Err(3); }
    let d = |v: u8| (v >> 4) as u64 * 10 + (v & 15) as u64;
    let (s, mi, h) = (d(a[0] & 0x7F), d(a[1] & 0x7F), d(a[2] & 0x3F));
    let (day, m, y) = (d(a[3] & 0x3F), d(a[4] & 0x1F), 2000 + d(a[5]));
    if s > 59 || mi > 59 || h > 23 || day == 0 || day > 31 || m == 0 || m > 12 || y < 2025 { return Err(4); }
    // Dias desde 1970, con el ano empezando en marzo.
    let (yy, mm) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = yy * 365 + yy / 4 - yy / 100 + yy / 400 + (mm * 153 + 2) / 5 + day - 1 - 719468;
    let u = days * 86400 + h * 3600 + mi * 60 + s;
    unsafe { (&raw mut BASE).write((u, ticks())) };
    Ok(u)
}
