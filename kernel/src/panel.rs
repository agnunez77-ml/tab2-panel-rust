//! Panel de pared: reloj, clima, bateria y botones de Home Assistant.
//! Aca esta el comportamiento; el aspecto esta en look.rs.
use crate::draw::{Screen, Turn};
use crate::ha::{self, Ha};
use crate::io::ticks;
use crate::look::{self, tile as draw_tile, Info, Kind::{Status, Toggle}, Link, Note, Val, N, TILES};
use crate::cam::{Cam, Image};
use crate::net::{Net, State};
use crate::ui::{Input, Pad};
use crate::arte::{T22, T30};
use crate::{idle, log, reloj, sens, store};
use alloc::string::String;

use crate::casa::{RAIN, WEATHER, ZONE};
/// Hora de Argentina.
const SEC: u32 = 32768;

fn parse(s: &str) -> Val {
    match s { "on" => Val::On, "off" => Val::Off, _ => Val::Gone }
}

/// Que borde esta arriba, o None si esta acostada o a mitad de camino.
/// `up`: lectura con la tablet horizontal y derecha.
fn facing(a: [i32; 3], up: (i32, i32)) -> Option<Turn> {
    let top = a[0] * up.0 + a[1] * up.1;
    let right = a[0] * up.1 - a[1] * up.0;
    if top.abs().max(right.abs()) < 450 || top.abs().abs_diff(right.abs()) < 250 { return None; }
    Some(match (top.abs() > right.abs(), top > 0, right > 0) {
        (true, true, _) => Turn::Wide,
        (true, false, _) => Turn::WideFlip,
        (_, _, true) => Turn::Tall,
        _ => Turn::TallFlip,
    })
}

/// Una sola vez: pide sostenerla derecha y tocar, para saber donde es arriba.
fn calibrate(s: &mut Screen, pad: &mut Pad, net: &mut Net, ssid: &[u8]) {
    s.rotate(Turn::Wide);
    let (w, h) = (s.w, s.h);
    let mut line = "Se hace una sola vez, para que la pantalla gire bien.";
    pad.last = ticks();
    let entered = pad.last;
    loop {
        s.rect(0, 0, w, h, look::BG);
        for (y, f, t, c) in [(230, &T30, "Sostené la tablet horizontal, leyendo este cartel derecho,", 0xffffff), (275, &T30, "y tocá la pantalla.", 0xffffff), (350, &T22, line, 0x98a3b3)] {
            s.put((w - f.width(t)) / 2, y, f, t, c);
        }
        loop {
            let limit = if pad.last == entered { crate::red::ALONE } else { 120 };
            if pad.idle_secs() > limit || net.keep(ssid).is_err() { return; }
            match pad.poll(s) { None => continue, Some(Input::Power) => return, _ => break }
        }
        let Ok(a) = sens::accel() else { return };
        let (x, y) = (a[0].abs(), a[1].abs());
        if x.max(y) >= 350 && x.abs_diff(y) >= 200 {
            store::set_up(a[0], a[1]);
            store::keep();
            log::text(if a[0] < 0 { b"arriba -" } else { b"arriba +" });
            log::dec(b"x", x as u32);
            log::text(if a[1] < 0 { b"       -" } else { b"       +" });
            log::dec(b"y", y as u32);
            return;
        }
        line = "Está muy acostada: levantala un poco más y tocá de nuevo.";
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Light { Full, Dim, Dark }

/// Devuelve true si hay que volver a ingresar a HA; false para salir.
pub fn run(s: &mut Screen, pad: &mut Pad, net: &mut Net, ha: &mut Ha, ssid: &[u8], idle: u32) -> bool {
    if store::up().is_none() { calibrate(s, pad, net, ssid); }
    let up = store::up();
    let (mut t_power, mut slept) = (ticks(), idle::slept());
    let (mut frames0, mut net0) = (0u32, 0u32);
    let mut cells = [look::EMPTY; N];
    let mut ids: [&str; N + 3] = [WEATHER; N + 3];
    ids[N + 1] = RAIN;
    ids[N + 2] = crate::cam::CAMERA;
    // Estado de la camara en HA: sin conexion no se piden imagenes.
    let mut cam_ok = true;
    for i in 0..N { ids[i] = TILES[i].id; }

    let mut info = Info { minute: 0, temp: String::new(), humidity: String::new(), sky: String::new(), rain: Val::Unknown, battery: None, link: Link::Opening };
    let mut drawn: Option<Info> = None;
    let mut turning: Option<(Turn, u32)> = None;
    let (mut live, mut retry, mut fails, mut events) = (false, ticks(), 0u32, 0u32);
    let mut synced = ticks();
    let (mut t_move, mut t_light, mut t_bat) = (ticks(), ticks(), ticks().wrapping_sub(60 * SEC));
    let mut pose: Option<[i32; 3]> = None;
    // Brillo: automatico (sigue la luz, corrido segun el gusto del usuario) o fijo.
    let (mut auto_b, mut bv) = store::bright().unwrap_or((true, 50));
    let mut lux = sens::light().unwrap_or(300);
    let first = aim(auto_b, bv, lux);
    let (mut lit, mut level, mut target) = (Light::Full, first, first);
    let (mut sheet, mut dragging) = (None::<u32>, false);
    let mut leave: Option<u32> = None;
    let mut awake = ticks();
    let mut moves = 0u32;
    sens::backlight(true);
    sens::brightness(level);
    let mut cam = match Cam::new() { Ok(c) => Some(c), Err(e) => { log::hex(e.step, e.code); None } };
    let mut shot: Option<Image> = None;
    let mut cam_note = "Conectando";
    look::set_full(false);
    // Redibuja todo, con la ultima imagen de la camara.
    let redraw = |s: &mut Screen, info: &Info, cells: &[look::Cell; N], shot: &Option<Image>, note: &str| {
        look::all(s, info, cells);
        look::camera(s, shot.as_ref().map(|i| (i.w, i.h, &i.px[..])), note);
    };
    pad.last = ticks();
    let entered = pad.last;

    let again = loop {
        info.minute = (reloj::unix() as i64 + ZONE) / 60;
        info.link = if net.state != State::Online { Link::NoWifi } else if live { Link::Live } else { Link::Opening };
        match &drawn {
            None => redraw(s, &info, &cells, &shot, cam_note),
            Some(d) if *d != info => look::head(s, &info),
            _ => {}
        }
        if drawn.as_ref() != Some(&info) { drawn = Some(info.clone()); }
        // El reloj interno manda; se relee cada hora.
        if ticks().wrapping_sub(synced) > 3600 * SEC { synced = ticks(); let _ = reloj::sync(); }

        // Movimiento: levantarla o tocarla la enciende.
        if ticks().wrapping_sub(t_move) > SEC / 8 {
            t_move = ticks();
            if let Ok(a) = sens::accel() {
                if let Some(p) = pose {
                    let d: u32 = (0..3).map(|i| (a[i] - p[i]).unsigned_abs()).sum();
                    if d > 150 { awake = ticks(); moves += 1; if moves <= 8 { log::dec(b"movimiento", d); } }
                }
                pose = Some(a);
                // Medio segundo en la posicion nueva, para no girar de paso.
                match up.and_then(|u| facing(a, u)).filter(|t| *t != s.turn) {
                    None => turning = None,
                    Some(t) => match turning {
                        Some((u, t0)) if u == t => if ticks().wrapping_sub(t0) > SEC / 2 {
                            turning = None;
                            log::text(if a[0] < 0 { b"giro -" } else { b"giro +" });
                            log::dec(b"x", a[0].unsigned_abs());
                            log::text(if a[1] < 0 { b"     -" } else { b"     +" });
                            log::dec(b"y", a[1].unsigned_abs());
                            if sheet.take().is_some() { dragging = false; store::set_bright(auto_b, bv); }
                            s.rotate(t);
                            let t = ticks();
                            redraw(s, &info, &cells, &shot, cam_note);
                            s.flush();
                            log::dec(b"     redibujo_ms", ticks().wrapping_sub(t) / 33);
                        },
                        _ => turning = Some((t, ticks())),
                    },
                }
            }
        }
        if ticks().wrapping_sub(t_light) > SEC {
            t_light = ticks();
            // Parecido a Android: en un ambiente interior (~300) queda cerca del 40 %.
            if let Ok(l) = sens::light() { lux = l; target = aim(auto_b, bv, lux); }
        }
        let still = ticks().wrapping_sub(awake) / SEC;
        let next = if still > 90 { Light::Dark } else if still > 45 { Light::Dim } else { Light::Full };
        if next != lit {
            if lit == Light::Dark { sens::backlight(true); }
            if next == Light::Dark { sens::backlight(false); }
            if next == Light::Dim { sens::brightness(5); }
            // Con la pantalla baja tambien descansan mas el procesador y la radio.
            if (lit == Light::Full) != (next == Light::Full) && net.state == State::Online { net.rest(next != Light::Full); }
            pad.nap = if next == Light::Full { 3 } else { 15 };
            lit = next;
            log::dec(b"pantalla", next as u32);
            if next == Light::Full { sens::brightness(level); }
        } else if lit == Light::Full && level.abs_diff(target) > 3 {
            level = if target > level { level + 1 } else { level - 1 };
            sens::brightness(level);
        }
        if ticks().wrapping_sub(t_bat) > 10 * SEC {
            t_bat = ticks();
            if let Some(b) = sens::battery() { info.battery = Some((b.percent, b.ma > 0)); }
        }

        if ticks().wrapping_sub(t_power) > 20 * SEC {
            let (dt, ds) = (ticks().wrapping_sub(t_power) / 100, idle::slept().wrapping_sub(slept));
            (t_power, slept) = (ticks(), idle::slept());
            log::dec(b"descanso_pct", ds / dt.max(1));
            log::dec(b"  pantalla", lit as u32);
            if let Some(b) = sens::battery() { log::text(if b.ma < 0 { b"  descarga_" } else { b"  carga_" }); log::dec(b"ma", b.ma.unsigned_abs()); }
            log::dec(b"  memoria_kb", crate::heap_kb());
            log::dec(b"  brillo", if lit == Light::Full { level } else { 5 });
            if let Ok(l) = sens::light() { log::dec(b"  luz", l); }
            if let Some(c) = cam.as_ref() {
                let (f, n) = (c.frames - frames0, c.net_ms - net0);
                (frames0, net0) = (c.frames, c.net_ms);
                log::dec(b"  camara_cuadros_x10_por_s", f * 327_680 / (dt * 100).max(1));
                if f > 0 { log::dec(b"  camara_red_ms_promedio", n / f); }
            }
        }

        let mut order: Option<(usize, bool)> = None;
        let mut close_sheet = false;
        if leave.is_some_and(|t| ticks().wrapping_sub(t) > 4 * SEC) {
            leave = None;
            look::exit_button(s, false);
            if sheet.is_none() { look::camera(s, shot.as_ref().map(|i| (i.w, i.h, &i.px[..])), cam_note); }
        }
        let was_dark = lit == Light::Dark;
        let input = pad.poll(s);
        if input.is_some() { awake = ticks(); }
        match input {
            // Con la pantalla apagada, el primer toque solo la enciende.
            Some(Input::Tap(..)) if was_dark => {}
            Some(Input::Power) if crate::PRUEBA => break false,
            // Instalado: el boton apaga o prende la pantalla.
            Some(Input::Power) => if !was_dark { awake = ticks().wrapping_sub(100 * SEC); },
            Some(Input::Tap(x, y)) if sheet.is_some() => {
                sheet = Some(ticks());
                match look::sheet_hit(s.turn.tall(), x, y) {
                    Some(look::Sheet::Track(p)) => {
                        dragging = true;
                        bv = choose(auto_b, p, lux);
                        (level, target) = (p, p);
                        sens::brightness(p);
                        look::sheet(s, auto_b, p);
                    }
                    Some(look::Sheet::Auto) => { auto_b = !auto_b; bv = choose(auto_b, level, lux); target = level; look::sheet(s, auto_b, level); }
                    Some(look::Sheet::Inside) => {}
                    _ => close_sheet = true,
                }
            }
            Some(Input::Tap(x, y)) if !look::full() && look::on_bright(s.turn.tall(), x, y) => {
                sheet = Some(ticks());
                level = target;
                sens::brightness(level);
                look::sheet(s, auto_b, level);
            }
            // Camara: un toque la agranda y otro la vuelve a su lugar.
            Some(Input::Tap(..)) if look::full() => { look::set_full(false); redraw(s, &info, &cells, &shot, cam_note); }
            Some(Input::Tap(x, y)) if look::on_camera(s.turn.tall(), x, y) && cam.is_some() => { look::set_full(true); redraw(s, &info, &cells, &shot, cam_note); }
            Some(Input::Tap(x, y)) if look::exit(s.turn.tall(), x, y) => {
                // Instalado: un segundo toque confirma la salida a Android.
                if crate::PRUEBA || leave.is_some() { crate::TO_ANDROID.store(true, core::sync::atomic::Ordering::Relaxed); break false; }
                leave = Some(ticks());
                look::exit_button(s, true);
                look::leave_hint(s);
            }
            Some(Input::Tap(x, y)) if live => {
                if let Some(i) = look::hit(s.turn.tall(), x, y).filter(|i| matches!(cells[*i].val, Val::On | Val::Off)) {
                    let now = cells[i].want.unwrap_or(cells[i].val == Val::On);
                    if TILES[i].kind == Status {
                        // La bomba no se maneja desde aca: solo avisa.
                        (cells[i].note, cells[i].noted) = (Note::Auto, ticks());
                        draw_tile(s, i, &cells[i]);
                    } else if TILES[i].kind == Toggle || now || cells[i].note == Note::Ask { order = Some((i, !now)); }
                    else {
                        for j in 0..N { if cells[j].note == Note::Ask { cells[j].note = Note::None; draw_tile(s, j, &cells[j]); } }
                        (cells[i].note, cells[i].noted) = (Note::Ask, ticks());
                        draw_tile(s, i, &cells[i]);
                    }
                }
            }
            _ => {}
        }
        // Arrastre del deslizador mientras el dedo siga apoyado.
        if dragging {
            match pad.finger(s) {
                Some((x, _)) => {
                    let p = look::track_value(s.turn.tall(), x);
                    (awake, sheet) = (ticks(), Some(ticks()));
                    if p != level {
                        bv = choose(auto_b, p, lux);
                        (level, target) = (p, p);
                        sens::brightness(p);
                        look::sheet(s, auto_b, p);
                    }
                }
                None => dragging = false,
            }
        }
        if sheet.is_some_and(|t| !dragging && ticks().wrapping_sub(t) > 8 * SEC) { close_sheet = true; }
        if close_sheet && sheet.take().is_some() {
            dragging = false;
            look::camera(s, shot.as_ref().map(|i| (i.w, i.h, &i.px[..])), cam_note);
            store::set_bright(auto_b, bv);
            store::keep();
            log::dec(if auto_b { b"brillo automatico, preferencia" } else { b"brillo fijo" }, bv);
        }
        let limit = if pad.last == entered { crate::red::ALONE } else { idle };
        if crate::PRUEBA && pad.idle_secs() > limit { log::line(b"panel: sin uso, salgo"); break false; }

        if let Some((i, _)) = order { cells[i].note = Note::None; }

        if let Err(e) = net.keep(ssid) { log::hex(e.step, e.code); break false; }
        // Sin conexion no queda nada a medias: al volver, HA manda todos los estados.
        if net.state != State::Online || !live {
            for i in 0..N { if cells[i].want.take().is_some() { draw_tile(s, i, &cells[i]); } }
        }
        if net.state != State::Online { if live { live = false; ha.close(); } continue; }

        if !live {
            if (ticks().wrapping_sub(retry) as i32) < 0 { continue; }
            match ha.open(net, &ids) {
                Ok(true) => { live = true; fails = 0; log::line(b"HA en vivo"); }
                Ok(false) => break true,
                Err(e) => {
                    log::hex(e.step, e.code);
                    fails += 1;
                    retry = ticks().wrapping_add(SEC * fails.min(15));
                    if fails == 3 { for i in 0..N { cells[i].val = Val::Gone; cells[i].want = None; draw_tile(s, i, &cells[i]); } }
                }
            }
            continue;
        }

        if let Some((i, on)) = order {
            (cells[i].want, cells[i].sent) = (Some(on), ticks());
            log::text(b"orden ");
            log::text(TILES[i].name.as_bytes());
            log::line(if on { b" encender" } else { b" apagar" });
            draw_tile(s, i, &cells[i]);
            if let Err(e) = ha.switch(net, TILES[i].id, on) { log::hex(e.step, e.code); live = false; ha.close(); continue; }
        }

        match ha.poll(net) {
            Ok(None) => {}
            Ok(Some(m)) => {
                events += 1;
                for i in 0..N {
                    let Some(o) = ha::object(&m, TILES[i].id) else { continue };
                    let Some(st) = ha::field(o, "s") else { continue };
                    let c = &mut cells[i];
                    c.val = parse(&st);
                    if c.want == Some(c.val == Val::On) && c.val != Val::Gone {
                        c.want = None;
                        log::dec(b"  confirmado_ms", ticks().wrapping_sub(c.sent) / 33);
                    }
                    draw_tile(s, i, c);
                }
                if let Some(o) = ha::object(&m, WEATHER) {
                    if let Some(st) = ha::field(o, "s") { info.sky = st; }
                    let n = ha::number(o, "temperature");
                    if !n.is_empty() { info.temp = n; }
                    let n = ha::number(o, "humidity");
                    if !n.is_empty() { info.humidity = n; }
                }
                // Diagnostico de la camara: solo datos descriptivos, nunca claves de acceso.
                if let Some(st) = ha::object(&m, crate::cam::CAMERA).and_then(|o| ha::field(o, "s")) {
                    let ok = !matches!(st.as_str(), "unavailable" | "unknown");
                    if ok != cam_ok {
                        cam_ok = ok;
                        log::text(b"camara en HA: ");
                        log::line(st.as_bytes());
                        cam_note = if ok { "Conectando" } else { "Cámara sin conexión" };
                        if let Some(c) = cam.as_mut() { c.stop(); c.same = 0; }
                        if sheet.is_none() { look::camera(s, shot.as_ref().map(|i| (i.w, i.h, &i.px[..])), cam_note); }
                    }
                }
                if let Some(st) = ha::object(&m, RAIN).and_then(|o| ha::field(o, "s")) { info.rain = parse(&st); }
            }
            Err(e) => { log::hex(e.step, e.code); live = false; ha.close(); retry = ticks(); }
        }
        // Camara: solo con la pantalla encendida; mientras llega una imagen no se descansa.
        if let Some(c) = cam.as_mut() {
            if lit != Light::Full || !cam_ok || sheet.is_some() || leave.is_some() { c.stop(); pad.nap = if lit == Light::Full { 3 } else { 15 }; }
            else {
                let w = if look::full() { s.w } else { look::camera_at(s.turn.tall()).2 };
                if let Some(img) = c.step(net, ha, w) {
                    cam_note = if c.same >= 10 { "Imagen congelada" } else { "" };
                    look::camera(s, Some((img.w, img.h, &img.px[..])), cam_note);
                    shot = Some(img);
                } else if c.fails >= 3 && cam_note != "Sin imagen" {
                    cam_note = "Sin imagen";
                    look::camera(s, shot.as_ref().map(|i| (i.w, i.h, &i.px[..])), cam_note);
                }
                pad.nap = if c.busy() { 1 } else { 3 };
            }
        }
        for i in 0..N {
            let c = &mut cells[i];
            if c.want.is_some() && ticks().wrapping_sub(c.sent) > 10 * SEC {
                log::line(b"  SIN CONFIRMAR");
                c.want = None;
                (c.note, c.noted) = (Note::Failed, ticks());
                draw_tile(s, i, c);
            }
            if c.note != Note::None && ticks().wrapping_sub(c.noted) > 4 * SEC { c.note = Note::None; draw_tile(s, i, c); }
        }
    };
    pad.nap = 3;
    look::set_full(false);
    if let Some(c) = cam.as_mut() { c.stop(); log::dec(b"camara_cuadros", c.frames); }
    if lit != Light::Full && net.state == State::Online { net.rest(false); }
    ha.close();
    store::set_bright(auto_b, bv);
    store::keep();
    sens::backlight(true);
    sens::brightness(60);
    log::dec(b"avisos_de_ha", events);
    log::dec(b"movimientos", moves);
    again
}

/// Curva automatica (lectura del sensor -> %): de noche ~15 %, en interior ~60 %, a pleno sol 100 %.
fn base(l: u32) -> u32 { (12 + 3 * isqrt(l)).min(100) }
fn isqrt(n: u32) -> u32 { let mut r = 0; while (r + 1) * (r + 1) <= n { r += 1; } r }
/// Brillo buscado. En automatico `bv` es el gusto del usuario respecto de la curva (50 = igual).
fn aim(auto: bool, bv: u32, l: u32) -> u32 {
    if auto { (base(l) * bv / 50).clamp(look::LOW, 100) } else { bv.clamp(look::LOW, 100) }
}
/// Lo que se guarda cuando el usuario elige `p` con la luz `l`.
fn choose(auto: bool, p: u32, l: u32) -> u32 { if auto { (p * 50 / base(l)).clamp(10, 250) } else { p } }
