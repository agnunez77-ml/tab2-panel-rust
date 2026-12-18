//! HTTPS: TLS 1.3 con rustls y certificado verificado contra Let's Encrypt.
use crate::net::Net;
use crate::wifi::{Error, Res};
use crate::{log, reloj};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::time::Duration;
use rustls::client::{Resumption, UnbufferedClientConnection};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::time_provider::TimeProvider;
use rustls::unbuffered::{ConnectionState, UnbufferedStatus};
use rustls::{ClientConfig, RootCertStore};

static ROOTS: [&[u8]; 2] = [
    include_bytes!("../firmware/isrg-root-x2.der"),
    include_bytes!("../firmware/isrg-root-x1.der"),
];

#[derive(Debug)]
struct Clock;
impl TimeProvider for Clock {
    fn current_time(&self) -> Option<UnixTime> {
        match reloj::unix() { 0 => None, s => Some(UnixTime::since_unix_epoch(Duration::from_secs(s))) }
    }
}

fn err<T>(code: u32) -> Res<T> { Err(Error { step: b"HTTPS", code }) }
/// Deja el motivo en el registro: nunca incluye contenido de la conexion.
fn tls_err<T>(e: rustls::Error) -> Res<T> {
    let t = alloc::format!("{:?}", e);
    log::text(b"tls: ");
    log::line(&t.as_bytes()[..t.len().min(160)]);
    err(10)
}

pub struct Https {
    config: Arc<ClientConfig>,
    name: &'static str,
    ip: [u8; 4],
    port: u16,
    slot: usize,
    public: bool,
    conn: Option<UnbufferedClientConnection>,
    inb: Vec<u8>,
    used: usize,
    out: Vec<u8>,
}

impl Https {
    pub fn new(name: &'static str, ip: [u8; 4], port: u16) -> Res<Https> {
        let mut roots = RootCertStore::empty();
        for r in ROOTS { if let Err(e) = roots.add(CertificateDer::from(r)) { return tls_err(e); } }
        let mut prov = rustls_rustcrypto::provider();
        // Sin instrucciones AES, ChaCha20 es lo mas rapido en este procesador.
        prov.cipher_suites.retain(|c| c.suite() == rustls::CipherSuite::TLS13_CHACHA20_POLY1305_SHA256);
        let b = match ClientConfig::builder_with_details(Arc::new(prov), Arc::new(Clock))
            .with_protocol_versions(&[&rustls::version::TLS13]) { Ok(b) => b, Err(e) => return tls_err(e) };
        let mut config = b.with_root_certificates(roots).with_no_client_auth();
        config.resumption = Resumption::disabled();
        Ok(Https { config: Arc::new(config), name, ip, port, slot: 0, public: false, conn: None, inb: vec![0; 20000], used: 0, out: vec![0; 20000] })
    }

    /// Usa el canal TCP `slot` (0 para HA en vivo, 1 para la camara).
    pub fn on(mut self, slot: usize) -> Https { self.slot = slot; self }
    pub fn drop_conn(&mut self) { self.conn = None; }

    /// Avanza la conexion: descifra lo recibido hacia `sink` y, si puede,
    /// cifra y envia `*send`. Devuelve true si el servidor cerro.
    fn pump(&mut self, net: &mut Net, send: &mut &[u8], sink: &mut dyn FnMut(&[u8])) -> Res<bool> {
        net.cur = self.slot;
        let Some(conn) = self.conn.as_mut() else { return err(11) };
        let mut n = 0; // bytes cifrados pendientes de envio
        loop {
            let t0 = crate::io::ticks();
            let UnbufferedStatus { mut discard, state, .. } = conn.process_tls_records(&mut self.inb[..self.used]);
            crate::log::stat::add(&crate::log::stat::TLS_TICKS, crate::io::ticks().wrapping_sub(t0));
            let mut wait = false;
            let mut closed = false;
            match state {
                Err(e) => return tls_err(e),
                Ok(ConnectionState::ReadTraffic(mut t)) => while let Some(r) = t.next_record() {
                    match r { Ok(r) => { discard += r.discard; sink(r.payload); } Err(e) => return tls_err(e) }
                },
                Ok(ConnectionState::EncodeTlsData(mut t)) => match t.encode(&mut self.out[n..]) {
                    Ok(k) => n += k,
                    Err(_) => return err(12),
                },
                Ok(ConnectionState::TransmitTlsData(t)) => { net.tcp_send(&self.out[..n])?; n = 0; t.done(); }
                Ok(ConnectionState::BlockedHandshake) => wait = true,
                Ok(ConnectionState::WriteTraffic(mut t)) => {
                    if send.is_empty() { wait = true; }
                    else {
                        let part = send.len().min(8000);
                        match t.encrypt(&send[..part], &mut self.out) {
                            Ok(k) => net.tcp_send(&self.out[..k])?,
                            Err(_) => return err(13),
                        }
                        *send = &send[part..];
                    }
                }
                Ok(ConnectionState::PeerClosed | ConnectionState::Closed) => closed = true,
                Ok(_) => return err(14),
            }
            if discard > 0 {
                self.inb.copy_within(discard..self.used, 0);
                self.used -= discard;
            }
            if closed { return Ok(true); }
            if wait { return Ok(false); }
        }
    }

    /// Pedido HTTP/1.1. `head` son lineas extra terminadas en CRLF. El cuerpo
    /// de la respuesta va a `sink` por partes. Devuelve el codigo HTTP.
    pub fn request(&mut self, net: &mut Net, method: &str, path: &str, head: &str, body: &[u8], sink: &mut dyn FnMut(&[u8])) -> Res<u32> {
        let reused = self.conn.is_some();
        let mut any = false;
        let mut r = self.once(net, method, path, head, body, &mut |b| { any = true; sink(b) });
        // El servidor pudo cerrar la conexion guardada: se prueba una nueva.
        if r.is_err() && reused && !any && (method == "GET" || path.starts_with("/api/services/")) {
            self.conn = None;
            r = self.once(net, method, path, head, body, sink);
        }
        if r.is_err() { self.conn = None; }
        r
    }

    fn connect(&mut self, net: &mut Net) -> Res<()> {
            net.cur = self.slot;
            net.tcp_abort();
            self.used = 0;
            // Primero la red local. Si no llega, el nombre publico: en los dos casos
            // el certificado debe ser el de HA.
            let t = crate::io::ticks();
            if net.tcp_open(self.ip, self.port).is_err() {
                let ip = net.resolve(self.name)?;
                net.tcp_open(ip, self.port)?;
                if !self.public { self.public = true; log::line(b"HA por nombre publico"); }
            } else if self.public { self.public = false; log::line(b"HA por red local"); }
            log::dec(b"tcp_ms", crate::io::ticks().wrapping_sub(t) / 33);
            let name = ServerName::try_from(self.name).map_err(|_| Error { step: b"HTTPS", code: 15 })?;
            self.conn = Some(match UnbufferedClientConnection::new(self.config.clone(), name) { Ok(c) => c, Err(e) => return tls_err(e) });
            Ok(())
    }

    fn once(&mut self, net: &mut Net, method: &str, path: &str, head: &str, body: &[u8], sink: &mut dyn FnMut(&[u8])) -> Res<u32> {
        let mut req = alloc::format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nAccept-Encoding: identity\r\nContent-Length: {}\r\n{head}\r\n",
            self.name, body.len()).into_bytes();
        req.extend_from_slice(body);
        if self.conn.is_none() { self.connect(net)?; }
        let mut send = &req[..];
        let mut p = Parser::new();
        loop {
            net.cur = self.slot;
            let closed = self.pump(net, &mut send, &mut |b| p.feed(b, sink))?;
            if p.bad { return err(16); }
            if p.done {
                if p.close || closed { self.conn = None; }
                return Ok(p.status);
            }
            if closed { self.conn = None; return if p.until_close { Ok(p.status) } else { err(17) }; }
            if self.used == self.inb.len() { return err(18); }
            let k = net.tcp_recv(&mut self.inb[self.used..])?;
            if k == 0 { self.conn = None; return if p.until_close { Ok(p.status) } else { err(19) }; }
            self.used += k;
        }
    }
}

/// WebSocket: un canal siempre abierto por el que HA avisa los cambios.
pub struct Socket { web: Https, q: Vec<u8>, msg: Vec<u8> }

impl Socket {
    pub fn open(mut web: Https, net: &mut Net, path: &str) -> Result<Socket, (Https, Error)> {
        let mut q = Vec::new();
        match web.upgrade(net, path, &mut q) {
            Ok(()) => Ok(Socket { web, q, msg: Vec::new() }),
            Err(e) => { web.conn = None; Err((web, e)) }
        }
    }
    pub fn close(mut self) -> Https { self.web.conn = None; self.web }

    pub fn send(&mut self, net: &mut Net, op: u8, data: &[u8]) -> Res<()> {
        let mut f = vec![0x80 | op];
        if data.len() < 126 { f.push(0x80 | data.len() as u8); }
        else { f.push(0x80 | 126); f.extend_from_slice(&(data.len() as u16).to_be_bytes()); }
        let mut mask = [0u8; 4];
        crate::rng::fill(&mut mask);
        f.extend_from_slice(&mask);
        f.extend(data.iter().enumerate().map(|(i, b)| b ^ mask[i & 3]));
        let mut send = &f[..];
        let Socket { web, q, .. } = self;
        if web.pump(net, &mut send, &mut |b| q.extend_from_slice(b))? { return err(20); }
        if send.is_empty() { Ok(()) } else { err(21) }
    }

    /// Un mensaje completo, si hay. No espera.
    pub fn poll(&mut self, net: &mut Net) -> Res<Option<Vec<u8>>> {
        loop {
            if let Some((op, fin, from, to)) = self.frame()? {
                let data: Vec<u8> = self.q[from..to].to_vec();
                self.q.drain(..to);
                match op {
                    0 | 1 | 2 => {
                        self.msg.extend_from_slice(&data);
                        if self.msg.len() > 1 << 20 { return err(22); }
                        if fin { return Ok(Some(core::mem::take(&mut self.msg))); }
                    }
                    8 => return err(23),
                    9 => self.send(net, 10, &data)?,
                    _ => {}
                }
                continue;
            }
            let Socket { web, q, .. } = self;
            net.cur = web.slot;
            if web.used == web.inb.len() { return err(18); }
            match net.tcp_try(&mut web.inb[web.used..])? {
                None => return Ok(None),
                Some(0) => return err(19),
                Some(k) => web.used += k,
            }
            if web.pump(net, &mut &[][..], &mut |b| q.extend_from_slice(b))? { return err(20); }
        }
    }

    /// Encuentra una trama completa al comienzo de `q`.
    fn frame(&self) -> Res<Option<(u8, bool, usize, usize)>> {
        let q = &self.q;
        if q.len() < 2 { return Ok(None); }
        if q[1] & 0x80 != 0 { return err(24); }
        let (n, from) = match q[1] & 0x7F {
            126 => { if q.len() < 4 { return Ok(None); } (u16::from_be_bytes([q[2], q[3]]) as usize, 4) }
            127 => {
                if q.len() < 10 { return Ok(None); }
                if q[2..6] != [0; 4] { return err(22); }
                (u32::from_be_bytes([q[6], q[7], q[8], q[9]]) as usize, 10)
            }
            n => (n as usize, 2),
        };
        if n > 1 << 20 { return err(22); }
        if q.len() < from + n { return Ok(None); }
        Ok(Some((q[0] & 15, q[0] & 0x80 != 0, from, from + n)))
    }
}

impl Https {
    fn upgrade(&mut self, net: &mut Net, path: &str, q: &mut Vec<u8>) -> Res<()> {
        self.conn = None;
        self.connect(net)?;
        // La clave fija no es un secreto: el protocolo solo pide que exista.
        let req = alloc::format!("GET {path} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n", self.name);
        let mut send = req.as_bytes();
        loop {
            if self.pump(net, &mut send, &mut |b| q.extend_from_slice(b))? { return err(20); }
            if let Some(i) = q.windows(4).position(|w| w == b"\r\n\r\n") {
                let ok = q.starts_with(b"HTTP/1.1 101");
                q.drain(..i + 4);
                return if ok { Ok(()) } else { err(25) };
            }
            if q.len() > 8192 { return err(16); }
            net.cur = self.slot;
            let k = net.tcp_recv(&mut self.inb[self.used..])?;
            if k == 0 { return err(19); }
            self.used += k;
        }
    }
}

/// Pedido en curso, para avanzarlo sin esperar.
pub struct Fetch { p: Parser, req: Vec<u8>, sent: usize }

impl Https {
    pub fn begin(&mut self, net: &mut Net, method: &str, path: &str, head: &str) -> Res<Fetch> {
        let req = alloc::format!("{method} {path} HTTP/1.1\r\nHost: {}\r\nAccept-Encoding: identity\r\nContent-Length: 0\r\n{head}\r\n", self.name).into_bytes();
        if self.conn.is_none() { self.connect(net)?; }
        Ok(Fetch { p: Parser::new(), req, sent: 0 })
    }

    /// Procesa lo que haya llegado. Devuelve el codigo HTTP al terminar.
    pub fn advance(&mut self, net: &mut Net, f: &mut Fetch, sink: &mut dyn FnMut(&[u8])) -> Res<Option<u32>> {
        loop {
            let mut send = &f.req[f.sent..];
            let before = send.len();
            let p = &mut f.p;
            let closed = self.pump(net, &mut send, &mut |b| p.feed(b, sink))?;
            f.sent += before - send.len();
            if f.p.bad { self.conn = None; return err(16); }
            if f.p.done {
                if f.p.close || closed { self.conn = None; }
                return Ok(Some(f.p.status));
            }
            if closed { self.conn = None; return if f.p.until_close { Ok(Some(f.p.status)) } else { err(17) }; }
            if self.used == self.inb.len() { return err(18); }
            net.cur = self.slot;
            match net.tcp_try(&mut self.inb[self.used..])? {
                None => return Ok(None),
                Some(0) => { self.conn = None; return if f.p.until_close { Ok(Some(f.p.status)) } else { err(19) }; }
                Some(k) => self.used += k,
            }
        }
    }
}

/// Interpreta encabezados y cuerpo (largo fijo, por partes o hasta el cierre).
struct Parser {
    head: Vec<u8>, body: bool, status: u32, left: usize, chunked: bool, phase: u8,
    close: bool, until_close: bool, done: bool, bad: bool,
}
impl Parser {
    fn new() -> Parser {
        Parser { head: Vec::new(), body: false, status: 0, left: 0, chunked: false, phase: 0,
            close: false, until_close: false, done: false, bad: false }
    }
    fn feed(&mut self, mut b: &[u8], sink: &mut dyn FnMut(&[u8])) {
        while !b.is_empty() && !self.done && !self.bad {
            if !self.body {
                self.head.push(b[0]);
                b = &b[1..];
                if self.head.len() > 8192 { self.bad = true; }
                if self.head.ends_with(b"\r\n\r\n") { self.headers(); }
                continue;
            }
            if !self.chunked {
                let n = if self.until_close { b.len() } else { b.len().min(self.left) };
                sink(&b[..n]);
                b = &b[n..];
                if !self.until_close { self.left -= n; self.done = self.left == 0; }
                continue;
            }
            if self.phase == 1 { // contenido de la parte
                let n = b.len().min(self.left);
                sink(&b[..n]);
                b = &b[n..];
                self.left -= n;
                if self.left == 0 { self.phase = 2; }
                continue;
            }
            let c = b[0];
            b = &b[1..];
            match self.phase {
                0 | 5 if c == b'\n' => self.phase = if self.left == 0 { 4 } else { 1 },
                0 if c == b';' => self.phase = 5,
                0 if c != b'\r' => match (c as char).to_digit(16) {
                    Some(d) if self.left < 1 << 24 => self.left = self.left * 16 + d as usize,
                    _ => self.bad = true,
                },
                2 if c == b'\n' => self.phase = 0,
                4 if c == b'\n' => self.done = true,
                _ => {}
            }
        }
    }
    fn headers(&mut self) {
        self.body = true;
        let t = core::str::from_utf8(&self.head).unwrap_or("");
        self.status = t.get(9..12).and_then(|s| s.parse().ok()).unwrap_or(0);
        if self.status == 0 { self.bad = true; return; }
        let mut len = None;
        for l in t.split("\r\n").skip(1) {
            let Some((k, v)) = l.split_once(':') else { continue };
            let v = v.trim();
            if k.eq_ignore_ascii_case("content-length") { len = v.parse::<usize>().ok(); }
            if k.eq_ignore_ascii_case("transfer-encoding") { self.chunked = v.eq_ignore_ascii_case("chunked"); }
            if k.eq_ignore_ascii_case("connection") { self.close = v.eq_ignore_ascii_case("close"); }
        }
        if self.status == 204 || self.status == 304 { self.done = true; return; }
        if self.chunked { return; }
        match len { Some(0) => self.done = true, Some(n) => self.left = n, None => self.until_close = true }
    }
}
