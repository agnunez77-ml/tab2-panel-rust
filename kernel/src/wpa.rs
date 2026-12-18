//! WPA2-PSK (CCMP): deriva las claves y responde el saludo de cuatro mensajes.
//! Los algoritmos son de RustCrypto; aca solo esta el protocolo (IEEE 802.11i).
use aes_kw::{KeyInit, KwAes128};
use hmac::{Hmac, Mac};
use sha1::{Digest, Sha1};

/// Lo que se anuncia al asociarse: WPA2, CCMP y clave compartida.
pub const RSN_IE: [u8; 22] = [0x30, 20, 1, 0, 0, 0x0F, 0xAC, 4, 1, 0, 0, 0x0F, 0xAC, 4, 1, 0, 0, 0x0F, 0xAC, 2, 0, 0];

const ACK: u16 = 0x80;
const MIC: u16 = 0x100;
const ENC: u16 = 0x1000;

fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 20] {
    let mut m = <Hmac<Sha1> as KeyInit>::new_from_slice(key).expect("hmac");
    for p in parts { m.update(p); }
    m.finalize().into_bytes().into()
}

fn prf(key: &[u8], label: &[u8], data: &[&[u8]], out: &mut [u8]) {
    for (i, c) in out.chunks_mut(20).enumerate() {
        let mut m = <Hmac<Sha1> as KeyInit>::new_from_slice(key).expect("hmac");
        m.update(label);
        m.update(&[0]);
        for d in data { m.update(d); }
        m.update(&[i as u8]);
        c.copy_from_slice(&m.finalize().into_bytes()[..c.len()]);
    }
}

/// Clave maestra a partir de la contrasena (tarda: 4096 vueltas).
pub fn pmk(pass: &[u8], ssid: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha1>(pass, ssid, 4096, &mut k);
    k
}

/// Acumula ruido de tiempos para el numero aleatorio del saludo.
pub struct Entropy([u8; 20]);
impl Entropy {
    pub const fn new() -> Self { Entropy([0; 20]) }
    pub fn add(&mut self, v: u32) {
        let mut h = Sha1::new();
        h.update(self.0);
        h.update(v.to_le_bytes());
        self.0 = h.finalize().into();
    }
    fn take(&mut self, out: &mut [u8; 32]) {
        let a = hmac(&self.0, &[b"nonce", &[0]]);
        let b = hmac(&self.0, &[b"nonce", &[1]]);
        out[..20].copy_from_slice(&a);
        out[20..].copy_from_slice(&b[..12]);
        self.0 = hmac(&self.0, &[b"next"]);
    }
    pub fn seed(&mut self) -> u64 {
        let mut n = [0u8; 32];
        self.take(&mut n);
        u64::from_le_bytes([n[0], n[1], n[2], n[3], n[4], n[5], n[6], n[7]])
    }
}

#[derive(Clone, Copy)]
pub struct Group { pub key: [u8; 16], pub index: u8, pub rsc: [u8; 8] }

/// Que hacer despues de enviar la respuesta (largo en el primer campo).
pub enum Step {
    Ignore,
    Reply(usize),
    /// Instalar la clave propia (si es nueva) y la del grupo.
    Install(usize, Option<[u8; 16]>, Group),
}

pub struct Wpa {
    pmk: [u8; 32],
    ap: [u8; 6],
    me: [u8; 6],
    anonce: [u8; 32],
    snonce: [u8; 32],
    ptk: [u8; 48],
    replay: Option<u64>,
    installed: bool,
}

impl Wpa {
    pub fn new(pmk: [u8; 32], me: [u8; 6]) -> Self {
        Wpa { pmk, ap: [0; 6], me, anonce: [0; 32], snonce: [0; 32], ptk: [0; 48], replay: None, installed: false }
    }
    /// Asociacion nueva: el contador y las claves empiezan de cero.
    pub fn reset(&mut self) {
        (self.replay, self.installed) = (None, false);
        self.ptk = [0; 48];
    }

    fn reply(&self, out: &mut [u8], info: u16, replay: &[u8], nonce: &[u8], data: &[u8]) -> Step {
        let n = 99 + data.len();
        out[..n].fill(0);
        out[0] = 2;
        out[1] = 3;
        out[2..4].copy_from_slice(&((n - 4) as u16).to_be_bytes());
        out[4] = 2;
        out[5..7].copy_from_slice(&info.to_be_bytes());
        out[9..17].copy_from_slice(replay);
        out[17..17 + nonce.len()].copy_from_slice(nonce);
        out[97..99].copy_from_slice(&(data.len() as u16).to_be_bytes());
        out[99..n].copy_from_slice(data);
        let mic = hmac(&self.ptk[..16], &[&out[..n]]);
        out[81..97].copy_from_slice(&mic[..16]);
        Step::Reply(n)
    }

    /// Procesa un mensaje EAPOL de `ap` y arma la respuesta en `out`.
    pub fn handle(&mut self, ap: &[u8], f: &[u8], rnd: &mut Entropy, out: &mut [u8]) -> Step {
        if f.len() < 99 || f[1] != 3 || f[4] != 2 { return Step::Ignore; }
        let n = 4 + u16::from_be_bytes([f[2], f[3]]) as usize;
        let dlen = u16::from_be_bytes([f[97], f[98]]) as usize;
        if n > f.len() || 99 + dlen > n { return Step::Ignore; }
        let f = &f[..n];
        let info = u16::from_be_bytes([f[5], f[6]]);
        if info & 7 != 2 || info & ACK == 0 { return Step::Ignore; }
        let mut c = [0u8; 8];
        c.copy_from_slice(&f[9..17]);
        let count = u64::from_be_bytes(c);
        if self.replay.is_some_and(|r| count <= r) { return Step::Ignore; }
        let pairwise = info & 8 != 0;

        if info & MIC == 0 {
            if !pairwise { return Step::Ignore; }
            // Mensaje 1: sin autenticar, asi que no mueve el contador.
            self.ap.copy_from_slice(ap);
            self.anonce.copy_from_slice(&f[17..49]);
            rnd.take(&mut self.snonce);
            let (a, b) = if self.ap < self.me { (self.ap, self.me) } else { (self.me, self.ap) };
            let (x, y) = if self.anonce < self.snonce { (self.anonce, self.snonce) } else { (self.snonce, self.anonce) };
            prf(&self.pmk, b"Pairwise key expansion", &[&a, &b, &x, &y], &mut self.ptk);
            self.installed = false;
            return self.reply(out, 2 | 8 | MIC, &f[9..17], &self.snonce, &RSN_IE);
        }

        let mut m = <Hmac<Sha1> as KeyInit>::new_from_slice(&self.ptk[..16]).expect("hmac");
        m.update(&f[..81]);
        m.update(&[0; 16]);
        m.update(&f[97..]);
        if m.verify_truncated_left(&f[81..97]).is_err() { return Step::Ignore; }
        if pairwise && f[17..49] != self.anonce { return Step::Ignore; }
        if info & ENC == 0 || dlen < 24 || dlen > 512 || dlen % 8 != 0 { return Step::Ignore; }
        let mut plain = [0u8; 512];
        let Ok(kek) = KwAes128::new_from_slice(&self.ptk[16..32]) else { return Step::Ignore };
        let Ok(d) = kek.unwrap_key(&f[99..99 + dlen], &mut plain) else { return Step::Ignore };
        let mut group = None;
        let mut i = 0;
        while i + 2 <= d.len() {
            let l = d[i + 1] as usize;
            if i + 2 + l > d.len() { break; }
            if d[i] == 0xDD && l == 22 && d[i + 2..i + 6] == [0, 0x0F, 0xAC, 1] {
                let mut g = Group { key: [0; 16], index: d[i + 6] & 3, rsc: [0; 8] };
                g.key.copy_from_slice(&d[i + 8..i + 24]);
                g.rsc.copy_from_slice(&f[65..73]);
                group = Some(g);
            }
            i += 2 + l;
        }
        let Some(group) = group else { return Step::Ignore };
        self.replay = Some(count);
        let info = 2 | MIC | 0x200 | if pairwise { 8 } else { 0 };
        let Step::Reply(len) = self.reply(out, info, &f[9..17], &[], &[]) else { return Step::Ignore };
        let mut own = None;
        // Una repeticion no reinstala la clave: evita el ataque KRACK.
        if pairwise && !self.installed {
            self.installed = true;
            let mut k = [0u8; 16];
            k.copy_from_slice(&self.ptk[32..48]);
            own = Some(k);
        }
        Step::Install(len, own, group)
    }
}

/// Vectores publicados del estandar, mas un saludo completo contra un punto
/// de acceso simulado. Devuelve el primer control que falla.
pub fn selftest() -> Result<(), u32> {
    const PMK: [u8; 32] = [
        0xf4, 0x2c, 0x6f, 0xc5, 0x2d, 0xf0, 0xeb, 0xef, 0x9e, 0xbb, 0x4b, 0x90, 0xb3, 0x8a, 0x5f, 0x90,
        0x2e, 0x83, 0xfe, 0x1b, 0x13, 0x5a, 0x70, 0xe2, 0x3a, 0xed, 0x76, 0x2e, 0x97, 0x10, 0xa1, 0x2e];
    if pmk(b"password", b"IEEE") != PMK { return Err(1); }
    let mut t = [0u8; 16];
    prf(&[0x0b; 20], b"prefix", &[b"Hi There"], &mut t);
    if t != [0xbc, 0xd4, 0xc6, 0x50, 0xb3, 0x0b, 0x96, 0x84, 0x95, 0x18, 0x29, 0xe0, 0xd7, 0x5f, 0x9d, 0x54] { return Err(2); }

    let (ap, me) = ([2u8, 0, 0, 0, 0, 1], [2u8, 0, 0, 0, 0, 2]);
    let mut rnd = Entropy::new();
    rnd.add(7);
    let mut sta = Wpa::new(PMK, me);
    let mut side = Wpa::new(PMK, me);
    let (mut m, mut out) = ([0u8; 256], [0u8; 256]);
    side.reply(&mut m, 2 | 8 | ACK, &[0, 0, 0, 0, 0, 0, 0, 1], &[0x55; 32], &[]);
    m[81..97].fill(0);
    let Step::Reply(121) = sta.handle(&ap, &m[..99], &mut rnd, &mut out) else { return Err(3) };
    prf(&PMK, b"Pairwise key expansion", &[&ap, &me,
        (&out[17..49]).min(&[0x55; 32]), (&out[17..49]).max(&[0x55; 32])], &mut side.ptk);
    let mic = out[81..97].as_ptr();
    let mut got = [0u8; 16];
    got.copy_from_slice(unsafe { core::slice::from_raw_parts(mic, 16) });
    out[81..97].fill(0);
    if hmac(&side.ptk[..16], &[&out[..121]])[..16] != got { return Err(4); }
    let mut kde = [0u8; 24];
    kde[..8].copy_from_slice(&[0xDD, 22, 0, 0x0F, 0xAC, 1, 1, 0]);
    kde[8..].fill(0x77);
    let mut wrapped = [0u8; 32];
    KwAes128::new_from_slice(&side.ptk[16..32]).map_err(|_| 5u32)?.wrap_key(&kde, &mut wrapped).map_err(|_| 5u32)?;
    side.reply(&mut m, 2 | 8 | 0x40 | ACK | MIC | 0x200 | ENC, &[0, 0, 0, 0, 0, 0, 0, 2], &[0x55; 32], &wrapped);
    m[90] ^= 1;
    if !matches!(sta.handle(&ap, &m[..131], &mut rnd, &mut out), Step::Ignore) { return Err(6); }
    m[90] ^= 1;
    match sta.handle(&ap, &m[..131], &mut rnd, &mut out) {
        Step::Install(99, Some(k), g) if k == side.ptk[32..48] && g.key == [0x77; 16] && g.index == 1 => {}
        _ => return Err(7),
    }
    // El mismo mensaje repetido no debe aceptarse.
    if !matches!(sta.handle(&ap, &m[..131], &mut rnd, &mut out), Step::Ignore) { return Err(8); }
    Ok(())
}
