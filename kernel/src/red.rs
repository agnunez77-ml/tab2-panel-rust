//! Pantallas de red: elegir, escribir la clave, conectar y hablar con HA.
use crate::conf::Conf;
use crate::draw::{Screen, H, W};
use crate::io::ticks;
use crate::net::{Net, State};
use crate::ui::{self, Input, Pad, BG, GREEN, GREY, RED, WHITE, YELLOW};
use crate::wifi::{self, Error, Wifi};
use crate::wpa::{self, Entropy};
use crate::ha::{self, Ha, Login};
use crate::draw::Turn;
use crate::{hw, log, reloj, rng};

/// Sin toques, vuelve a Android: mientras se desarrolla no debe quedar colgada.
const IDLE: u32 = 900;
/// Si nadie toco nada: corto en las pruebas automaticas.
pub const ALONE: u32 = if option_env!("TAB2_LARGO").is_some() { 900 } else { 45 };

struct Steps { y: i32 }
impl Steps {
    fn done(&mut self, s: &mut Screen, name: &[u8], r: Result<(), Error>) -> bool {
        log::text(name);
        match r {
            Ok(()) => { log::line(b": OK"); ui::say(s, 32, self.y, 3, name, GREEN); }
            Err(e) => {
                log::text(b": FALLO en ");
                log::hex(e.step, e.code);
                ui::say(s, 32, self.y, 3, name, RED);
                ui::say(s, 440, self.y, 3, e.step, 0xfecdca);
                ui::say(s, 800, self.y, 3, alloc::format!("{:08X}", e.code), WHITE);
            }
        }
        self.y += 36;
        s.flush();
        r.is_ok()
    }
}

#[derive(Clone, Copy)]
struct Found { name: [u8; 32], len: usize, rssi: i32 }

/// Busca redes y deja elegir una. None para salir.
fn choose(s: &mut Screen, pad: &mut Pad, w: &mut Wifi, rnd: &mut Entropy) -> Option<([u8; 32], usize)> {
    loop {
        s.rect(0, 0, W, H, BG);
        ui::say(s, 28, 26, 5, "Elegí tu red WiFi", WHITE);
        ui::say(s, 28, 100, 3, "Buscando...", GREY);
        s.flush();
        let mut list = [Found { name: [0; 32], len: 0, rssi: -200 }; 8];
        let mut n = 0;
        let r = w.scan(|name, rssi, _, _| {
            rnd.add(ticks() ^ (rssi as u32) << 24);
            if name.is_empty() { return; }
            if let Some(f) = list[..n].iter_mut().find(|f| &f.name[..f.len] == name) { f.rssi = f.rssi.max(rssi); return; }
            if n == list.len() { return; }
            list[n].name[..name.len()].copy_from_slice(name);
            (list[n].len, list[n].rssi) = (name.len(), rssi);
            n += 1;
        });
        log::dec(b"redes", n as u32);
        if let Err(e) = r { log::hex(e.step, e.code); }
        list[..n].sort_unstable_by_key(|f| -f.rssi);
        s.rect(0, 90, W, H - 90, BG);
        ui::button(s, W - 400, 12, 180, 60, "Buscar", ui::SOFT);
        ui::button(s, W - 200, 12, 180, 60, "Salir", 0x8a3a34);
        for (i, f) in list[..n].iter().enumerate() {
            let y = 96 + i as i32 * 62;
            s.card(16, y, W - 32, 56, 16, ui::KEY);
            ui::say(s, 40, y + 14, 4, &f.name[..f.len], WHITE);
            let bars = ((f.rssi + 95) / 10).clamp(1, 5);
            for b in 0..5 { s.rect(W - 110 + b * 14, y + 40 - b * 6, 10, 6 + b * 6, if b < bars { GREEN } else { ui::SOFT }); }
        }
        pad.last = ticks();
        loop {
            if pad.idle_secs() > IDLE { return None; }
            match pad.poll(s) {
                Some(Input::Power) => return None,
                Some(Input::Tap(x, y)) if y < 84 => { if x > W - 210 { return None; } if x > W - 410 { break; } }
                Some(Input::Tap(_, y)) => {
                    let i = ((y - 96).max(0) / 62) as usize;
                    if i < n { return Some((list[i].name, list[i].len)); }
                }
                None => {}
            }
        }
    }
}

pub fn run(s: &mut Screen) {
    s.rotate(Turn::Wide);
    s.rect(0, 0, W, H, BG);
    ui::say(s, 32, 26, 5, "Iniciando", WHITE);
    s.flush();
    let mut st = Steps { y: 100 };
    let t = ticks();
    let r = wpa::selftest().map_err(|code| Error { step: b"CONTROL", code });
    log::dec(b"cifrado_control_ms", ticks().wrapping_sub(t) / 33);
    if !st.done(s, b"CIFRADO", r) { hw::ms(8000); return; }
    let w = wifi::device();
    let r = w.probe().and_then(|_| w.boot()).and_then(|_| w.up());
    if r.is_err() { if let Err(e) = w.diagnose() { log::hex(b"diagnostico", e); } }
    if !st.done(s, b"RADIO", r) { hw::ms(8000); return; }
    let mut pad = Pad::new();
    let mut rnd = Entropy::new();
    rng::gather();
    for _ in 0..8 { rnd.add(rng::cycles()); }
    let r = reloj::sync().map(|u| log::dec(b"hora_unix", u as u32)).map_err(|code| Error { step: b"RELOJ", code });
    if !st.done(s, b"HORA", r) { hw::ms(8000); return; }

    let saved = Conf::load();
    log::dec(b"red_guardada", saved.is_some() as u32);
    let c = match saved {
        Some(c) => c,
        None => {
            let mut c = Conf::new();
            loop {
                let Some((name, n)) = choose(s, &mut pad, w, &mut rnd) else { return };
                (c.ssid, c.lens[0]) = (name, n as u8);
                let Some(p) = ui::edit(s, &mut pad, b"Clave de la red (8 a 63)", &mut c.pass[..63], c.lens[1] as usize) else { continue };
                c.lens[1] = p as u8;
                if p < 8 { continue; }
                break;
            }
            c
        }
    };
    rnd.add(rng::cycles());
    connect(s, &mut pad, w, c, rnd);
}

fn status(s: &mut Screen, y: i32, name: &[u8], value: &[u8], c: u32) {
    s.rect(0, y, W, 40, BG);
    ui::say(s, 32, y + 6, 3, name, GREY);
    ui::say(s, 200, y + 6, 3, value, c);
    s.flush();
}

fn title(s: &mut Screen, c: &Conf) {
    s.rect(0, 0, W, H, BG);
    ui::say(s, 32, 24, 5, "Conexión", WHITE);
    ui::button(s, W - 620, 12, 200, 60, "Otra red", ui::SOFT);
    ui::button(s, W - 410, 12, 200, 60, "Usuario", ui::SOFT);
    ui::button(s, W - 200, 12, 180, 60, "Salir", 0x8a3a34);
    status(s, 100, b"Red", c.ssid(), WHITE);
}

/// Pide usuario y clave de HA. La clave se usa una vez y se borra.
fn sign_in(s: &mut Screen, pad: &mut Pad, net: &mut Net, ha: &mut Ha) -> Result<bool, Error> {
    let (mut u, mut p) = ([0u8; 64], [0u8; 64]);
    let mut n = 0;
    'user: loop {
        let Some(m) = ui::edit(s, pad, b"Usuario de Home Assistant", &mut u, n) else { return Ok(false) };
        n = m;
        // Con la clave mal se repite solo la clave; VOLVER permite corregir el usuario.
        loop {
            let Some(k) = ui::edit(s, pad, b"Clave de ese usuario", &mut p, 0) else { continue 'user };
            s.rect(0, 0, W, H, BG);
            ui::say(s, 32, 280, 5, "Ingresando...", WHITE);
            s.flush();
            let r = ha.login(net, &u[..n], &p[..k]);
            for b in p.iter_mut() { unsafe { (b as *mut u8).write_volatile(0) } }
            let (why, hint): (&[u8], &[u8]) = match r? {
                Login::Ok => return Ok(true),
                Login::Wrong => (b"Clave o usuario incorrectos", "Tocá la pantalla y probá de nuevo".as_bytes()),
                Login::Extra => (b"Ese usuario pide segundo paso", b"Usa uno sin verificacion extra"),
            };
            log::line(why);
            s.rect(0, 0, W, H, 0x5a2b2b);
            ui::say(s, 32, 220, 6, why, WHITE);
            ui::say(s, 32, 310, 4, hint, 0xfecdca);
            pad.last = ticks();
            while pad.idle_secs() < 30 && pad.poll(s).is_none() {}
        }
    }
}

fn connect(s: &mut Screen, pad: &mut Pad, w: &'static mut Wifi, c: Conf, rnd: Entropy) {
    let t = ticks();
    let pmk = wpa::pmk(c.pass(), c.ssid());
    log::dec(b"clave_ms", ticks().wrapping_sub(t) / 33);
    let mut net = Net::new(w, wifi::MAC, pmk, rnd);
    let mut ha = match Ha::new() { Ok(h) => h, Err(e) => { log::hex(e.step, e.code); return; } };
    log::dec(b"sesion_guardada", ha.has_session() as u32);
    let mut shown = None;
    let (mut next, mut secure) = (ticks(), false);
    let begin = ticks();
    pad.last = ticks();
    let mut asked = false;
    title(s, &c);
    loop {
        match pad.poll(s) {
            Some(Input::Power) => break,
            Some(Input::Tap(x, y)) if y < 84 => {
                if x > W - 205 { break; }
                if x > W - 415 { ha::forget(); log::line(b"sesion olvidada"); break; }
                if x > W - 625 { crate::io::wr(0xBF62_0000, 0); log::line(b"red olvidada"); break; }
            }
            _ => {}
        }
        // Sin nadie tocando, 90 s alcanzan para probar y volver a Android.
        if pad.idle_secs() > IDLE || (!asked && pad.last.wrapping_sub(begin) < 3277 && pad.idle_secs() > 90.max(ALONE)) { break; }

        if let Err(e) = net.keep(c.ssid()) {
            log::text(b"error de red ");
            log::hex(e.step, e.code);
            status(s, 150, b"Estado", e.step, RED);
            hw::ms(3000);
            break;
        }
        if shown != Some(net.state) {
            shown = Some(net.state);
            let (t, col): (&[u8], u32) = match net.state {
                State::Joining => (b"asociando", YELLOW),
                State::Handshake => (b"verificando clave", YELLOW),
                State::Address => (b"clave correcta, pidiendo IP", YELLOW),
                State::Online => (b"EN LINEA", GREEN),
                State::Lost => (b"sin conexion, reintento (revisa la clave)", RED),
            };
            log::line(t);
            status(s, 150, b"Estado", t, col);
            if net.state == State::Online {
                log::dec(b"en_linea_ms", ticks().wrapping_sub(begin) / 33);
                c.save();
                crate::store::keep();
            }
        }
        if net.state != State::Online || (ticks().wrapping_sub(next) as i32) < 0 { continue; }
        next = ticks().wrapping_add(5 * 32768);
        let t = ticks();
        if !secure {
            status(s, 200, b"Cifrado", b"negociando...", YELLOW);
            match ha.check(&mut net) {
                Ok(st) => {
                    secure = st == 200;
                    let ms = ticks().wrapping_sub(t) / 33;
                    log::dec(b"https_codigo", st);
                    log::dec(b"https_ms", ms);
                    status(s, 200, b"Cifrado", b"TLS 1.3, certificado valido", GREEN);
                    ui::say(s, 800, 206, 3, alloc::format!("{ms} ms"), GREY);
                    next = ticks();
                }
                Err(e) => {
                    log::hex(e.step, e.code);
                    status(s, 200, b"Cifrado", e.step, RED);
                    ui::say(s, 400, 206, 3, alloc::format!("{}", e.code), RED);
                }
            }
            continue;
        }
        if !ha.has_session() {
            asked = true;
            let r = sign_in(s, pad, &mut net, &mut ha);
            crate::store::keep();
            title(s, &c);
            shown = None;
            match r {
                Ok(true) => next = ticks(),
                Ok(false) => break,
                Err(e) => { log::hex(e.step, e.code); status(s, 250, b"Ingreso", e.step, RED); }
            }
            continue;
        }
        let again = crate::panel::run(s, pad, &mut net, &mut ha, c.ssid(), IDLE);
        s.rotate(Turn::Wide);
        if !again { break; }
        title(s, &c);
        shown = None;
    }
    crate::store::keep();
    net.leave();
}
