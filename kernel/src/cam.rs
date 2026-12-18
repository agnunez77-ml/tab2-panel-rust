//! Camara del frente: pide imagenes a HA una tras otra por un canal propio,
//! sin frenar el panel. Cada llamada a `step` avanza un poco.
use crate::ha::{self, Ha};
use crate::io::ticks;
use crate::log;
use crate::net::Net;
use crate::tls::{Fetch, Https};
use crate::wifi::{Error, Res};
use alloc::vec::Vec;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::{DecoderOptions, JpegScale};
use zune_jpeg::JpegDecoder;

pub use crate::casa::CAMERA;

/// Pixeles ya en el formato de la pantalla.
pub struct Image { pub w: i32, pub h: i32, pub px: Vec<u32> }

/// `same`: cuadros seguidos identicos (con una camara caida, HA repite el ultimo).
pub struct Cam { st0: [u32; 8], pub same: u32, last: u32, web: Option<Https>, job: Option<(Fetch, Vec<u8>, u32)>, pub frames: u32, pub fails: u32, wait_until: u32, pub ms: u32, pub net_ms: u32 }

fn fail<T>(code: u32) -> Res<T> { Err(Error { step: b"CAMARA", code }) }

impl Cam {
    pub fn new() -> Res<Cam> {
        Ok(Cam { st0: [0; 8], same: 0, last: 0, web: Some(Https::new(ha::NAME, ha::IP, 443)?.on(1)), job: None, frames: 0, fails: 0, wait_until: ticks(), ms: 0, net_ms: 0 })
    }

    /// Avanza el pedido en curso; devuelve una imagen cuando hay una completa.
    /// `width`: ancho en que se va a mostrar.
    pub fn step(&mut self, net: &mut Net, ha: &mut Ha, width: i32) -> Option<Image> {
        match self.advance(net, ha, width) {
            Ok(r) => r,
            Err(e) => {
                self.fails += 1;
                if self.fails <= 3 || self.fails % 20 == 0 { log::hex(e.step, e.code); }
                self.job = None;
                if let Some(w) = self.web.as_mut() { w.drop_conn(); }
                self.wait_until = ticks().wrapping_add(32768 * self.fails.min(5));
                None
            }
        }
    }

    pub fn busy(&self) -> bool { self.job.is_some() }

    /// Corta lo que este en curso (pantalla apagada, salida).
    pub fn stop(&mut self) { self.job = None; if let Some(w) = self.web.as_mut() { w.drop_conn(); } }

    fn advance(&mut self, net: &mut Net, ha: &mut Ha, width: i32) -> Res<Option<Image>> {
        let Some(web) = self.web.as_mut() else { return fail(1) };
        if self.job.is_none() {
            if (ticks().wrapping_sub(self.wait_until) as i32) < 0 { return Ok(None); }
            let head = alloc::format!("Authorization: Bearer {}\r\n", ha.access());
            let f = web.begin(net, "GET", &alloc::format!("/api/camera_proxy/{CAMERA}?width={width}"), &head)?;
            self.job = Some((f, Vec::with_capacity(80_000), ticks()));
            self.st0 = log::stat::all();
        }
        let (f, buf, t0) = self.job.as_mut().unwrap();
        let Some(status) = web.advance(net, f, &mut |b| if buf.len() < 1 << 20 { buf.extend_from_slice(b) })? else { return Ok(None) };
        let (buf, t0) = (core::mem::take(buf), *t0);
        self.job = None;
        if status == 401 {
            // El permiso corto vence a los 30 minutos: se renueva por este canal.
            let w = self.web.take().unwrap();
            let (w, r) = ha.renew_with(net, w);
            self.web = Some(w);
            return if r? { Ok(None) } else { fail(401) };
        }
        if status != 200 { return fail(status); }
        let got = ticks();
        let (img, orig) = decode(&buf, width)?;
        let done = ticks();
        self.frames += 1;
        self.fails = 0;
        self.ms = done.wrapping_sub(t0) / 33;
        self.net_ms += got.wrapping_sub(t0) / 33;
        let sum = buf.iter().fold(0u32, |s, b| s.rotate_left(5) ^ *b as u32);
        self.same = if sum == self.last { self.same + 1 } else { 0 };
        self.last = sum;
        if self.same == 10 { log::line(b"camara: imagen repetida"); }
        if self.frames <= 2 || self.frames % 100 == 0 {
            let s = log::stat::all();
            let d: [u32; 8] = core::array::from_fn(|i| s[i].wrapping_sub(self.st0[i]));
            let ms = |t: u32| t * 1000 / 32768;
            log::dec(b"  paquetes", d[0]);
            log::dec(b"  leer_paquetes_ms", ms(d[1]));
            log::dec(b"  consultas", d[2]);
            log::dec(b"  consultas_ms", ms(d[3]));
            log::dec(b"  descifrar_ms", ms(d[4]));
            log::dec(b"  tcpip_ms", ms(d[5]));
            log::dec(b"  enviados", d[6]);
            log::dec(b"  sin_credito", d[7]);
            log::dec(b"  ancho_original", orig as u32);
            log::dec(b"camara_cuadro", self.frames);
            log::dec(b"  bytes", buf.len() as u32);
            log::dec(b"  red_ms", got.wrapping_sub(t0) / 33);
            log::dec(b"  decodificar_ms", done.wrapping_sub(got) / 33);
            log::dec(b"  ancho", img.w as u32);
        }
        Ok(Some(img))
    }
}

fn decode(b: &[u8], width: i32) -> Res<(Image, i32)> {
    let opts = DecoderOptions::new_fast().set_max_width(4096).set_max_height(4096).jpeg_set_out_colorspace(ColorSpace::BGRA);
    let mut d = JpegDecoder::new_with_options(ZCursor::new(b), opts);
    if d.decode_headers().is_err() { return fail(2); }
    let Some(info) = d.info() else { return fail(3) };
    let w = info.width as i32;
    // Si viene mucho mas grande, se decodifica ya achicada: menos memoria y tiempo.
    let (scale, k) = if w >= width * 4 { (Some(JpegScale::Quarter), 4) } else if w >= width * 2 { (Some(JpegScale::Half), 2) } else { (None, 1) };
    let mut d = JpegDecoder::new_with_options(ZCursor::new(b), opts.jpeg_set_scale(scale));
    if d.decode_headers().is_err() { return fail(2); }
    let Some(n) = d.output_buffer_size() else { return fail(3) };
    let mut raw = alloc::vec![0u8; n];
    if d.decode_into(&mut raw).is_err() { return fail(4); }
    let w = (w + k - 1) / k;
    let h = (n / 4) as i32 / w.max(1);
    let px = raw.chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0])).collect();
    Ok((Image { w, h, px }, info.width as i32))
}
