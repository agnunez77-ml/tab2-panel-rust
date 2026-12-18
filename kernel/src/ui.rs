//! Toques, botones y teclado en pantalla.
use crate::arte::{T22, T30};
use crate::draw::{Font, Screen, Turn, H, W};
use crate::hw::{self, NO_TOUCH};
use crate::io::ticks;

pub const BG: u32 = crate::look::BG;
pub const KEY: u32 = 0x1b212a;
pub const SOFT: u32 = 0x323c4b;
pub const WHITE: u32 = 0xffffff;
pub const GREY: u32 = 0x98a2b3;
pub const GREEN: u32 = 0x3bceac;
pub const RED: u32 = 0xff6b6b;
pub const YELLOW: u32 = 0xffd23f;

pub enum Input { Tap(i32, i32), Power }

struct Hands { at: Option<(i32, i32)>, down: [bool; 10], power: bool, queue: [(i32, i32); 4], n: usize, touched: u32 }
static mut HANDS: Hands = Hands { at: None, down: [false; 10], power: false, queue: [(0, 0); 4], n: 0, touched: 0 };
const POWER: (i32, i32) = (-1, -1);

/// Junta toques y boton. Se llama tambien mientras se espera a la red.
pub fn pump() {
    // Un solo hilo y sin interrupciones: nadie mas usa HANDS durante la llamada.
    let h = unsafe { &mut *(&raw mut HANDS) };
    let mut put = |h: &mut Hands, v| if h.n < 4 { h.queue[h.n] = v; h.n += 1; };
    let p = hw::keys().power;
    let was = core::mem::replace(&mut h.power, p);
    if p && !was { put(h, POWER); }
    let mut ev = [NO_TOUCH; 10];
    let n = hw::touch_poll(&mut ev).unwrap_or(0);
    for t in &ev[..n] {
        let was = core::mem::replace(&mut h.down[t.id], t.down);
        if t.down && !was { put(h, (t.x, t.y)); }
    }
    if n > 0 {
        let held = h.down.iter().any(|d| *d);
        h.at = ev[..n].iter().rev().find(|t| t.down).map(|t| (t.x, t.y)).or(if held { h.at } else { None });
        h.touched = ticks();
        crate::rng::add(h.touched);
    }
}

/// `nap`: milisegundos que descansa el procesador cuando no hay toques.
pub struct Pad { pub last: u32, seen: u32, pub nap: u32 }
impl Pad {
    pub fn new() -> Pad {
        hw::keys_init();
        let _ = hw::touch_init();
        let h = unsafe { &mut *(&raw mut HANDS) };
        h.power = hw::keys().power;
        Pad { last: ticks(), seen: h.touched, nap: 3 }
    }
    /// Primer contacto de un dedo, o el boton de encendido.
    /// Antes muestra en pantalla lo que se haya dibujado.
    pub fn poll(&mut self, s: &mut Screen) -> Option<Input> {
        s.flush();
        pump();
        let h = unsafe { &mut *(&raw mut HANDS) };
        if h.touched != self.seen { self.seen = h.touched; self.last = h.touched; }
        if h.n == 0 { crate::idle::nap(self.nap); return None; }
        let v = h.queue[0];
        h.queue.copy_within(1.., 0);
        h.n -= 1;
        if v == POWER { return Some(Input::Power); }
        let (x, y) = s.turn.view(v.0, v.1);
        Some(Input::Tap(x, y))
    }
    /// Donde esta el dedo ahora, si sigue apoyado (para arrastrar).
    pub fn finger(&self, s: &Screen) -> Option<(i32, i32)> {
        let h = unsafe { &*(&raw const HANDS) };
        // Sin novedades en 2 s se da por levantado: un aviso perdido no deja el arrastre colgado.
        if ticks().wrapping_sub(h.touched) > 2 * 32768 { return None; }
        h.at.map(|(x, y)| s.turn.view(x, y))
    }
    pub fn idle_secs(&self) -> u32 { ticks().wrapping_sub(self.last) / 32768 }
}

pub fn text(t: &[u8]) -> &str { core::str::from_utf8(t).unwrap_or("?") }

/// Texto con `y` como borde superior. Tamano 3 normal, 4 o mas grande.
pub fn say(s: &mut Screen, x: i32, y: i32, z: i32, t: impl AsRef<[u8]>, c: u32) {
    let f: &Font = if z > 3 { &T30 } else { &T22 };
    s.put(x, y + f.size * 4 / 5, f, text(t.as_ref()), c);
}

pub fn button(s: &mut Screen, x: i32, y: i32, w: i32, h: i32, t: impl AsRef<[u8]>, c: u32) {
    let t = text(t.as_ref());
    let f: &Font = if t.len() == 1 { &T30 } else { &T22 };
    s.card(x, y, w, h, 16, c);
    s.put(x + (w - f.width(t)) / 2, y + h / 2 + f.size * 36 / 100, f, t, WHITE);
}

const PAGES: [[&[u8]; 4]; 3] = [
    [b"1234567890", b"qwertyuiop", b"asdfghjkl-", b"zxcvbnm._@"],
    [b"1234567890", b"QWERTYUIOP", b"ASDFGHJKL-", b"ZXCVBNM._@"],
    [b"!\"#$%&'()*", b"+,-./:;<=>", b"?@[\\]^_`{|", b"}~"],
];
const TOP: i32 = 210;
const KH: i32 = 78;
const KW: i32 = 102;

/// Edita `buf` con el teclado. None si se cancela (VOLVER, encendido o 15 min).
pub fn edit(s: &mut Screen, pad: &mut Pad, title: &[u8], buf: &mut [u8], mut n: usize) -> Option<usize> {
    let mut page = 0;
    if s.turn.tall() { s.rotate(Turn::Wide); }
    let (mut keys, mut line) = (true, true);
    pad.last = ticks();
    loop {
        if keys {
            s.rect(0, 0, W, H, BG);
            say(s, 28, 26, 4, title, WHITE);
            button(s, W - 200, 12, 180, 60, "Volver", SOFT);
            for (r, row) in PAGES[page].iter().enumerate() {
                for (i, c) in row.iter().enumerate() {
                    button(s, i as i32 * KW + 3, TOP + r as i32 * KH, KW - 6, KH - 6, &[*c], KEY);
                }
            }
            let y = TOP + 4 * KH;
            button(s, 3, y, 198, KH - 6, if page == 1 { "minúsculas" } else { "MAYÚSCULAS" }, SOFT);
            button(s, 207, y, 198, KH - 6, if page == 2 { "Letras" } else { "Símbolos" }, SOFT);
            button(s, 411, y, 198, KH - 6, "Espacio", KEY);
            button(s, 615, y, 198, KH - 6, "Borrar", 0x7a4a2a);
            button(s, 819, y, 198, KH - 6, "Listo", 0x2c7a55);
            keys = false;
        }
        if line {
            s.rect(0, 96, W, 80, BG);
            s.card(24, 100, W - 48, 70, 18, KEY);
            let mut from = 0;
            while T30.width(text(&buf[from..n])) > W - 120 { from += 1; }
            let e = s.put(48, 146, &T30, text(&buf[from..n]), WHITE);
            s.rect(e + 3, 116, 2, 38, YELLOW);
            line = false;
        }
        if pad.idle_secs() > 900 { return None; }
        let (x, y) = match pad.poll(s) { None => continue, Some(Input::Power) => return None, Some(Input::Tap(x, y)) => (x, y) };
        if y < 80 && x > W - 210 { return None; }
        if y < TOP { continue; }
        let r = ((y - TOP) / KH) as usize;
        if r < 4 {
            if let Some(c) = PAGES[page][r].get((x / KW) as usize) {
                if n < buf.len() { buf[n] = *c; n += 1; line = true; }
            }
            continue;
        }
        match x / 204 {
            0 => { page = if page == 1 { 0 } else { 1 }; keys = true; line = true; }
            1 => { page = if page == 2 { 0 } else { 2 }; keys = true; line = true; }
            2 => if n < buf.len() { buf[n] = b' '; n += 1; line = true; },
            3 => { n = n.saturating_sub(1); line = true; }
            _ => return Some(n),
        }
    }
}
