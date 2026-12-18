//! Conexion completa: asociacion, WPA2, DHCP y pedidos HTTP (smoltcp).
use crate::io::ticks;
use crate::wifi::{be16, be32, Error, Frame, Res, Wifi};
use crate::wpa::{Entropy, Step, Wpa, RSN_IE};
use crate::log;
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet, SocketStorage};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{dhcpv4, dns, tcp};
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{DnsQueryType, EthernetAddress, IpAddress, IpCidr, Ipv4Address, Ipv4Cidr};

const MTU: usize = 1514;

struct Phy { w: &'static mut Wifi, rx: [u8; 1600], len: usize }
struct Rx<'a>(&'a [u8]);
struct Tx<'a>(&'a mut Wifi);
impl RxToken for Rx<'_> {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R { f(self.0) }
}
impl TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut b = [0u8; MTU];
        let n = len.min(MTU);
        let r = f(&mut b[..n]);
        // Si se pierde, TCP y DHCP reintentan; un error real lo ve `step`.
        let _ = self.0.transmit(&b[..n]);
        r
    }
}
impl Device for Phy {
    type RxToken<'a> = Rx<'a>;
    type TxToken<'a> = Tx<'a>;
    fn receive(&mut self, _: Instant) -> Option<(Rx<'_>, Tx<'_>)> {
        let n = core::mem::take(&mut self.len);
        if n == 0 { return None; }
        Some((Rx(&self.rx[..n]), Tx(self.w)))
    }
    fn transmit(&mut self, _: Instant) -> Option<Tx<'_>> { if self.w.can_send() { Some(Tx(self.w)) } else { None } }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ethernet;
        c.max_transmission_unit = MTU;
        c.max_burst_size = Some(1);
        c
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum State { Joining, Handshake, Address, Online, Lost }

pub struct Net {
    phy: Phy,
    iface: Interface,
    sockets: SocketSet<'static>,
    dhcp: SocketHandle,
    tcps: [SocketHandle; 2],
    /// Canal TCP sobre el que actuan las funciones tcp_*.
    pub cur: usize,
    dns: SocketHandle,
    wpa: Wpa,
    rnd: Entropy,
    mac: [u8; 6],
    pub state: State,
    /// Codigo del ultimo corte: tipo de aviso << 16 | motivo.
    pub reason: u32,
    pub ip: [u8; 4],
    last: u32,
    total: u64,
    port: u16,
    seen: State,
    since: u32,
    tries: u32,
}

impl Net {
    pub fn new(w: &'static mut Wifi, mac: [u8; 6], pmk: [u8; 32], mut rnd: Entropy) -> Net {
        static mut STORE: [SocketStorage<'static>; 4] = [SocketStorage::EMPTY; 4];
        static mut RXB: [u8; 16384] = [0; 16384];
        static mut TXB: [u8; 4096] = [0; 4096];
        // Camara: ventana grande para que lleguen las imagenes sin pausas.
        static mut RXC: [u8; 65535] = [0; 65535];
        static mut TXC: [u8; 1024] = [0; 1024];
        let mut phy = Phy { w, rx: [0; 1600], len: 0 };
        let mut c = Config::new(EthernetAddress(mac).into());
        c.random_seed = rnd.seed();
        let iface = Interface::new(c, &mut phy, Instant::ZERO);
        // Se llama una sola vez: estos buferes tienen un unico dueno.
        let mut sockets = unsafe { SocketSet::new(&mut (&mut *(&raw mut STORE))[..]) };
        let mut d = dhcpv4::Socket::new();
        // El primer pedido suele perderse mientras se instalan las claves.
        let mut retry = d.get_retry_config();
        retry.discover_timeout = Duration::from_secs(1);
        retry.initial_request_timeout = Duration::from_secs(1);
        d.set_retry_config(retry);
        let dhcp = sockets.add(d);
        let dns = sockets.add(dns::Socket::new(&[], alloc::vec![None].leak()));
        let tcp = sockets.add(unsafe { tcp::Socket::new(
            tcp::SocketBuffer::new(&mut (&mut *(&raw mut RXB))[..]), tcp::SocketBuffer::new(&mut (&mut *(&raw mut TXB))[..])) });
        let cam = sockets.add(unsafe { tcp::Socket::new(
            tcp::SocketBuffer::new(&mut (&mut *(&raw mut RXC))[..]), tcp::SocketBuffer::new(&mut (&mut *(&raw mut TXC))[..])) });
        let port = 49152 + (rnd.seed() as u16 & 0x3FFF);
        Net { phy, iface, sockets, dhcp, tcps: [tcp, cam], cur: 0, dns, wpa: Wpa::new(pmk, mac), rnd, mac, state: State::Lost,
            reason: 0, ip: [0; 4], last: ticks(), total: 0, port, seen: State::Lost, since: ticks(), tries: 0 }
    }

    fn now(&mut self) -> Instant {
        let t = ticks();
        self.total += t.wrapping_sub(self.last) as u64;
        self.last = t;
        Instant::from_millis((self.total * 1000 / 32768) as i64)
    }

    pub fn join(&mut self, ssid: &[u8]) -> Res<()> {
        self.wpa.reset();
        self.drop_address();
        self.sockets.get_mut::<dhcpv4::Socket>(self.dhcp).reset();
        self.state = State::Joining;
        // Elige el punto de acceso con mejor senal entre los de la misma red.
        let (mut best, mut seen) = (None, 0u32);
        let mut top = -200;
        let r = self.phy.w.scan(|name, rssi, ap, chan| {
            if name != ssid { return; }
            seen += 1;
            if rssi > top { (top, best) = (rssi, Some((*ap, chan))); }
        });
        if let Err(e) = r { log::hex(e.step, e.code); }
        log::dec(b"avisos_de_mi_red", seen);
        log::dec(b"senal_menos_dbm", top.unsigned_abs());
        if let Some((_, c)) = best { log::hex(b"canal", c as u32); }
        self.since = ticks();
        self.phy.w.join(ssid, &RSN_IE, best)
    }

    fn drop_address(&mut self) {
        self.ip = [0; 4];
        self.iface.update_ip_addrs(|a| a.clear());
        self.iface.routes_mut().remove_default_ipv4_route();
        for t in self.tcps { self.sockets.get_mut::<tcp::Socket>(t).abort(); }
    }

    fn event(&mut self, a: usize) {
        let e = &self.phy.w.rx[a..];
        if be16(e, 12) != 0x886C { return; }
        let (flags, kind) = (be16(e, 26), be32(e, 28));
        let (status, why) = (be32(e, 32), be32(e, 36));
        log::text(b"aviso ");
        log::dec(b"tipo", kind);
        if status != 0 || why != 0 { log::hex(b"  estado_motivo", status << 16 | why & 0xFFFF); }
        let lost = match kind {
            // Solo el resultado final (SET_SSID): autenticar puede reintentar solo.
            0 => status != 0,
            5 | 6 | 11 | 12 => true,
            16 => flags & 1 == 0,
            _ => false,
        };
        if lost {
            self.reason = kind << 16 | if why != 0 { why } else { status } & 0xFFFF;
            self.state = State::Lost;
            self.drop_address();
        } else if kind == 16 && self.state == State::Joining {
            self.state = State::Handshake;
        }
    }

    fn eapol(&mut self, a: usize, b: usize) -> Res<()> {
        self.rnd.add(ticks());
        let mut out = [0u8; 256];
        let w = &mut *self.phy.w;
        let mut ap = [0u8; 6];
        ap.copy_from_slice(&w.rx[a + 6..a + 12]);
        out[..6].copy_from_slice(&ap);
        out[6..12].copy_from_slice(&self.mac);
        out[12..14].copy_from_slice(&[0x88, 0x8E]);
        let r = self.wpa.handle(&ap, &w.rx[a + 14..b], &mut self.rnd, &mut out[14..]);
        match r {
            Step::Ignore => log::line(b"eapol ignorado"),
            Step::Reply(n) => {
                log::line(b"eapol: respondo mensaje 1");
                w.transmit(&out[..14 + n])?;
            }
            Step::Install(n, own, g) => {
                log::line(b"eapol: clave aceptada, instalo");
                w.transmit(&out[..14 + n])?;
                if let Some(k) = own { w.key(0, &k, Some(&ap), None)?; }
                w.key(g.index as u32, &g.key, None, Some(&g.rsc))?;
                if self.state != State::Online { self.state = State::Address; }
            }
        }
        Ok(())
    }

    /// Atiende el chip y la red una vez. Llamar seguido.
    pub fn step(&mut self) -> Res<()> {
        for _ in 0..8 {
            match self.phy.w.poll()? {
                None => break,
                Some(Frame::Event(a, b)) if b >= a + 72 => self.event(a),
                Some(Frame::Data(a, b)) if b >= a + 14 => {
                    if be16(&self.phy.w.rx, a + 12) == 0x888E { self.eapol(a, b)?; continue; }
                    if b - a > 1600 { continue; }
                    let Phy { w, rx, len } = &mut self.phy;
                    rx[..b - a].copy_from_slice(&w.rx[a..b]);
                    *len = b - a;
                    let now = self.now();
                    self.iface.poll(now, &mut self.phy, &mut self.sockets);
                }
                _ => {}
            }
        }
        if !matches!(self.state, State::Address | State::Online) { return Ok(()); }
        let now = self.now();
        let t0 = ticks();
        self.iface.poll(now, &mut self.phy, &mut self.sockets);
        crate::log::stat::add(&crate::log::stat::STACK_TICKS, ticks().wrapping_sub(t0));
        match self.sockets.get_mut::<dhcpv4::Socket>(self.dhcp).poll() {
            Some(dhcpv4::Event::Configured(c)) => {
                let (addr, router): (Ipv4Cidr, Option<Ipv4Address>) = (c.address, c.router);
                let names: alloc::vec::Vec<IpAddress> = c.dns_servers.iter().map(|a| IpAddress::Ipv4(*a)).take(1).collect();
                self.ip = addr.address().octets();
                self.iface.update_ip_addrs(|a| { a.clear(); let _ = a.push(IpCidr::Ipv4(addr)); });
                if let Some(r) = router { let _ = self.iface.routes_mut().add_default_ipv4_route(r); }
                self.sockets.get_mut::<dns::Socket>(self.dns).update_servers(&names);
                self.state = State::Online;
            }
            Some(dhcpv4::Event::Deconfigured) => { self.drop_address(); self.state = State::Address; }
            None => {}
        }
        Ok(())
    }

    /// Como `step`, y ademas se vuelve a conectar sola cuando hace falta.
    pub fn keep(&mut self, ssid: &[u8]) -> Res<()> {
        self.step()?;
        let now = ticks();
        if self.seen != self.state { (self.seen, self.since) = (self.state, now); }
        let age = now.wrapping_sub(self.since) / 32768;
        let stuck = match self.state {
            State::Joining | State::Handshake => age > 5,
            State::Address => age > 15,
            State::Lost => self.tries == 0 || age > 2,
            State::Online => false,
        };
        if !stuck { return Ok(()); }
        if self.tries > 0 { log::dec(b"corte_en", self.state as u32); log::hex(b"  motivo", self.reason); }
        self.tries += 1;
        log::dec(b"intento", self.tries);
        self.since = now;
        if let Err(e) = self.join(ssid) { log::hex(e.step, e.code); }
        Ok(())
    }

    /// Se despide del punto de acceso; sin esto, la proxima conexion demora.
    /// Ahorro de la radio: entre avisos duerme. Suma algo de demora.
    pub fn rest(&mut self, on: bool) { let _ = self.phy.w.set(b"WLC_SET_PM", 86, if on { 2 } else { 0 }); }
    pub fn leave(&mut self) { let _ = self.phy.w.leave(); }

    /// Direccion de un nombre, segun el servidor que dio el DHCP.
    pub fn resolve(&mut self, name: &str) -> Res<[u8; 4]> {
        let fail = |code| Err(Error { step: b"DNS", code });
        let d = self.sockets.get_mut::<dns::Socket>(self.dns);
        let Ok(q) = d.start_query(self.iface.context(), name, DnsQueryType::A) else { return fail(1) };
        let t = ticks();
        while ticks().wrapping_sub(t) < 6 * 32768 {
            self.step()?;
            match self.sockets.get_mut::<dns::Socket>(self.dns).get_query_result(q) {
                Ok(v) => {
                    if let Some(IpAddress::Ipv4(a)) = v.first() { return Ok(a.octets()); }
                    return fail(2);
                }
                Err(dns::GetQueryResultError::Pending) => {}
                Err(_) => return fail(3),
            }
        }
        self.sockets.get_mut::<dns::Socket>(self.dns).cancel_query(q);
        fail(4)
    }

    fn net_err<T>(code: u32) -> Res<T> { Err(Error { step: b"TCP", code }) }

    /// Codigos: 1 no conecta, 2 tiempo agotado, 3 se perdio la red, 4 cortado.
    /// Cierra de golpe el canal actual.
    pub fn tcp_abort(&mut self) { self.sockets.get_mut::<tcp::Socket>(self.tcps[self.cur]).abort(); }

    pub fn tcp_open(&mut self, host: [u8; 4], port: u16) -> Res<()> {
        self.port = if self.port >= 65000 { 49152 } else { self.port + 1 };
        let local = self.port;
        self.sockets.get_mut::<tcp::Socket>(self.tcps[self.cur]).abort();
        self.step()?; // sale el corte anterior
        let s = self.sockets.get_mut::<tcp::Socket>(self.tcps[self.cur]);
        s.set_timeout(Some(Duration::from_secs(4)));
        s.set_keep_alive(None);
        s.set_nagle_enabled(false);
        let to = (Ipv4Address::new(host[0], host[1], host[2], host[3]), port);
        if s.connect(self.iface.context(), to, local).is_err() { return Self::net_err(1); }
        let r = self.wait(|s| s.may_send(), 1);
        let s = self.sockets.get_mut::<tcp::Socket>(self.tcps[self.cur]);
        s.set_timeout(Some(Duration::from_secs(15)));
        s.set_keep_alive(Some(Duration::from_secs(4)));
        r.map(|_| ())
    }

    fn wait(&mut self, ready: impl Fn(&tcp::Socket) -> bool, dead: u32) -> Res<bool> {
        let t = ticks();
        while ticks().wrapping_sub(t) < 15 * 32768 {
            self.step()?;
            crate::ui::pump();
            if self.state != State::Online { return Self::net_err(3); }
            let s = self.sockets.get_mut::<tcp::Socket>(self.tcps[self.cur]);
            if ready(s) { return Ok(true); }
            if !s.is_active() { return Self::net_err(dead); }
            // El otro lado cerro y ya se leyo todo.
            if s.may_send() && !s.may_recv() && !s.can_recv() { return Ok(false); }
        }
        Self::net_err(2)
    }

    pub fn tcp_send(&mut self, mut b: &[u8]) -> Res<()> {
        while !b.is_empty() {
            if !self.wait(|s| s.can_send(), 4)? { return Self::net_err(4); }
            let n = self.sockets.get_mut::<tcp::Socket>(self.tcps[self.cur]).send_slice(b).unwrap_or(0);
            b = &b[n..];
        }
        self.step()
    }

    /// Lee lo que haya sin esperar: None si no hay nada, 0 si se cerro.
    pub fn tcp_try(&mut self, out: &mut [u8]) -> Res<Option<usize>> {
        self.step()?;
        let s = self.sockets.get_mut::<tcp::Socket>(self.tcps[self.cur]);
        if s.can_recv() { return Ok(Some(s.recv_slice(out).unwrap_or(0))); }
        Ok(if s.is_active() && s.may_recv() { None } else { Some(0) })
    }

    /// Espera datos; 0 si el otro lado cerro.
    pub fn tcp_recv(&mut self, out: &mut [u8]) -> Res<usize> {
        if !self.wait(|s| s.can_recv(), 4)? { return Ok(0); }
        Ok(self.sockets.get_mut::<tcp::Socket>(self.tcps[self.cur]).recv_slice(out).unwrap_or(0))
    }
}
