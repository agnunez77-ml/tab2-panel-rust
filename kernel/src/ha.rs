//! Home Assistant directo: inicio de sesion y lectura de estados.
use crate::io::ticks;
use crate::log;
use crate::net::Net;
use crate::tls::{Https, Socket};
use crate::wifi::{Error, Res};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub const NAME: &str = crate::casa::HA_NAME;
/// Direccion en la red local; si no responde se usa el nombre publico.
pub const IP: [u8; 4] = crate::casa::HA_IP;
const JSON: &str = "application/json";
const FORM: &str = "application/x-www-form-urlencoded";

/// Permiso de larga duracion, en memoria como la red (ver conf.rs).
const STORE: usize = 0xBF62_1000;
const MAX: usize = 1000;

fn sum(b: &[u8]) -> u32 { b.iter().fold(0x4841_3031, |s: u32, c| s.rotate_left(5) ^ *c as u32) }
fn load() -> Option<String> {
    let n = crate::io::rd(STORE) as usize;
    if n == 0 || n > MAX { return None; }
    let b: Vec<u8> = (0..n).map(|i| unsafe { ((STORE + 8 + i) as *const u8).read_volatile() }).collect();
    if sum(&b) != crate::io::rd(STORE + 4) { return None; }
    String::from_utf8(b).ok()
}
fn store(t: &str) {
    if t.len() > MAX { return; }
    for (i, c) in t.bytes().enumerate() { unsafe { ((STORE + 8 + i) as *mut u8).write_volatile(c) }; }
    crate::io::wr(STORE + 4, sum(t.as_bytes()));
    crate::io::wr(STORE, t.len() as u32);
}
pub fn stored() -> bool { load().is_some() }
pub fn forget() {
    for i in 0..MAX / 4 + 2 { crate::io::wr(STORE + i * 4, 0); }
}

/// Valor de texto de una clave JSON. Alcanza para las respuestas de ingreso.
pub fn field(j: &str, key: &str) -> Option<String> {
    let k = format!("\"{key}\"");
    let rest = j[j.find(&k)? + k.len()..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let mut out = String::new();
    let mut it = rest.chars();
    while let Some(c) = it.next() {
        match c { '"' => return Some(out), '\\' => out.push(it.next()?), c => out.push(c) }
    }
    None
}
fn quote(b: &[u8]) -> String {
    let mut s = String::new();
    for c in b { if *c == b'"' || *c == b'\\' { s.push('\\'); } s.push(*c as char); }
    s
}
fn encode(t: &str) -> String {
    let mut s = String::new();
    for c in t.bytes() {
        if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) { s.push(c as char) } else { s += &format!("%{c:02X}") }
    }
    s
}

pub struct Ha { web: Option<Https>, live: Option<Socket>, id: u32, pinged: u32, heard: u32, access: String, refresh: Option<String> }

/// Resultado del ingreso que conviene explicar en pantalla.
pub enum Login { Ok, Wrong, Extra }

fn fail<T>(step: &'static [u8], code: u32) -> Res<T> { Err(Error { step, code }) }

impl Ha {
    pub fn new() -> Res<Ha> { Ok(Ha { web: Some(Https::new(NAME, IP, 443)?), live: None, id: 0, pinged: 0, heard: 0, access: String::new(), refresh: load() }) }
    fn web(&mut self) -> Res<&mut Https> { self.web.as_mut().ok_or(Error { step: b"HA OCUPADO", code: 0 }) }
    pub fn has_session(&self) -> bool { self.refresh.is_some() }
    pub fn access(&self) -> &str { &self.access }

    /// Renueva el permiso corto usando otra conexion (la propia esta en vivo).
    pub fn renew_with(&mut self, net: &mut Net, web: Https) -> (Https, Res<bool>) {
        let keep = self.web.replace(web);
        let r = self.renew(net);
        let w = core::mem::replace(&mut self.web, keep).unwrap();
        (w, r)
    }

    fn post(&mut self, net: &mut Net, path: &str, kind: &str, body: &str) -> Res<(u32, String)> {
        let mut v = Vec::new();
        let head = format!("Content-Type: {kind}\r\n");
        let st = self.web()?.request(net, "POST", path, &head, body.as_bytes(), &mut |b| if v.len() < 16384 { v.extend_from_slice(b) })?;
        Ok((st, String::from_utf8(v).unwrap_or_default()))
    }

    pub fn login(&mut self, net: &mut Net, user: &[u8], pass: &[u8]) -> Res<Login> {
        let (st, r) = self.post(net, "/auth/login_flow", JSON,
            &format!("{{\"client_id\":\"https://{NAME}/\",\"handler\":[\"homeassistant\",null],\"redirect_uri\":\"https://{NAME}/\"}}"))?;
        let Some(flow) = field(&r, "flow_id") else { return fail(b"INGRESO 1", st) };
        let (st, r) = self.post(net, &format!("/auth/login_flow/{flow}"), JSON,
            &format!("{{\"client_id\":\"https://{NAME}/\",\"username\":\"{}\",\"password\":\"{}\"}}", quote(user), quote(pass)))?;
        match field(&r, "type").as_deref() {
            Some("create_entry") => {}
            Some("form") if r.contains("invalid_auth") => return Ok(Login::Wrong),
            Some("form") => return Ok(Login::Extra),
            _ => return fail(b"INGRESO 2", st),
        }
        let Some(code) = field(&r, "result") else { return fail(b"INGRESO 2", st) };
        let (st, r) = self.post(net, "/auth/token", FORM,
            &format!("grant_type=authorization_code&code={}&client_id={}", encode(&code), encode(&format!("https://{NAME}/"))))?;
        let (Some(a), Some(f)) = (field(&r, "access_token"), field(&r, "refresh_token")) else { return fail(b"INGRESO 3", st) };
        store(&f);
        (self.access, self.refresh) = (a, Some(f));
        log::line(b"ingreso a HA: OK");
        Ok(Login::Ok)
    }

    /// Renueva el permiso corto (dura 30 minutos). false: hay que ingresar de nuevo.
    fn renew(&mut self, net: &mut Net) -> Res<bool> {
        let Some(f) = &self.refresh else { return Ok(false) };
        let body = format!("grant_type=refresh_token&refresh_token={}&client_id={}", encode(f), encode(&format!("https://{NAME}/")));
        let (st, r) = self.post(net, "/auth/token", FORM, &body)?;
        if let Some(a) = field(&r, "access_token") { self.access = a; return Ok(true); }
        log::dec(b"renovar_codigo", st);
        if st == 400 || st == 401 || st == 403 { self.refresh = None; forget(); }
        Ok(false)
    }

    /// Pedido sin permiso: prueba el cifrado y el certificado.
    pub fn check(&mut self, net: &mut Net) -> Res<u32> {
        self.web()?.request(net, "GET", "/manifest.json", "", &[], &mut |_| {})
    }

    pub fn close(&mut self) { if let Some(s) = self.live.take() { self.web = Some(s.close()); } }

    /// Abre el canal en vivo y se suscribe a `ids`. false: hay que ingresar de nuevo.
    pub fn open(&mut self, net: &mut Net, ids: &[&str]) -> Res<bool> {
        self.close();
        if self.access.is_empty() && !self.renew(net)? { return Ok(self.refresh.is_some() && fail(b"PERMISO", 0)?); }
        let Some(web) = self.web.take() else { return fail(b"HA OCUPADO", 1) };
        match Socket::open(web, net, "/api/websocket") {
            Ok(s) => self.live = Some(s),
            Err((w, e)) => { self.web = Some(w); return Err(e); }
        }
        let r = self.enter(net, ids);
        if !matches!(r, Ok(true)) { self.close(); }
        r
    }

    fn enter(&mut self, net: &mut Net, ids: &[&str]) -> Res<bool> {
        let t = ticks();
        while ticks().wrapping_sub(t) < 8 * 32768 {
            let Some(m) = self.message(net)? else { crate::ui::pump(); continue };
            match field(&m, "type").as_deref() {
                Some("auth_required") => {
                    let a = format!("{{\"type\":\"auth\",\"access_token\":\"{}\"}}", self.access);
                    self.say(net, &a)?;
                }
                // El permiso corto vencio: se renueva en el proximo intento.
                Some("auth_invalid") => { self.access.clear(); return fail(b"PERMISO", 1); }
                Some("auth_ok") => {
                    if option_env!("TAB2_TABLERO").is_some() { self.id = 0; self.dashboards(net)?; }
                    let list: Vec<String> = ids.iter().map(|i| format!("\"{i}\"")).collect();
                    self.id += 1;
                    self.say(net, &format!("{{\"id\":{},\"type\":\"subscribe_entities\",\"entity_ids\":[{}]}}", self.id, list.join(",")))?;
                    (self.pinged, self.heard) = (ticks(), ticks());
                    return Ok(true);
                }
                _ => {}
            }
        }
        fail(b"HA NO CONTESTA", 0)
    }

    /// Pregunta y espera la respuesta a esa pregunta. `body` sin llaves ni id.
    fn ask(&mut self, net: &mut Net, body: &str) -> Res<String> {
        self.id += 1;
        let m = format!("{{\"id\":{},{body}}}", self.id);
        self.say(net, &m)?;
        let head = format!("{{\"id\":{},", self.id);
        let t = ticks();
        while ticks().wrapping_sub(t) < 15 * 32768 {
            if let Some(m) = self.message(net)? { if m.starts_with(&head) { return Ok(m); } }
        }
        fail(b"HA NO CONTESTA", 1)
    }

    /// Anota que tableros hay y con que estan hechos, para decidir que traer.
    fn dashboards(&mut self, net: &mut Net) -> Res<()> {
        let list = self.ask(net, "\"type\":\"lovelace/dashboards/list\"")?;
        let mut paths = alloc::vec![String::new()];
        paths.extend(values(&list, "url_path"));
        for p in paths {
            let url = if p.is_empty() { String::from("null") } else { format!("\"{p}\"") };
            let r = self.ask(net, &format!("\"type\":\"lovelace/config\",\"url_path\":{url},\"force\":false"))?;
            log::text(b"tablero ");
            log::dec(if p.is_empty() { b"(principal)" } else { p.as_bytes() }, r.len() as u32);
            if r.contains("\"success\":false") { log::text(b"  error "); log::line(field(&r, "code").unwrap_or_default().as_bytes()); continue; }
            for (key, name) in [("type", &b"  tarjeta "[..]), ("title", b"  titulo "), ("entity", b"  entidad ")] {
                let mut n: alloc::collections::BTreeMap<String, u32> = Default::default();
                for v in values(&r, key) { *n.entry(v).or_default() += 1; }
                for (v, c) in n.iter().take(90) { log::text(name); log::dec(v.as_bytes(), *c); }
            }
        }
        Ok(())
    }

    fn say(&mut self, net: &mut Net, t: &str) -> Res<()> {
        match self.live.as_mut() { Some(s) => s.send(net, 1, t.as_bytes()), None => fail(b"HA CERRADO", 0) }
    }
    fn message(&mut self, net: &mut Net) -> Res<Option<String>> {
        let Some(s) = self.live.as_mut() else { return fail(b"HA CERRADO", 1) };
        Ok(s.poll(net)?.and_then(|m| String::from_utf8(m).ok()))
    }

    /// Aviso de cambios, si llego alguno. Detecta si el canal quedo muerto.
    pub fn poll(&mut self, net: &mut Net) -> Res<Option<String>> {
        let now = ticks();
        if now.wrapping_sub(self.heard) > 35 * 32768 { return fail(b"HA MUDO", 0); }
        if now.wrapping_sub(self.pinged) > 15 * 32768 {
            self.pinged = now;
            self.id += 1;
            let p = format!("{{\"id\":{},\"type\":\"ping\"}}", self.id);
            self.say(net, &p)?;
        }
        let Some(m) = self.message(net)? else { return Ok(None) };
        self.heard = now;
        if m.contains("\"success\":false") {
            log::text(b"HA rechazo: ");
            log::line(field(&m, "message").unwrap_or_default().as_bytes());
        }
        Ok(m.contains("\"event\"").then_some(m))
    }

    /// Enciende o apaga. La confirmacion llega como cambio de estado.
    pub fn switch(&mut self, net: &mut Net, id: &str, on: bool) -> Res<()> {
        self.id += 1;
        let m = format!("{{\"id\":{},\"type\":\"call_service\",\"domain\":\"{}\",\"service\":\"turn_{}\",\"target\":{{\"entity_id\":\"{id}\"}}}}",
            self.id, id.split('.').next().unwrap_or(""), if on { "on" } else { "off" });
        self.say(net, &m)
    }
}

/// Todos los textos que aparecen con esa clave.
fn values(j: &str, key: &str) -> Vec<String> {
    let k = format!("\"{key}\":\"");
    j.match_indices(&k).filter_map(|(i, _)| field(&j[i..], key)).collect()
}

/// Objeto JSON asociado a una clave, con sus llaves.
pub fn object<'a>(j: &'a str, key: &str) -> Option<&'a str> {
    let k = format!("\"{key}\":{{");
    let from = j.find(&k)? + k.len() - 1;
    let (mut depth, mut text, mut esc) = (0, false, false);
    for (i, c) in j[from..].bytes().enumerate() {
        if text { if esc { esc = false } else if c == b'\\' { esc = true } else if c == b'"' { text = false } continue; }
        match c {
            b'"' => text = true,
            b'{' => depth += 1,
            b'}' => { depth -= 1; if depth == 0 { return Some(&j[from..from + i + 1]); } }
            _ => {}
        }
    }
    None
}
/// Valor numerico de una clave, tal como viene.
pub fn number(j: &str, key: &str) -> String {
    let k = format!("\"{key}\":");
    j.find(&k).map(|i| j[i + k.len()..].trim_start().chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect()).unwrap_or_default()
}
