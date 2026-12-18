//! Bateria, carga, luz, movimiento y brillo. Los buses I2C se manejan pin a pin.
//! Al cargador solo se le consulta el estado: su configuracion no se toca.
use crate::hw::ms;
use crate::io::{rd, ticks, wr, wr16};
use crate::log;

const BASES: [usize; 6] = [0x4A31_0000, 0x4805_5000, 0x4805_7000, 0x4805_9000, 0x4805_B000, 0x4805_D000];
const CLKS: [usize; 6] = [0x4A30_7838, 0x4A00_9460, 0x4A00_9468, 0x4A00_9470, 0x4A00_9478, 0x4A00_9480];

fn bank(g: u32) -> (usize, u32) { (BASES[g as usize / 32], 1 << (g % 32)) }
pub fn gpio(g: u32) -> bool { let (b, m) = bank(g); rd(b + 0x138) & m != 0 }

/// Un bus I2C de dos pines con salida abierta. Errores: 1 SCL, 2 SDA, 3 no responde.
#[derive(Clone, Copy)]
pub struct Bus { scl: u32, sda: u32 }

impl Bus {
    fn low(&self, g: u32) { let (b, m) = bank(g); wr(b + 0x134, rd(b + 0x134) & !m) }
    fn free(&self, g: u32) { let (b, m) = bank(g); wr(b + 0x134, rd(b + 0x134) | m) }
    fn half(&self) { let (b, _) = bank(self.scl); for _ in 0..24 { rd(b + 0x134); } }
    pub fn init(&self) {
        for g in [self.scl, self.sda] {
            self.free(g);
            let (b, m) = bank(g);
            wr(b + 0x190, m); // la salida vale siempre 0: se conmuta la direccion
        }
        for _ in 0..9 {
            if self.up().is_err() { break; }
            self.low(self.scl);
            self.half();
        }
        let _ = self.stop();
    }
    fn up(&self) -> Result<(), u8> {
        self.free(self.scl);
        let t = ticks();
        while !gpio(self.scl) { if ticks().wrapping_sub(t) > 330 { return Err(1); } }
        self.half();
        Ok(())
    }
    fn start(&self) -> Result<(), u8> {
        self.free(self.sda);
        self.half();
        self.up()?;
        if !gpio(self.sda) { return Err(2); }
        self.low(self.sda);
        self.half();
        self.low(self.scl);
        self.half();
        Ok(())
    }
    fn stop(&self) -> Result<(), u8> {
        self.low(self.sda);
        self.half();
        self.up()?;
        self.free(self.sda);
        self.half();
        Ok(())
    }
    fn put(&self, b: bool) -> Result<(), u8> {
        if b { self.free(self.sda) } else { self.low(self.sda) }
        self.half();
        self.up()?;
        self.low(self.scl);
        Ok(())
    }
    fn get(&self) -> Result<bool, u8> {
        self.free(self.sda);
        self.half();
        self.up()?;
        let b = gpio(self.sda);
        self.low(self.scl);
        Ok(b)
    }
    fn byte(&self, v: u8) -> Result<(), u8> {
        for i in (0..8).rev() { self.put(v >> i & 1 == 1)?; }
        if self.get()? { Err(3) } else { Ok(()) }
    }
    pub fn write(&self, addr: u8, data: &[u8]) -> Result<(), u8> {
        let r = (|| { self.start()?; self.byte(addr << 1)?; for b in data { self.byte(*b)?; } Ok(()) })();
        let s = self.stop();
        r.and(s)
    }
    pub fn read(&self, addr: u8, reg: u8, out: &mut [u8]) -> Result<(), u8> {
        let n = out.len();
        let r = (|| {
            self.start()?;
            self.byte(addr << 1)?;
            self.byte(reg)?;
            self.start()?; // inicio repetido
            self.byte(addr << 1 | 1)?;
            for (i, o) in out.iter_mut().enumerate() {
                let mut v = 0;
                for _ in 0..8 { v = v << 1 | self.get()? as u8; }
                *o = v;
                self.put(i + 1 == n)?;
            }
            Ok(())
        })();
        let s = self.stop();
        r.and(s)
    }
    pub fn reg(&self, addr: u8, reg: u8) -> Result<u8, u8> { let mut b = [0]; self.read(addr, reg, &mut b)?; Ok(b[0]) }
    fn word(&self, addr: u8, reg: u8) -> Result<u16, u8> { let mut b = [0; 2]; self.read(addr, reg, &mut b)?; Ok(u16::from_le_bytes(b)) }
}

const SENSORS: Bus = Bus { scl: 132, sda: 133 };
const ACCEL: u8 = 0x18; // BMA254
const LIGHT: u8 = 0x1C; // AL3201
const GAUGE: u8 = 0x36; // MAX17042
const PWM: usize = 0x4808_6000; // temporizador 10: brillo

static mut GAUGE_BUS: Option<Bus> = None;

pub fn init() {
    for c in CLKS { wr(c, rd(c) & !3 | 1); }
    ms(1);
    if let Err(e) = crate::reloj::sensors_on() { log::hex(b"energia de sensores", e); }
    ms(20);
    for p in [0x8A, 0x8C, 0x9C, 0x9E, 0xE0, 0xDE] { wr16(0x4A10_0000 + p, 0x011B); }
    wr(0x4A10_0604, rd(0x4A10_0604) & !(1 << 28 | 1 << 12)); // resistencias de subida del I2C4
    wr16(0x4A10_012E, 0x0103);
    wr16(0x4A10_0130, 0x0103);
    SENSORS.init();
    // El medidor esta en uno de estos tres pares de pines.
    for b in [Bus { scl: 61, sda: 62 }, Bus { scl: 65, sda: 66 }, Bus { scl: 99, sda: 98 }] {
        b.init();
        if b.word(GAUGE, 0x09).is_ok() { unsafe { (&raw mut GAUGE_BUS).write(Some(b)) }; break; }
    }
    // Movimiento: despierto, 2 g, filtro de 15 Hz.
    let _ = SENSORS.write(ACCEL, &[0x11, 0]);
    ms(3);
    let _ = SENSORS.write(ACCEL, &[0x0F, 3]);
    let _ = SENSORS.write(ACCEL, &[0x10, 9]);
    for r in [[1, 1], [2, 2], [0, 3]] { let _ = SENSORS.write(LIGHT, &r); }
}

/// Deja los pines de sensores como los espera Android.
pub fn release() {
    wr16(0x4A10_012E, 0x0100);
    wr16(0x4A10_0130, 0x0100);
}

/// Aceleracion en los tres ejes; 1024 = 1 g.
pub fn accel() -> Result<[i32; 3], u8> {
    let mut b = [0; 6];
    SENSORS.read(ACCEL, 2, &mut b)?;
    let f = |i: usize| (i16::from_le_bytes([b[i], b[i + 1]]) >> 4) as i32;
    Ok([f(0), f(2), f(4)])
}

pub fn light() -> Result<u32, u8> {
    Ok(SENSORS.reg(LIGHT, 0x0C)? as u32 | (SENSORS.reg(LIGHT, 0x0D)? as u32) << 8)
}

#[derive(Clone, Copy, Default)]
pub struct Battery { pub percent: u32, pub mv: u32, pub ma: i32, pub temp: i32, pub plugged: bool, pub charging: bool }

pub fn battery() -> Option<Battery> {
    let b = unsafe { (&raw const GAUGE_BUS).read() }?;
    let w = |r| b.word(GAUGE, r).ok();
    Some(Battery {
        percent: (w(0x06)? >> 8) as u32,
        mv: (w(0x09)? >> 3) as u32 * 625 / 1000,
        ma: w(0x0B)? as i16 as i32 * 15625 / 100_000,
        temp: (w(0x08)? as i16 >> 8) as i32,
        plugged: !gpio(32),
        charging: !gpio(142),
    })
}

/// Vuelca todo al registro, para comparar con lo que informa Android.
pub fn report() {
    let show = |n: &[u8], r: Result<u32, u8>| match r { Ok(v) => log::hex(n, v), Err(e) => { log::text(n); log::dec(b" ERROR", e as u32); } };
    show(b"accel_id", SENSORS.reg(ACCEL, 0).map(u32::from));
    for _ in 0..5 {
        match accel() {
            Ok(a) => for (n, v) in [&b"x"[..], b"y", b"z"].iter().zip(a) { log::text(if v < 0 { b"-" } else { b"+" }); log::dec(n, v.unsigned_abs()); },
            Err(e) => log::dec(b"accel ERROR", e as u32),
        }
        ms(100);
    }
    for r in [0, 1, 2, 0x0C, 0x0D] { show(b"luz_reg", SENSORS.reg(LIGHT, r).map(u32::from)); }
    match unsafe { (&raw const GAUGE_BUS).read() } {
        None => log::line(b"medidor de bateria NO encontrado"),
        Some(b) => {
            log::dec(b"medidor_scl", b.scl);
            for r in [0x00, 0x05, 0x06, 0x08, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x10, 0x1D, 0x21, 0xFF] {
                log::hex(b"reg", r as u32);
                show(b"  med", b.word(GAUGE, r).map(u32::from));
            }
        }
    }
    if let Some(b) = battery() {
        log::dec(b"bateria_pct", b.percent);
        log::dec(b"bateria_mv", b.mv);
        log::text(if b.ma < 0 { b"descarga " } else { b"carga " });
        log::dec(b"ma", b.ma.unsigned_abs());
        log::dec(b"bateria_c", b.temp.unsigned_abs());
        log::dec(b"enchufada", b.plugged as u32);
        log::dec(b"cargando", b.charging as u32);
    }
    for b in [Bus { scl: 61, sda: 62 }, Bus { scl: 65, sda: 66 }, Bus { scl: 99, sda: 98 }] {
        if b.reg(0x4D, 0x31).is_err() { continue; }
        log::dec(b"cargador_scl", b.scl);
        for r in (0..0x0B).chain(0x30..0x37) {
            log::hex(b"reg", r as u32);
            show(b"  carg", b.reg(0x4D, r).map(u32::from));
        }
    }
    log::hex(b"pwm_clk", rd(0x4A00_9428));
    log::hex(b"pwm_pin", rd(0x4A10_00D4)); // mitad alta: salida del temporizador
    if rd(0x4A00_9428) >> 16 & 3 == 0 {
        for o in [0x24, 0x28, 0x2C, 0x38] { log::hex(b"pwm", rd(PWM + o)); }
    }
}

/// Brillo de 1 a 100. Periodo y modo iguales a los que usa Android; debajo de
/// 4 % de ciclo la luz se apaga.
pub fn brightness(level: u32) {
    if rd(0x4A00_9428) & 3 != 2 {
        wr(0x4A00_9428, rd(0x4A00_9428) & !3 | 2);
        let t = ticks();
        while rd(0x4A00_9428) >> 16 & 3 != 0 { if ticks().wrapping_sub(t) > 330 { return; } }
    }
    let l = level.clamp(1, 100);
    // Cuadratica: el ojo nota mas los cambios con poca luz.
    let on = 46 + 1082 * l * l / 10_000;
    wr(PWM + 0x2C, 0xFFFF_FB50);
    wr(PWM + 0x38, 0xFFFF_FB50 + on);
    if rd(PWM + 0x24) != 0x1843 {
        wr(PWM + 0x28, 0xFFFF_FB50);
        wr(PWM + 0x24, 0x1843);
        wr16(0x4A10_00D6, 0x0201);
    }
}

/// Luz de la pantalla (GPIO 95). El dibujo y los toques siguen funcionando.
pub fn backlight(on: bool) {
    let (b, m) = bank(95);
    wr(b + if on { 0x194 } else { 0x190 }, m);
    wr(b + 0x134, rd(b + 0x134) & !m);
}
