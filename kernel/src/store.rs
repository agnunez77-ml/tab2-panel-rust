//! Lo que debe sobrevivir a un apagado: red, permiso de HA y posicion del
//! sensor. La copia de trabajo vive en RAM; aca se guarda y se recupera.
//! El contenido nunca va al registro.
use crate::flash;
use crate::io::{rd, wr};
use crate::log;
use alloc::vec;
use alloc::vec::Vec;
use sha1::{Digest, Sha1};

/// (direccion, bytes) de cada dato en RAM: ver conf.rs y ha.rs.
const AREAS: [(usize, usize); 3] = [(0xBF62_0000, 168), (0xBF62_1000, 1008), (UP, 4)];
const UP: usize = 0xBF62_2000;
const LEN: usize = 168 + 1008 + 4;
const MAGIC: &[u8; 8] = b"TAB2GUAR";
/// Cada copia: marca, numero, datos y SHA-1. Se alternan dos, asi un corte de
/// energia durante la grabacion deja sana la anterior.
const SLOT: u32 = 4;

static mut SEQ: u32 = 0;

fn gather() -> Vec<u8> {
    let mut v = Vec::with_capacity(LEN);
    for (a, n) in AREAS { for i in (0..n).step_by(4) { v.extend_from_slice(&rd(a + i).to_le_bytes()); } }
    v
}

fn load(slot: u32) -> Option<(u32, Vec<u8>)> { load_from(slot, flash::read) }

fn load_from(slot: u32, rd_sector: fn(u32, &mut [u8; 512]) -> Result<(), u32>) -> Option<(u32, Vec<u8>)> {
    let mut v = vec![0u8; (SLOT * 512) as usize];
    for i in 0..SLOT {
        let mut b = [0; 512];
        rd_sector(slot * SLOT + i, &mut b).ok()?;
        v[i as usize * 512..][..512].copy_from_slice(&b);
    }
    if &v[..8] != MAGIC || Sha1::digest(&v[..12 + LEN])[..] != v[12 + LEN..][..20] { return None; }
    Some((u32::from_le_bytes([v[8], v[9], v[10], v[11]]), v[12..12 + LEN].to_vec()))
}

fn newest() -> Option<(u32, Vec<u8>)> {
    match (load(0), load(1)) {
        (Some(a), Some(b)) => Some(if a.0.wrapping_sub(b.0) as i32 > 0 { a } else { b }),
        (a, b) => a.or(b),
    }
}

/// Al arrancar: completa lo que falte en RAM con lo guardado.
pub fn restore() {
    if let Err(e) = flash::init() { log::hex(b"guardado no disponible", e); return; }
    let mut moved = false;
    let (seq, v) = match newest() {
        Some(x) => x,
        None => {
            // Primera vez desde boot: lo guardado sigue al final de RECOVERY.
            let old = match (load_from(0, flash::read_old), load_from(1, flash::read_old)) {
                (Some(a), Some(b)) => Some(if a.0.wrapping_sub(b.0) as i32 > 0 { a } else { b }),
                (a, b) => a.or(b),
            };
            let Some(x) = old else { log::line(b"guardado: vacio"); return };
            log::line(b"guardado: migrado desde recovery");
            moved = true;
            (0, x.1)
        }
    };
    unsafe { (&raw mut SEQ).write(seq) };
    log::dec(b"guardado numero", seq);
    let missing = [crate::conf::Conf::load().is_none(), !crate::ha::stored(), up().is_none()];
    let mut at = 0;
    for ((a, n), miss) in AREAS.into_iter().zip(missing) {
        if miss { for i in (0..n).step_by(4) { wr(a + i, u32::from_le_bytes([v[at + i], v[at + i + 1], v[at + i + 2], v[at + i + 3]])); } }
        log::dec(b"  recuperado", miss as u32);
        at += n;
    }
    // Se copia a la zona nueva para no depender mas de RECOVERY.
    if moved { keep(); }
}

/// Graba si algo cambio, y lo relee para comprobar.
pub fn keep() {
    if !flash::ready() { return; }
    // Lo que no es valido se guarda en cero: puede ser basura de la RAM.
    let valid = [crate::conf::Conf::load().is_some(), crate::ha::stored(), up().is_some()];
    let mut now = gather();
    let mut at = 0;
    for ((_, n), ok) in AREAS.into_iter().zip(valid) { if !ok { now[at..at + n].fill(0); } at += n; }
    if newest().is_some_and(|(_, v)| v == now) { return; }
    let seq = unsafe { (&raw const SEQ).read() } + 1;
    let mut v = vec![0u8; (SLOT * 512) as usize];
    v[..8].copy_from_slice(MAGIC);
    v[8..12].copy_from_slice(&seq.to_le_bytes());
    v[12..12 + LEN].copy_from_slice(&now);
    let h = Sha1::digest(&v[..12 + LEN]);
    v[12 + LEN..][..20].copy_from_slice(&h);
    let slot = seq & 1;
    for i in 0..SLOT {
        let mut b = [0; 512];
        b.copy_from_slice(&v[i as usize * 512..][..512]);
        if let Err(e) = flash::write(slot * SLOT + i, &b) { log::hex(b"guardado FALLO", e); return; }
    }
    if load(slot).is_some_and(|(s, d)| s == seq && d == now) {
        unsafe { (&raw mut SEQ).write(seq) };
        log::dec(b"guardado y verificado", seq);
    } else { log::line(b"guardado: NO COINCIDE"); }
}

/// Hacia donde apunta "arriba" en el sensor con la tablet horizontal y derecha.
/// Palabra: 0x5550 | brillo (8 bits) | b7 brillo elegido, b6 automatico, b0-1 orientacion.
pub fn up() -> Option<(i32, i32)> {
    let w = rd(UP);
    if w & 0xFFFF_003C != 0x5550_0000 { return None; }
    Some(match w & 3 { 0 => (1, 0), 1 => (-1, 0), 2 => (0, 1), _ => (0, -1) })
}
pub fn set_up(x: i32, y: i32) {
    let keep = if up().is_some() { rd(UP) & 0xFFC0 } else { 0 };
    wr(UP, 0x5550_0000 | keep | if x.abs() > y.abs() { (x < 0) as u32 } else { 2 + (y < 0) as u32 });
}
/// Brillo elegido: (automatico, valor).
pub fn bright() -> Option<(bool, u32)> {
    let w = rd(UP);
    if up().is_none() || w & 0x80 == 0 { return None; }
    Some((w & 0x40 != 0, (w >> 8) & 0xFF))
}
pub fn set_bright(auto: bool, v: u32) {
    if up().is_none() { return; }
    wr(UP, rd(UP) & 0xFFFF_0003 | 0x80 | (auto as u32) << 6 | v.min(255) << 8);
}
