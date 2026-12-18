//! Pizarra: dibuja con el dedo. Vol+ borra, Vol- cambia el color y Encendido
//! o SALIR terminan. Sin actividad tambien termina, para no quedar colgada.
use crate::draw::{Screen, H, W};
use crate::hw::{self, Touch, NO_TOUCH};
use crate::io::ticks;
use crate::plat;

const COLORS: [u32; 5] = [0xffffff, 0xffd23f, 0x3bceac, 0xff6b6b, 0x7aa2ff];
const BG: u32 = 0x101828;
const BAR: i32 = 92;

fn bar(s: &mut Screen, color: usize, touch: Result<(), u8>) {
    s.rect(0, 0, W, BAR, 0x1d2939);
    s.rect(16, 16, 60, 60, COLORS[color]);
    match touch {
        Ok(()) => s.text(96, 30, 4, b"TACTIL OK", 0x3bceac),
        Err(e) => {
            s.text(96, 30, 4, b"TACTIL ERROR", 0xff6b6b);
            s.text(408, 30, 4, &[b'0' + e % 10], 0xff6b6b);
        }
    }
    s.rect(W - 540, 16, 164, 60, if plat::cache_is_on() { 0x027a48 } else { 0x344054 });
    s.text(W - 518, 32, 4, b"CACHE", 0xffffff);
    s.rect(W - 360, 16, 164, 60, 0x344054);
    s.text(W - 350, 32, 4, b"BORRAR", 0xffffff);
    s.rect(W - 180, 16, 164, 60, 0xb42318);
    s.text(W - 158, 32, 4, b"SALIR", 0xffffff);
}

fn canvas(s: &mut Screen) {
    s.rect(0, BAR, W, H - BAR, BG);
    s.text(16, H - 36, 3, b"VOL MAS BORRA   VOL MENOS COLOR   ENCENDIDO SALE", 0x667085);
}

/// Borra y muestra cuanto tardo: sirve para comparar sin y con cache.
fn clear_timed(s: &mut Screen) {
    let t = ticks();
    canvas(s);
    let us = ticks().wrapping_sub(t) * 15625 / 512;
    plat::note(b"borrado_us", us);
    s.text(16, BAR + 12, 3, b"BORRADO EN US:", 0x667085);
    s.num(16 + 15 * 18, BAR + 12, 3, us, 10, 1, 0xffd23f);
}

pub fn run(s: &mut Screen, idle_secs: u32) {
    let mut color = 0;
    s.rect(0, 0, W, H, BG);
    s.text(308, 280, 4, b"INICIANDO TACTIL", 0x98a2b3);
    hw::keys_init();
    let mut state = hw::touch_init();
    plat::note(b"tactil_error", state.err().unwrap_or(0) as u32);
    bar(s, color, state);
    clear_timed(s);

    let mut last: [Option<(i32, i32)>; 10] = [None; 10];
    let mut ev: [Touch; 10] = [NO_TOUCH; 10];
    let mut prev = hw::keys();
    let (mut active, mut key_t, mut errors) = (ticks(), ticks(), 0u32);
    while ticks().wrapping_sub(active) < idle_secs * 32768 {
        let k = hw::keys();
        // 20 ms sin cambios para ignorar los rebotes del boton.
        if k != prev && ticks().wrapping_sub(key_t) > 655 {
            (active, key_t) = (ticks(), ticks());
            if k.power && !prev.power { return; }
            // Los dos volumenes juntos: error a proposito, para ver su pantalla.
            if k.up && k.down { plat::fail(); }
            if k.up && !prev.up { clear_timed(s); }
            if k.down && !prev.down {
                color = (color + 1) % COLORS.len();
                bar(s, color, state);
            }
            prev = k;
        }
        if state.is_err() { continue; }
        let n = match hw::touch_poll(&mut ev) {
            Ok(n) => { if n > 0 { errors = 0; } n }
            Err(e) => {
                // Tras varios fallos seguidos reinicia el chip una vez por tanda.
                errors += 1;
                if errors >= 5 {
                    errors = 0;
                    last = [None; 10];
                    state = hw::touch_init().map_err(|_| e);
                    bar(s, color, state);
                }
                continue;
            }
        };
        for t in &ev[..n] {
            active = ticks();
            let p = (t.x, t.y);
            let first = last[t.id].is_none();
            if !t.down { last[t.id] = None; continue; }
            if p.1 < BAR {
                last[t.id] = Some(p);
                if first && p.0 >= W - 180 { return; }
                if first && p.0 >= W - 360 { clear_timed(s); }
                else if first && p.0 >= W - 540 {
                    let r = plat::cache_on();
                    bar(s, color, state);
                    clear_timed(s);
                    if let Err(m) = r { s.text(16, BAR + 48, 3, m, 0xff6b6b); }
                }                continue;
            }
            let from = last[t.id].filter(|q| q.1 >= BAR).unwrap_or(p);
            s.line(from, p, 6, BAR, COLORS[(color + t.id) % COLORS.len()]);
            last[t.id] = Some(p);
        }
    }
}
