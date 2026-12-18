//! WiFi BCM4330: identificacion, carga del firmware y ordenes al firmware.
//! Secuencia segun el controlador publico brcmfmac de Linux.
use crate::hw::ms;
use crate::io::ticks;
use crate::{log, sdio};
use sdio::{read8, us, write8};

static FW: &[u8] = include_bytes!("../firmware/fw_sta.bin");
static NVRAM: &[u8] = include_bytes!("../firmware/nvram.txt");
const RAM: u32 = 0x48000; // 294912 bytes, lo que informa Linux

const CHIPCOMMON: u32 = 0x1800_0000;
const CLKCSR: u32 = 0x1000E;
/// Identificadores de los bloques internos.
const D11: usize = 0;
const SOCRAM: usize = 1;
const SDIOD: usize = 2;
const CM3: usize = 3;
const IDS: [u32; 4] = [0x812, 0x80E, 0x829, 0x82A];

pub type Res<T> = Result<T, Error>;
/// Paso en que fallo y detalle.
#[derive(Clone, Copy)]
pub struct Error { pub step: &'static [u8], pub code: u32 }
fn at<T>(step: &'static [u8], r: Result<T, u32>) -> Res<T> { r.map_err(|code| Error { step, code }) }
fn err<T>(step: &'static [u8], code: u32) -> Res<T> { Err(Error { step, code }) }

/// Direccion propia, de administracion local: no usa la de fabrica (/efs).
pub const MAC: [u8; 6] = [0x02, 0x54, 0x41, 0x42, 0x32, 0x01];
const BUF: usize = 2048;
/// Recepcion: los avisos (resultados de busqueda, por ejemplo) superan los 2 KB.
const RXBUF: usize = 8192;

pub struct Wifi {
    window: u32,
    base: [u32; 4],
    wrap: [u32; 4],
    seq: u8,
    credit: u8,
    ioctl_id: u16,
    pub rx: [u8; RXBUF],
    tx: [u8; BUF],
}

/// Que trama quedo en `rx`, y desde donde hasta donde va su contenido.
pub enum Frame { Control(usize, usize), Event(usize, usize), Data(usize, usize) }

fn le32(b: &[u8], i: usize) -> u32 { u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) }
fn le16(b: &[u8], i: usize) -> u16 { u16::from_le_bytes([b[i], b[i + 1]]) }
pub fn be16(b: &[u8], i: usize) -> u16 { u16::from_be_bytes([b[i], b[i + 1]]) }
pub fn be32(b: &[u8], i: usize) -> u32 { u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) }

impl Wifi {
    pub const fn new() -> Self {
        Wifi { window: 1, base: [0; 4], wrap: [0; 4], seq: 0, credit: 1, ioctl_id: 0, rx: [0; RXBUF], tx: [0; BUF] }
    }

    fn win(&mut self, a: u32) -> Result<u32, u32> {
        let w = a & !0x7FFF;
        if w != self.window {
            self.window = 1;
            write8(1, 0x1000A, (w >> 8) as u8)?;
            write8(1, 0x1000B, (w >> 16) as u8)?;
            write8(1, 0x1000C, (w >> 24) as u8)?;
            self.window = w;
        }
        Ok(a & 0x7FFF | 0x8000)
    }
    fn r32(&mut self, a: u32) -> Result<u32, u32> {
        let o = self.win(a)?;
        let mut b = [0u8; 4];
        sdio::read(1, o, true, &mut b)?;
        Ok(u32::from_le_bytes(b))
    }
    fn w32(&mut self, a: u32, v: u32) -> Result<(), u32> {
        let o = self.win(a)?;
        sdio::write(1, o, true, &v.to_le_bytes())
    }
    /// Escribe en la RAM del chip sin cruzar la ventana de 32 KB.
    fn ram_write(&mut self, mut a: u32, mut d: &[u8]) -> Result<(), u32> {
        while !d.is_empty() {
            let n = d.len().min(2048).min(0x8000 - (a as usize & 0x7FFF));
            let o = self.win(a)?;
            if n % 4 == 0 { sdio::write(1, o, true, &d[..n])?; }
            else {
                let whole = n & !3;
                if whole > 0 { sdio::write(1, o, true, &d[..whole])?; }
                let mut t = [0u8; 4];
                t[..n - whole].copy_from_slice(&d[whole..n]);
                sdio::write(1, o + whole as u32, true, &t)?;
            }
            a += n as u32;
            d = &d[n..];
        }
        Ok(())
    }
    /// Cuenta bytes distintos entre la RAM del chip y `d`.
    fn ram_check(&mut self, mut a: u32, mut d: &[u8]) -> Result<u32, u32> {
        let mut bad = 0;
        let mut t = [0u8; 512];
        while !d.is_empty() {
            let n = d.len().min(512);
            let o = self.win(a)?;
            sdio::read(1, o, true, &mut t[..(n + 3) & !3])?;
            bad += t[..n].iter().zip(&d[..n]).filter(|(x, y)| x != y).count() as u32;
            a += n as u32;
            d = &d[n..];
        }
        Ok(bad)
    }

    /// Lee del chip la tabla de sus bloques internos (EROM).
    fn scan_cores(&mut self) -> Res<()> {
        let mut p = at(b"EROM", self.r32(CHIPCOMMON + 0xFC))?;
        log::hex(b"erom", p);
        let (mut id, mut base, mut wrap) = (0, 0, 0);
        for _ in 0..256 {
            let v = at(b"EROM", self.r32(p))?;
            p += 4;
            let end = v & 0xF == 0xF;
            if end || v & 0xF == 1 {
                if let Some(i) = IDS.iter().position(|x| *x == id) {
                    if self.base[i] == 0 { self.base[i] = base; self.wrap[i] = wrap; }
                }
                if end { break; }
                id = v >> 8 & 0xFFF;
                (base, wrap) = (0, 0);
                p += 4; // segunda palabra: revision y cantidades
            } else if v & 7 == 5 {
                let kind = v >> 6 & 3;
                if v & 8 != 0 { p += 4; } // direccion de 64 bits
                if v >> 4 & 3 == 3 {
                    let size = at(b"EROM", self.r32(p))?;
                    p += 4;
                    if size & 8 != 0 { p += 4; }
                }
                let a = v & 0xFFFF_F000;
                if kind == 0 && base == 0 { base = a; }
                if kind >= 2 && wrap == 0 { wrap = a; }
            }
        }
        for i in 0..4 {
            log::hex(b"bloque", IDS[i]);
            log::hex(b"  base", self.base[i]);
            log::hex(b"  control", self.wrap[i]);
            if self.base[i] == 0 || self.wrap[i] == 0 { return err(b"FALTA UN BLOQUE", IDS[i]); }
        }
        Ok(())
    }

    fn disable(&mut self, c: usize, pre: u32, reset: u32) -> Result<(), u32> {
        let w = self.wrap[c];
        if self.r32(w + 0x800)? & 1 == 0 {
            self.w32(w + 0x408, pre | 3)?;
            self.r32(w + 0x408)?;
            self.w32(w + 0x800, 1)?;
            us(30);
        }
        self.w32(w + 0x408, reset | 3)?;
        self.r32(w + 0x408)?;
        Ok(())
    }
    fn enable(&mut self, c: usize, pre: u32, reset: u32, post: u32) -> Result<(), u32> {
        self.disable(c, pre, reset)?;
        let w = self.wrap[c];
        for _ in 0..50 {
            if self.r32(w + 0x800)? & 1 == 0 { break; }
            self.w32(w + 0x800, 0)?;
            us(60);
        }
        self.w32(w + 0x408, post | 1)?;
        self.r32(w + 0x408)?;
        Ok(())
    }

    fn wait_clk(&mut self, bit: u8, limit: u32) -> Result<(), u32> {
        let mut v = 0;
        for _ in 0..limit {
            v = read8(1, CLKCSR)?;
            if v & bit != 0 { return Ok(()); }
            ms(1);
        }
        Err(0xC500_0000 | v as u32)
    }

    /// Enciende e identifica el chip.
    pub fn probe(&mut self) -> Res<()> {
        log::hex(b"sdio_ocr", at(b"SDIO", sdio::init())?);
        at(b"FUNCION 1", (|| {
            write8(0, 2, 2)?;
            for _ in 0..100 { if read8(0, 3)? & 2 != 0 { return Ok(()); } ms(2); }
            Err(1)
        })())?;
        at(b"RELOJ ALP", (|| {
            write8(1, CLKCSR, 0x28)?;
            self.wait_clk(0x40, 50)?;
            write8(1, CLKCSR, 0x21)?;
            us(65);
            write8(1, 0x1000F, 0)
        })())?;
        let id = at(b"ID", self.r32(CHIPCOMMON))?;
        log::hex(b"chip_id", id);
        if id & 0xFFFF != 0x4330 { return err(b"CHIP DESCONOCIDO", id); }
        self.scan_cores()
    }

    /// Carga firmware y configuracion, y lo pone en marcha.
    pub fn boot(&mut self) -> Res<()> {
        let t = ticks();
        at(b"DETENER", (|| {
            self.disable(CM3, 0, 0)?;
            self.enable(D11, 0xC, 4, 4)?;
            self.enable(SOCRAM, 0, 0, 0)
        })())?;
        at(b"FIRMWARE", self.ram_write(0, FW))?;
        let bad = at(b"VERIFICAR", self.ram_check(0, FW))?;
        log::dec(b"firmware_bytes_mal", bad);
        if bad > 0 { return err(b"FIRMWARE CORRUPTO", bad); }
        // NVRAM: "clave=valor" separados por cero, sin comentarios.
        let mut n = 0;
        for l in NVRAM.split(|c| *c == b'\n' || *c == b'\r') {
            if l.is_empty() || l[0] == b'#' || !l.contains(&b'=') { continue; }
            self.tx[n..n + l.len()].copy_from_slice(l);
            n += l.len();
            self.tx[n] = 0;
            n += 1;
        }
        self.tx[n] = 0;
        n += 1;
        while n % 4 != 0 { self.tx[n] = 0; n += 1; }
        let words = (n / 4) as u32;
        self.tx[n..n + 4].copy_from_slice(&(!words << 16 | words & 0xFFFF).to_le_bytes());
        n += 4;
        let v = self.tx;
        at(b"NVRAM", self.ram_write(RAM - n as u32, &v[..n]))?;
        if at(b"NVRAM", self.ram_check(RAM - n as u32, &v[..n]))? > 0 { return err(b"NVRAM CORRUPTA", 0); }
        let sd = self.base[SDIOD];
        at(b"ARRANQUE", (|| {
            self.w32(sd + 0x20, !0)?;
            self.enable(CM3, 0, 0, 0)
        })())?;
        at(b"RELOJ HT", (|| {
            write8(1, CLKCSR, 0)?;
            us(60);
            write8(1, CLKCSR, 0x10)?;
            self.wait_clk(0x80, 1000)?;
            write8(1, CLKCSR, 0x12)
        })())?;
        at(b"FUNCION 2", (|| {
            self.w32(sd + 0x48, 4 << 16)?;
            write8(0, 2, 6)?;
            for _ in 0..1500 { if read8(0, 3)? & 4 != 0 { return Ok(()); } ms(2); }
            Err(read8(0, 3)? as u32)
        })())?;
        at(b"AVISOS", (|| {
            self.w32(sd + 0x24, 0xF0)?;
            write8(1, 0x10008, 8)
        })())?;
        log::dec(b"firmware_listo_ms", ticks().wrapping_sub(t) / 33);
        Ok(())
    }

    /// Copia al registro el estado y la consola interna del firmware.
    pub fn diagnose(&mut self) -> Result<(), u32> {
        log::hex(b"reloj", read8(1, CLKCSR)? as u32);
        for a in [0x600, 0x604, 0x608, 0x60C, 0x618, 0x61C] { log::hex(b"pmu", self.r32(CHIPCOMMON + a)?); }
        for a in [0x408, 0x500, 0x800] { let w = self.wrap[CM3]; log::hex(b"arm", self.r32(w + a)?); }
        let sh = self.r32(RAM - 4)?;
        log::hex(b"compartida", sh);
        if sh >= RAM || sh & 3 != 0 { return Ok(()); }
        for i in 0..7 { log::hex(b"  ", self.r32(sh + i * 4)?); }
        let con = self.r32(sh + 20)?;
        if con >= RAM || con & 3 != 0 { return Ok(()); }
        let (p, size) = (self.r32(con + 8)?, self.r32(con + 12)?);
        if p >= RAM || p & 3 != 0 || size > 8192 { return Ok(()); }
        log::line(b"--- consola del firmware");
        for i in 0..size.min(2048) / 4 {
            for c in self.r32(p + i * 4)?.to_le_bytes() {
                if c == b'\n' || (32..127).contains(&c) { log::text(&[c]); }
            }
        }
        log::line(b"\n--- fin de consola");
        Ok(())
    }

    /// Recibe una trama, si hay.
    pub fn poll(&mut self) -> Res<Option<Frame>> {
        let t = ticks();
        let r = self.poll_inner();
        use crate::log::stat::*;
        add(&POLLS, 1);
        add(&POLL_TICKS, ticks().wrapping_sub(t));
        if matches!(r, Ok(Some(_))) { add(&RX_FRAMES, 1); add(&RX_TICKS, ticks().wrapping_sub(t)); }
        r
    }

    fn poll_inner(&mut self) -> Res<Option<Frame>> {
        let sd = self.base[SDIOD];
        let st = at(b"ESTADO", self.r32(sd + 0x20))?;
        if st & 0x80 != 0 {
            at(b"ESTADO", (|| {
                self.w32(sd + 0x20, 0x80)?;
                self.r32(sd + 0x4C)?;
                self.w32(sd + 0x40, 2)
            })())?;
        }
        if st & 0x40 == 0 { return Ok(None); }
        // Se baja el aviso antes de leer; si no habia mas tramas, el largo es 0.
        let mut h = [0u8; 64];
        at(b"LEER", sdio::read(2, 0x8000, false, &mut h))?;
        let (len, inv) = (le16(&h, 0) as usize, le16(&h, 2) as usize);
        if len == 0 {
            at(b"ESTADO", self.w32(sd + 0x20, 0x40))?;
            // Pudo llegar una justo antes de bajar el aviso: se mira de nuevo.
            at(b"LEER", sdio::read(2, 0x8000, false, &mut h))?;
            if le16(&h, 0) == 0 { return Ok(None); }
            return self.finish(h);
        }
        if len ^ inv != 0xFFFF { return err(b"TRAMA INVALIDA", le32(&h, 0)); }
        self.finish(h)
    }

    fn finish(&mut self, h: [u8; 64]) -> Res<Option<Frame>> {
        let (len, inv) = (le16(&h, 0) as usize, le16(&h, 2) as usize);
        if len ^ inv != 0xFFFF || len < 12 { return err(b"TRAMA INVALIDA", le32(&h, 0)); }
        if len > RXBUF {
            // Demasiado grande: se lee y se descarta, sin cortar la conexion.
            let mut left = ((len + 3) & !3) - 64;
            while left > 0 {
                let n = left.min(RXBUF);
                at(b"LEER", sdio::read(2, 0x8000, false, &mut self.rx[..n]))?;
                left -= n;
            }
            crate::log::dec(b"trama descartada, bytes", len as u32);
            self.credit = h[9];
            return Ok(None);
        }
        self.rx[..64].copy_from_slice(&h);
        if len > 64 { at(b"LEER", sdio::read(2, 0x8000, false, &mut self.rx[64..(len + 3) & !3]))?; }
        self.credit = h[9];
        let off = h[7] as usize;
        if off < 12 || off > len { return err(b"TRAMA INVALIDA", off as u32); }
        Ok(match h[5] & 15 {
            0 if len >= off + 16 => Some(Frame::Control(off, len)),
            c @ (1 | 2) if len >= off + 4 => {
                let d = off + 4 + self.rx[off + 3] as usize * 4;
                if d > len { None } else if c == 1 { Some(Frame::Event(d, len)) } else { Some(Frame::Data(d, len)) }
            }
            _ => None,
        })
    }

    /// Envia lo que hay en `tx` desde el byte 12.
    fn send(&mut self, chan: u8, len: usize) -> Res<()> {
        let n = len as u16;
        self.tx[..2].copy_from_slice(&n.to_le_bytes());
        self.tx[2..4].copy_from_slice(&(!n).to_le_bytes());
        self.tx[4..12].copy_from_slice(&[self.seq, chan, 0, 12, 0, 0, 0, 0]);
        self.seq = self.seq.wrapping_add(1);
        let end = (len + 3) & !3;
        self.tx[len..end].fill(0);
        at(b"ENVIAR", sdio::write(2, 0x8000, true, &self.tx[..end]))
    }
    pub fn can_send(&self) -> bool { let d = self.credit.wrapping_sub(self.seq); d != 0 && d & 0x80 == 0 }

    /// Envia una trama Ethernet. Devuelve false si el chip no tiene lugar.
    pub fn transmit(&mut self, f: &[u8]) -> Res<bool> {
        if !self.can_send() { crate::log::stat::add(&crate::log::stat::NO_CREDIT, 1); }
        if !self.can_send() || f.len() > BUF - 20 { return Ok(false); }
        crate::log::stat::add(&crate::log::stat::TX_FRAMES, 1);
        self.tx[12..16].copy_from_slice(&[0x20, 0, 0, 0]);
        self.tx[16..16 + f.len()].copy_from_slice(f);
        self.send(2, 16 + f.len())?;
        Ok(true)
    }

    /// Orden al firmware. La respuesta queda en `rx`; devuelve donde.
    pub fn ioctl(&mut self, name: &'static [u8], cmd: u32, set: bool, data: &[u8], room: usize) -> Res<(usize, usize)> {
        let n = data.len().max(room);
        self.ioctl_id += 1;
        let id = self.ioctl_id;
        self.tx[12..28 + n].fill(0);
        self.tx[12..16].copy_from_slice(&cmd.to_le_bytes());
        self.tx[16..20].copy_from_slice(&(n as u32).to_le_bytes());
        self.tx[20..24].copy_from_slice(&((id as u32) << 16 | (set as u32) << 1).to_le_bytes());
        self.tx[28..28 + data.len()].copy_from_slice(data);
        self.send(0, 28 + n)?;
        let t = ticks();
        while ticks().wrapping_sub(t) < 2 * 32768 {
            if let Some(Frame::Control(a, b)) = self.poll()? {
                let flags = le32(&self.rx, a + 8);
                if flags >> 16 != id as u32 { continue; }
                if flags & 1 != 0 { return err(name, le32(&self.rx, a + 12)); }
                return Ok((a + 16, b));
            }
        }
        err(name, sdio::E_TIME)
    }
    pub fn set(&mut self, name: &'static [u8], cmd: u32, v: u32) -> Res<()> {
        self.ioctl(name, cmd, true, &v.to_le_bytes(), 0).map(|_| ())
    }
    pub fn get_var(&mut self, name: &'static [u8], room: usize) -> Res<(usize, usize)> {
        let mut b = [0u8; 40];
        b[..name.len()].copy_from_slice(name);
        self.ioctl(name, 262, false, &b[..name.len() + 1], room)
    }
    pub fn set_var(&mut self, name: &'static [u8], v: &[u8]) -> Res<()> {
        let mut b = [0u8; 256];
        let n = name.len() + 1;
        b[..n - 1].copy_from_slice(name);
        b[n..n + v.len()].copy_from_slice(v);
        self.ioctl(name, 263, true, &b[..n + v.len()], 0).map(|_| ())
    }

    /// Version, direccion propia, avisos y radio encendida.
    pub fn up(&mut self) -> Res<()> {
        let (a, b) = self.get_var(b"ver", 200)?;
        let v = &self.rx[a..b];
        log::line(v.split(|c| *c == 0 || *c == b'\n').next().unwrap_or(b"?"));
        self.set_var(b"cur_etheraddr", &MAC)?;
        // Enlace, autenticacion, desconexion, PSK y resultados de busqueda.
        let mut mask = [0u8; 16];
        for e in [0, 1, 3, 5, 6, 7, 11, 12, 16, 23, 26, 46, 69] { mask[e / 8] |= 1 << (e % 8); }
        self.set_var(b"event_msgs", &mask)?;
        self.set_var(b"roam_off", &1u32.to_le_bytes())?;
        self.set_var(b"mpc", &0u32.to_le_bytes())?;
        self.set(b"WLC_UP", 2, 0)?;
        self.set(b"WLC_SET_PM", 86, 0)
    }

    pub fn leave(&mut self) -> Res<()> { self.ioctl(b"WLC_DISASSOC", 52, true, &[0; 12], 0).map(|_| ()) }

    /// Pide asociarse con WPA2-PSK. El resultado llega como avisos.
    pub fn join(&mut self, ssid: &[u8], ie: &[u8], ap: Option<([u8; 6], u16)>) -> Res<()> {
        self.ioctl(b"WLC_DISASSOC", 52, true, &[0; 12], 0).ok();
        self.set(b"WLC_SET_INFRA", 20, 1)?;
        self.set(b"WLC_SET_AUTH", 22, 0)?;
        self.set(b"WLC_SET_WSEC", 134, 4)?;
        self.set(b"WLC_SET_WPA_AUTH", 165, 0x80)?;
        self.set_var(b"wpaie", ie)?;
        let mut p = [0u8; 52];
        let n = ssid.len().min(32);
        p[0] = n as u8;
        p[4..4 + n].copy_from_slice(&ssid[..n]);
        let mut len = 36;
        if let Some((mac, chan)) = ap {
            p[36..42].copy_from_slice(&mac);
            p[44] = 1;
            p[48..50].copy_from_slice(&chan.to_le_bytes());
            len = 52;
        }
        self.ioctl(b"WLC_SET_SSID", 26, true, &p[..len], 0).map(|_| ())
    }

    /// Instala una clave AES: la propia (con `peer`) o la del grupo (con `rsc`).
    pub fn key(&mut self, index: u32, k: &[u8; 16], peer: Option<&[u8; 6]>, rsc: Option<&[u8; 8]>) -> Res<()> {
        let mut p = [0u8; 164];
        p[..4].copy_from_slice(&index.to_le_bytes());
        p[4] = 16;
        p[8..24].copy_from_slice(k);
        p[112] = 4; // AES-CCM
        if let Some(m) = peer { p[156..162].copy_from_slice(m); } else { p[116] = 2; }
        if let Some(r) = rsc {
            p[132] = 1;
            p[140..144].copy_from_slice(&r[2..6]);
            p[144..146].copy_from_slice(&r[..2]);
        }
        self.set_var(b"wsec_key", &p)
    }

    /// Busca redes; llama a `f(nombre, senal, punto de acceso, canal)` por cada aviso.
    pub fn scan(&mut self, mut f: impl FnMut(&[u8], i32, &[u8; 6], u16)) -> Res<()> {
        let mut p = [0u8; 72];
        p[0] = 1;
        p[4] = 1;
        p[6] = 0x34;
        p[44..50].fill(0xFF); // cualquier punto de acceso
        p[50] = 2;
        p[52..68].fill(0xFF);
        self.set_var(b"escan", &p)?;
        let t = ticks();
        while ticks().wrapping_sub(t) < 8 * 32768 {
            let Some(Frame::Event(a, b)) = self.poll()? else { continue };
            if b - a < 72 || be16(&self.rx, a + 12) != 0x886C || be32(&self.rx, a + 28) != 69 { continue; }
            let status = be32(&self.rx, a + 32);
            if status != 8 {
                return if status == 0 { Ok(()) } else { err(b"BUSQUEDA", status) };
            }
            let i = a + 72 + 12;
            if b < i + 89 { continue; }
            let n = (self.rx[i + 18] as usize).min(32);
            let mut ap = [0u8; 6];
            ap.copy_from_slice(&self.rx[i + 8..i + 14]);
            f(&self.rx[i + 19..i + 19 + n], le16(&self.rx, i + 78) as i16 as i32, &ap, le16(&self.rx, i + 72));
        }
        err(b"BUSQUEDA", sdio::E_TIME)
    }
}

static mut WIFI: Wifi = Wifi::new();
/// Unico dueno: se llama una sola vez, desde kmain.
pub fn device() -> &'static mut Wifi { unsafe { &mut *(&raw mut WIFI) } }
