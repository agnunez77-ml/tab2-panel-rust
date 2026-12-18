//! Aspecto del panel: donde va cada cosa y como se ve. Sin hardware ni red,
//! para poder mirarlo tambien en la vista previa (../herramientas/src/bin/vista.rs).
use crate::arte as a;
use crate::draw::{Icon, Screen};
use alloc::string::String;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind { Toggle, Confirm, Status }
use Kind::*;

pub struct Tile { pub name: &'static str, pub id: &'static str, pub kind: Kind, hue: u32, icon: &'static Icon }
pub const fn t(name: &'static str, id: &'static str, kind: Kind, hue: u32, icon: &'static Icon) -> Tile { Tile { name, id, kind, hue, icon } }

pub const AMBER: u32 = 0xffd27a;
pub const AQUA: u32 = 0x8fcbff;
pub const PEACH: u32 = 0xffb68c;
pub const MINT: u32 = 0x9de2b8;

/// Los que mueven agua o cambian un automatismo piden un segundo toque para encender.
/// La bomba solo se muestra: la enciende HA cuando se abre una valvula.
pub use crate::casa::TILES;
pub const N: usize = TILES.len();

#[derive(Clone, Copy, PartialEq)]
pub enum Val { Unknown, On, Off, Gone }
#[derive(Clone, Copy, PartialEq)]
pub enum Note { None, Ask, Auto, Failed }

/// Estado de un boton: lo que dice HA, lo pedido que falta confirmar y el aviso.
#[derive(Clone, Copy)]
pub struct Cell { pub val: Val, pub want: Option<bool>, pub sent: u32, pub note: Note, pub noted: u32 }
pub const EMPTY: Cell = Cell { val: Val::Unknown, want: None, sent: 0, note: Note::None, noted: 0 };

#[derive(Clone, Copy, PartialEq)]
pub enum Link { NoWifi, Opening, Live }

/// Todo lo que no es boton.
#[derive(Clone, PartialEq)]
pub struct Info {
    /// Minutos desde 1970, ya en hora local.
    pub minute: i64,
    pub temp: String,
    pub humidity: String,
    pub sky: String,
    pub rain: Val,
    /// Porcentaje, y si esta cargando.
    pub battery: Option<(u32, bool)>,
    pub link: Link,
}

pub const BG: u32 = 0x0e1217;
const CARD: u32 = 0x1b212a;
const CHIP: u32 = 0x29313d;
const INK: u32 = 0xeceff4;
const SOFT: u32 = 0x98a3b3;
const FAINT: u32 = 0x5f6a79;
const DARK: u32 = 0x16181c;
const ALERT: u32 = 0xff8a7a;

/// Con la camara a pantalla completa no se dibuja nada mas.
static FULL: AtomicBool = AtomicBool::new(false);
pub fn set_full(on: bool) { FULL.store(on, Relaxed) }
pub fn full() -> bool { FULL.load(Relaxed) }

pub type Rect = (i32, i32, i32, i32);
fn inside(r: Rect, x: i32, y: i32) -> bool { x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3 }

const GAP: i32 = 10;
/// Columnas iguales dentro de un ancho.
fn column(x: i32, w: i32, n: i32, i: i32) -> (i32, i32) {
    let c = (w - GAP * (n - 1)) / n;
    (x + i * (c + GAP), c)
}

pub fn place(tall: bool, i: usize) -> Rect {
    let i = i as i32;
    if tall {
        let (row, n, k) = match i { 0..=2 => (0, 3, i), 3..=5 => (1, 3, i - 3), 7..=9 => (2, 3, i - 7), 6 => (3, 2, 0), _ => (3, 2, 1) };
        let (x, w) = column(24, 552, n, k);
        (x, 604 + row * 102, w, 92)
    } else {
        let (row, n, k) = if i < 6 { (0, 6, i) } else { (1, 5, i - 6) };
        let (x, w) = column(16, 992, n, k);
        (x, 396 + row * 102, w, 92)
    }
}

/// Lugar de la camara dentro del panel.
pub fn camera_at(tall: bool) -> Rect { if tall { (52, 294, 496, 279) } else { (48, 34, 576, 324) } }

pub fn hit(tall: bool, x: i32, y: i32) -> Option<usize> { (0..N).find(|i| inside(place(tall, *i), x, y)) }
pub fn on_camera(tall: bool, x: i32, y: i32) -> bool { inside(camera_at(tall), x, y) }
/// Boton de brillo, al lado de la salida.
fn bright_at(tall: bool) -> Rect { if tall { (464, 216, 48, 48) } else { (896, 328, 48, 48) } }
pub fn on_bright(tall: bool, x: i32, y: i32) -> bool { let r = bright_at(tall); inside((r.0 - 6, r.1 - 14, r.2 + 12, r.3 + 28), x, y) }

/// Brillo minimo que se puede elegir.
pub const LOW: u32 = 8;
/// Panel de brillo: encima de la camara, que se pausa mientras esta abierto.
fn sheet_at(tall: bool) -> Rect { let (x, y, w, h) = camera_at(tall); (x + 16, y + (h - 220) / 2, w - 32, 220) }
fn track_at(tall: bool) -> Rect { let (x, y, w, _) = sheet_at(tall); (x + 64, y + 84, w - 128, 48) }
pub enum Sheet { Track(u32), Auto, Done, Inside }
/// Que se toco del panel de brillo; None si fue afuera.
pub fn sheet_hit(tall: bool, x: i32, y: i32) -> Option<Sheet> {
    let (sx, sy, sw, sh) = sheet_at(tall);
    if !inside((sx, sy, sw, sh), x, y) { return None; }
    let t = track_at(tall);
    if inside((t.0 - 40, t.1 - 8, t.2 + 80, t.3 + 16), x, y) { return Some(Sheet::Track(track_value(tall, x))); }
    if y > sy + sh - 72 { return Some(if x < sx + sw / 2 { Sheet::Auto } else { Sheet::Done }); }
    Some(Sheet::Inside)
}
pub fn track_value(tall: bool, x: i32) -> u32 {
    let (tx, _, tw, _) = track_at(tall);
    (LOW as i32 + (x - tx).clamp(0, tw) * (100 - LOW as i32) / tw) as u32
}
pub fn sheet(s: &mut Screen, auto: bool, v: u32) {
    let tall = s.turn.tall();
    let (x, y, w, h) = sheet_at(tall);
    s.card(x - 3, y - 3, w + 6, h + 6, 27, BG);
    s.card(x, y, w, h, 24, CARD);
    s.put(x + 24, y + 46, &a::B21, "Brillo", INK);
    let pct = alloc::format!("{v} %");
    s.put(x + w - 24 - a::T22.width(&pct), y + 46, &a::T22, &pct, SOFT);
    let (tx, ty, tw, th) = track_at(tall);
    s.icon(tx - 46, ty + 9, &a::DIM, SOFT);
    s.icon(tx + tw + 16, ty + 9, &a::BRIGHT, AMBER);
    let cy = ty + th / 2;
    s.rect(tx - 18, ty, tw + 36, th, CARD);
    s.card(tx, cy - 6, tw, 12, 6, CHIP);
    let k = tx + v.saturating_sub(LOW).min(100 - LOW) as i32 * tw / (100 - LOW as i32);
    s.card(tx, cy - 6, (k - tx).max(12), 12, 6, AMBER);
    s.card(k - 17, cy - 17, 34, 34, 17, INK);
    let (by, bw) = (y + h - 62, (w - 48 - 12) / 2);
    let (bg, fg) = if auto { (AQUA, DARK) } else { (CHIP, SOFT) };
    s.card(x + 24, by, bw, 44, 22, bg);
    let t = "Automático";
    let tx0 = x + 24 + (bw - a::B18.width(t) - 30) / 2;
    s.icon(tx0, by + 11, &a::AUTO, fg);
    s.put(tx0 + 30, by + 29, &a::B18, t, fg);
    let bx = x + 24 + bw + 12;
    s.card(bx, by, bw, 44, 22, CHIP);
    s.put(bx + (bw - a::B18.width("Listo")) / 2, by + 29, &a::B18, "Listo", INK);
}

fn exit_at(tall: bool) -> Rect { if tall { (528, 216, 48, 48) } else { (960, 328, 48, 48) } }
/// Salida: en rojo, esperando el segundo toque.
pub fn exit_button(s: &mut Screen, armed: bool) {
    if full() { return; }
    let (ex, ey, ew, eh) = exit_at(s.turn.tall());
    s.card(ex, ey, ew, eh, 24, if armed { ALERT } else { CARD });
    s.icon(ex + 9, ey + 9, &a::LEAVE, if armed { DARK } else { SOFT });
}
/// Aviso sobre la camara mientras la salida espera el segundo toque.
pub fn leave_hint(s: &mut Screen) {
    if full() { return; }
    let (x, y, w, h) = camera_at(s.turn.tall());
    let t = "Tocá salir otra vez para ir a Lineage";
    let tw = a::B18.width(t) + 48;
    s.card(x + (w - tw) / 2, y + h - 64, tw, 44, 22, ALERT);
    s.put(x + (w - tw) / 2 + 24, y + h - 35, &a::B18, t, DARK);
}
pub fn exit(tall: bool, x: i32, y: i32) -> bool { let r = exit_at(tall); inside((r.0 - 14, r.1 - 14, r.2 + 28, r.3 + 28), x, y) }

pub fn tile(s: &mut Screen, i: usize, c: &Cell) {
    if full() { return; }
    let t = &TILES[i];
    let (x, y, w, h) = place(s.turn.tall(), i);
    // Lo pedido se muestra enseguida; si HA no lo confirma, vuelve atras.
    let on = c.want.unwrap_or(c.val == Val::On);
    let known = matches!(c.val, Val::On | Val::Off);
    let word = match (c.note, c.want, c.val) {
        (Note::Ask, ..) => "¿Confirmás?",
        (Note::Auto, ..) => "Automática",
        (Note::Failed, ..) => "No responde",
        (_, Some(true), _) => "Prendiendo",
        (_, Some(false), _) => "Apagando",
        (_, _, Val::On) => if t.kind == Status { "En marcha" } else { "Encendido" },
        (_, _, Val::Off) => if t.kind == Status { "Detenida" } else { "Apagado" },
        (_, _, Val::Gone) => "Sin datos",
        _ => "...",
    };
    let (bg, chip, pic, name, state) = if c.note == Note::Ask || c.note == Note::Auto { (0x3a4763, 0x52638a, 0xffffff, 0xffffff, 0xd3dcf2) }
        else if c.note != Note::None { (0x5a2b2b, 0x7a3b39, 0xffffff, 0xffffff, 0xffc9c2) }
        else if on { (t.hue, 0xffffff, DARK, DARK, 0x4a4437) }
        else if known { (CARD, CHIP, 0xc3ccd8, INK, SOFT) }
        else { (0x14191f, 0x1c222b, FAINT, FAINT, FAINT) };
    s.rect(x, y, w, h, BG);
    s.card(x, y, w, h, 18, bg);
    s.card(x + 10, y + 10, 36, 36, 18, chip);
    s.icon(x + 17, y + 17, t.icon, pic);
    // La bomba no se toca: se marca con un candado de texto discreto.
    if t.kind == Status { s.put(x + w - 12 - a::T15.width("auto"), y + 26, &a::T15, "auto", state); }
    s.put(x + 12, y + h - 30, &a::B18, t.name, name);
    s.put(x + 12, y + h - 11, &a::T15, word, state);
}

const DAYS: [&str; 7] = ["Jueves", "Viernes", "Sábado", "Domingo", "Lunes", "Martes", "Miércoles"];

/// Fecha civil a partir de los dias desde 1970.
fn date(days: i64) -> String {
    let z = days + 719468;
    let era = z / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    alloc::format!("{d:02}/{m:02}/{}", yoe + era * 400 + (m <= 2) as i64)
}

fn weather(s: &mut Screen, x: i32, y: i32, sky: &str) -> &'static str {
    let (sun, gold, grey, blue) = (0xffc94d, 0xffd769, 0xd5dde8, 0x7cc0ff);
    let storm = |s: &mut Screen| { s.icon(x, y - 8, &a::CLOUD, grey); s.icon(x + 26, y + 54, &a::STORM, gold); };
    match sky {
        "sunny" => { s.icon(x, y, &a::SUN, sun); "Soleado" }
        "clear-night" => { s.icon(x, y, &a::MOON, 0xcfd8ff); "Despejado" }
        "partlycloudy" => { s.icon(x, y, &a::PARTLY_SUN, sun); s.icon(x, y, &a::PARTLY_CLOUD, grey); "Algo nublado" }
        "cloudy" => { s.icon(x, y, &a::CLOUD, grey); "Nublado" }
        "rainy" | "pouring" => { s.icon(x, y - 8, &a::CLOUD, grey); s.icon(x, y - 8, &a::DROPS, blue); if sky == "rainy" { "Lluvia" } else { "Lluvia fuerte" } }
        "lightning" | "lightning-rainy" => { storm(s); "Tormenta" }
        "hail" | "snowy" | "snowy-rainy" => { s.icon(x, y - 8, &a::CLOUD, grey); s.icon(x, y - 8, &a::DROPS, 0xffffff); if sky == "hail" { "Granizo" } else { "Nieve" } }
        "fog" => { s.icon(x, y, &a::FOG, grey); "Niebla" }
        "windy" | "windy-variant" => { s.icon(x, y, &a::WIND, grey); "Ventoso" }
        _ => { s.icon(x, y, &a::CLOUD, FAINT); "Sin datos" }
    }
}

fn battery(s: &mut Screen, x: i32, y: i32, b: Option<(u32, bool)>) -> i32 {
    let Some((pct, charging)) = b else { return x };
    let pct = pct.min(100);
    let c = if charging { MINT } else if pct < 15 { ALERT } else { SOFT };
    s.card(x, y - 15, 34, 18, 5, c);
    s.card(x + 2, y - 13, 30, 14, 3, BG);
    s.rect(x + 35, y - 10, 3, 8, c);
    s.card(x + 4, y - 11, (26 * pct as i32 / 100).max(3), 10, 2, c);
    let e = s.put(x + 46, y, &a::T18, &alloc::format!("{pct} %"), if charging || pct < 15 { c } else { SOFT });
    if charging { s.icon(e + 3, y - 15, &a::BOLT, c); e + 22 } else { e }
}

/// Reloj, clima, bateria y conexion.
pub fn head(s: &mut Screen, i: &Info) {
    if full() { return; }
    let tall = s.turn.tall();
    // (x del reloj, y de la linea base del reloj, ancho de la zona)
    let x = if tall { 24 } else { 676 };
    if tall { s.rect(0, 0, s.w, 266, BG); } else { s.rect(668, 0, s.w - 668, 384, BG); }
    let (h, m) = (i.minute / 60 % 24, i.minute % 60);
    s.put(x - 4, 106, &a::CLOCK, &alloc::format!("{h:02}:{m:02}"), INK);
    let days = i.minute / 1440;
    let e = s.put(x, if tall { 156 } else { 146 }, if tall { &a::T30 } else { &a::T22 }, DAYS[(days % 7) as usize], INK);
    s.put(e + 10, if tall { 156 } else { 146 }, &a::T22, &date(days), SOFT);
    let (wx, wy) = if tall { (348, 22) } else { (668, 160) };
    let sky = weather(s, wx, wy, &i.sky);
    if !i.temp.is_empty() {
        let cut: &str = i.temp.get(..4).unwrap_or(&i.temp);
        s.put(wx + 104, wy + 66, &a::BIG, &alloc::format!("{}°", cut.trim_end_matches('.')).replace('.', ","), INK);
    }
    let hum = if i.humidity.is_empty() { String::new() } else { alloc::format!(" · {} %", i.humidity) };
    if tall {
        s.put(wx + 8, wy + 134, &a::T22, sky, INK);
        if !hum.is_empty() { s.put(wx + 8, wy + 162, &a::T18, &alloc::format!("Humedad{}", &hum[3..]), SOFT); }
    } else {
        let e = s.put(x, 270, &a::T18, sky, INK);
        s.put(e, 270, &a::T18, &hum, SOFT);
    }
    // Lluvia
    let (cx, cy) = if tall { (24, 180) } else { (x, 284) };
    let (bg, c, t) = match i.rain {
        Val::On => (AQUA, DARK, "Alerta de lluvia"),
        Val::Off => (CARD, SOFT, "Sin alerta de lluvia"),
        _ => (CARD, FAINT, "Lluvia sin datos"),
    };
    s.card(cx, cy, 56 + a::T18.width(t), 36, 18, bg);
    s.icon(cx + 12, cy + 3, &a::DROP, c);
    s.put(cx + 44, cy + 24, &a::T18, t, c);
    // Bateria, WiFi y salida
    let by = if tall { 252 } else { 362 };
    let e = battery(s, x, by, i.battery) + 16;
    s.icon(e, by - 19, &a::WIFI, match i.link { Link::Live => SOFT, Link::Opening => AMBER, Link::NoWifi => ALERT });
    let word = match i.link { Link::Live => "", Link::Opening => "Conectando", Link::NoWifi => "Sin WiFi" };
    s.put(e + 30, by, &a::T18, word, AMBER);
    let (ex, ey, ew, eh) = exit_at(tall);
    s.card(ex, ey, ew, eh, 24, CARD);
    s.icon(ex + 9, ey + 9, &a::LEAVE, SOFT);
    let (bx, by, bw, bh) = bright_at(tall);
    s.card(bx, by, bw, bh, 24, CARD);
    s.icon(bx + 9, by + 9, &a::BRIGHT, SOFT);
}

/// La camara, en su lugar o a pantalla completa. Sin imagen, un aviso.
pub fn camera(s: &mut Screen, img: Option<(i32, i32, &[u32])>, note: &str) {
    let big = full();
    let (x, y, w, h) = if big { (0, 0, s.w, s.h) } else { camera_at(s.turn.tall()) };
    match img {
        Some((iw, ih, px)) => s.image(x, y, w, h, iw, ih, px, !big, 0),
        None => { s.rect(x, y, w, h, if big { 0 } else { BG }); if !big { s.card(x, y, w, h, 22, CARD); } }
    }
    if !big { s.corners(x, y, w, h, 22, BG); }
    // Etiqueta: punto rojo si la imagen es actual.
    let label = if note.is_empty() { "Frente" } else { note };
    let lw = a::T15.width(label) + 34;
    s.card(x + 12, y + 12, lw, 28, 14, 0x0e1217);
    s.card(x + 23, y + 22, 8, 8, 4, if note.is_empty() { 0xff4d4d } else { FAINT });
    s.put(x + 38, y + 31, &a::T15, label, INK);
}

/// Dibuja todo desde cero (sin la imagen: la pone `camera`).
pub fn all(s: &mut Screen, i: &Info, cells: &[Cell; N]) {
    s.rect(0, 0, s.w, s.h, if full() { 0 } else { BG });
    if full() { return; }
    head(s, i);
    for k in 0..N { tile(s, k, &cells[k]); }
}
