//! Dibujo sobre una memoria de 32 bits (xRGB). No depende del hardware: se usa
//! en el kernel y en la vista previa que corre sobre Linux.
//!
//! Con `buffered` se dibuja en una copia en RAM, ya girada como la ve el
//! usuario, y `flush` pasa a la pantalla solo lo que cambio: asi no parpadea.
pub const W: i32 = 1024;
pub const H: i32 = 600;

pub struct Glyph { pub c: u32, pub off: u32, pub w: u8, pub h: u8, pub dx: i8, pub dy: i8, pub adv: u16 }
pub struct Font { pub size: i32, pub g: &'static [Glyph] }
pub struct Icon { pub off: u32, pub n: i32 }
static ART: &[u8] = include_bytes!("../arte/arte.bin");

impl Font {
    fn get(&self, c: char) -> Option<&Glyph> { self.g.binary_search_by_key(&(c as u32), |g| g.c).ok().map(|i| &self.g[i]) }
    pub fn width(&self, t: &str) -> i32 { (t.chars().filter_map(|c| self.get(c)).map(|g| g.adv as i32).sum::<i32>() + 32) / 64 }
}

/// Como esta parada la tablet: que borde de la pantalla queda arriba.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Turn { Wide, WideFlip, Tall, TallFlip }

impl Turn {
    pub fn tall(self) -> bool { matches!(self, Turn::Tall | Turn::TallFlip) }
    /// De la pantalla fisica a lo que ve el usuario.
    pub fn view(self, x: i32, y: i32) -> (i32, i32) {
        match self {
            Turn::Wide => (x, y),
            Turn::WideFlip => (W - 1 - x, H - 1 - y),
            Turn::Tall => (H - 1 - y, x),
            Turn::TallFlip => (y, W - 1 - x),
        }
    }
}

pub struct Screen { mem: *mut u32, fb: *mut u32, pub w: i32, pub h: i32, pub turn: Turn, dirty: (i32, i32, i32, i32) }

const CLEAN: (i32, i32, i32, i32) = (i32::MAX, i32::MAX, 0, 0);

fn mix(a: u32, b: u32, k: u32) -> u32 {
    let k = k + (k >> 7); // 0..=256
    let rb = ((a & 0xFF00FF) * (256 - k) + (b & 0xFF00FF) * k) >> 8 & 0xFF00FF;
    let g = ((a & 0xFF00) * (256 - k) + (b & 0xFF00) * k) >> 8 & 0xFF00;
    rb | g
}

impl Screen {
    /// Dibuja directo sobre la pantalla.
    /// # Safety
    /// `mem` debe apuntar a W*H pixeles de 32 bits escribibles.
    pub unsafe fn new(mem: *mut u32) -> Screen { Screen { mem, fb: core::ptr::null_mut(), w: W, h: H, turn: Turn::Wide, dirty: CLEAN } }
    /// Dibuja en `back` y muestra en `fb`.
    /// # Safety
    /// Los dos deben apuntar a W*H pixeles de 32 bits escribibles.
    pub unsafe fn buffered(back: *mut u32, fb: *mut u32) -> Screen { Screen { mem: back, fb, w: W, h: H, turn: Turn::Wide, dirty: CLEAN } }

    /// Cambia la orientacion. Hay que volver a dibujar todo.
    pub fn rotate(&mut self, t: Turn) {
        self.turn = t;
        (self.w, self.h) = if t.tall() { (H, W) } else { (W, H) };
        self.dirty = (0, 0, self.w, self.h);
    }

    fn touch(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        let d = &mut self.dirty;
        *d = (d.0.min(x0), d.1.min(y0), d.2.max(x1), d.3.max(y1));
    }

    /// Pasa a la pantalla lo que cambio.
    pub fn flush(&mut self) {
        let (x0, y0, x1, y1) = core::mem::replace(&mut self.dirty, CLEAN);
        if self.fb.is_null() || x0 >= x1 || y0 >= y1 { return; }
        // Primer pixel fisico y cuanto avanza al moverse a la derecha en la vista.
        for y in y0..y1 {
            let (at, step) = match self.turn {
                Turn::Wide => (y * W + x0, 1),
                Turn::WideFlip => ((H - 1 - y) * W + W - 1 - x0, -1),
                Turn::Tall => ((H - 1 - x0) * W + y, -W),
                Turn::TallFlip => (x0 * W + W - 1 - y, W),
            };
            unsafe {
                let src = self.mem.offset((y * self.w + x0) as isize);
                let dst = self.fb.offset(at as isize);
                for i in 0..(x1 - x0) as isize { dst.offset(i * step as isize).write_volatile(src.offset(i).read()); }
            }
        }
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        let (x0, y0, x1, y1) = (x.max(0), y.max(0), (x + w).min(self.w), (y + h).min(self.h));
        if x0 >= x1 || y0 >= y1 { return; }
        for j in y0..y1 {
            for i in x0..x1 { unsafe { self.mem.offset((j * self.w + i) as isize).write_volatile(c) } }
        }
        self.touch(x0, y0, x1, y1);
    }

    fn blend(&mut self, x: i32, y: i32, c: u32, a: u32) {
        if a == 0 || x < 0 || y < 0 || x >= self.w || y >= self.h { return; }
        unsafe {
            let p = self.mem.offset((y * self.w + x) as isize);
            p.write_volatile(if a >= 255 { c } else { mix(p.read_volatile(), c, a) });
        }
    }

    /// Rectangulo con esquinas redondeadas y borde suave.
    pub fn card(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u32) {
        let r = r.min(w / 2).min(h / 2);
        self.rect(x, y + r, w, h - 2 * r, c);
        for j in 0..r {
            for i in 0..r {
                // Distancia del centro del pixel al centro de la esquina, en 1/16.
                let (dx, dy) = ((r - i) * 16 - 8, (r - j) * 16 - 8);
                let d = ((dx * dx + dy * dy) as u32).isqrt() as i32;
                let a = ((r * 16 + 8 - d).clamp(0, 16) * 255 / 16) as u32;
                for (px, py) in [(x + i, y + j), (x + w - 1 - i, y + j), (x + i, y + h - 1 - j), (x + w - 1 - i, y + h - 1 - j)] { self.blend(px, py, c, a); }
            }
            self.rect(x + r, y + j, w - 2 * r, 1, c);
            self.rect(x + r, y + h - 1 - j, w - 2 * r, 1, c);
        }
        self.touch(x.max(0), y.max(0), (x + w).min(self.w), (y + h).min(self.h));
    }

    fn stamp(&mut self, x: i32, y: i32, w: i32, h: i32, off: usize, c: u32) {
        for j in 0..h {
            for i in 0..w { self.blend(x + i, y + j, c, ART[off + (j * w + i) as usize] as u32); }
        }
        self.touch(x.max(0), y.max(0), (x + w).min(self.w), (y + h).min(self.h));
    }

    /// Escribe con `y` como linea de apoyo de las letras. Devuelve donde termina.
    pub fn put(&mut self, x: i32, y: i32, f: &Font, t: &str, c: u32) -> i32 {
        let mut at = x * 64 + 32;
        for ch in t.chars() {
            let Some(g) = f.get(ch) else { continue };
            self.stamp((at >> 6) + g.dx as i32, y + g.dy as i32, g.w as i32, g.h as i32, g.off as usize, c);
            at += g.adv as i32;
        }
        at >> 6
    }

    /// Imagen escalada a `w` x `h`. `cover`: llena recortando; si no, entra entera.
    pub fn image(&mut self, x: i32, y: i32, w: i32, h: i32, iw: i32, ih: i32, px: &[u32], cover: bool, bg: u32) {
        if iw <= 0 || ih <= 0 || px.len() < (iw * ih) as usize { return; }
        // Escala en 1/1024 segun el lado que manda.
        let k = if (iw as i64 * h as i64 > ih as i64 * w as i64) == cover { h * 1024 / ih } else { w * 1024 / iw };
        let (sw, sh) = (iw * k / 1024, ih * k / 1024);
        let (ox, oy) = ((w - sw) / 2, (h - sh) / 2);
        if !cover { self.rect(x, y, w, h, bg); }
        for j in oy.max(0)..(oy + sh).min(h) {
            let sy = ((j - oy) * 1024 / k).min(ih - 1);
            let (py, row) = (y + j, (sy * iw) as usize);
            if py < 0 || py >= self.h { continue; }
            for i in ox.max(0)..(ox + sw).min(w) {
                let px_x = x + i;
                if px_x < 0 || px_x >= self.w { continue; }
                let sx = ((i - ox) * 1024 / k).min(iw - 1) as usize;
                unsafe { self.mem.offset((py * self.w + px_x) as isize).write_volatile(px[row + sx]) }
            }
        }
        self.touch(x.max(0), y.max(0), (x + w).min(self.w), (y + h).min(self.h));
    }

    /// Redondea las esquinas de lo ya dibujado, pintando afuera con `bg`.
    pub fn corners(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, bg: u32) {
        for j in 0..r {
            for i in 0..r {
                let (dx, dy) = ((r - i) * 16 - 8, (r - j) * 16 - 8);
                let d = ((dx * dx + dy * dy) as u32).isqrt() as i32;
                let a = (255 - (r * 16 + 8 - d).clamp(0, 16) * 255 / 16) as u32;
                for (px, py) in [(x + i, y + j), (x + w - 1 - i, y + j), (x + i, y + h - 1 - j), (x + w - 1 - i, y + h - 1 - j)] { self.blend(px, py, bg, a); }
            }
        }
    }

    pub fn icon(&mut self, x: i32, y: i32, i: &Icon, c: u32) { self.stamp(x, y, i.n, i.n, i.off as usize, c); }

    /// Letra de puntos, solo para los errores del kernel.
    pub fn text(&mut self, mut x: i32, y: i32, s: i32, t: &[u8], c: u32) {
        for ch in t {
            let g = glyph(*ch);
            for row in 0..7 {
                for col in 0..5 {
                    if g >> (34 - row * 5 - col) & 1 == 1 {
                        self.rect(x + col * s, y + row * s, s, s, c);
                    }
                }
            }
            x += 6 * s;
        }
    }

    /// Trazo de radio `r`, sin pasar por encima de la fila `top`.
    pub fn line(&mut self, a: (i32, i32), b: (i32, i32), r: i32, top: i32, c: u32) {
        let n = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) / 3).max(1);
        for i in 0..=n {
            let (x, y) = (a.0 + (b.0 - a.0) * i / n, a.1 + (b.1 - a.1) * i / n);
            let mut dx = 0;
            for dy in (-r..=r).rev() {
                while dx < r && (dx + 1) * (dx + 1) + dy * dy <= r * r { dx += 1; }
                while dx > 0 && dx * dx + dy * dy > r * r { dx -= 1; }
                if y + dy >= top { self.rect(x - dx, y + dy, 2 * dx + 1, 1, c); }
            }
        }
    }

    /// Numero en base 10 o 16, con al menos `min` digitos. Devuelve donde termina.
    pub fn num(&mut self, x: i32, y: i32, s: i32, mut v: u32, base: u32, min: usize, c: u32) -> i32 {
        let mut b = [0u8; 10];
        let mut i = b.len();
        while i > 0 && (v > 0 || b.len() - i < min) {
            i -= 1;
            b[i] = b"0123456789ABCDEF"[(v % base) as usize & 15];
            v /= base;
        }
        self.text(x, y, s, &b[i..], c);
        x + (b.len() - i) as i32 * 6 * s
    }

    #[allow(dead_code)]
    pub fn base(&mut self) {
        self.rect(0, 0, W, H, 0x101828);
        self.rect(24, 24, 60, 60, 0xff0000);
        self.rect(94, 24, 60, 60, 0x00ff00);
        self.rect(164, 24, 60, 60, 0x0000ff);
        self.text(272, 160, 10, b"HOLA TAB", 0xffffff);
        self.text(260, 270, 6, b"KERNEL EN RUST", 0xffd23f);
        self.text(350, 340, 6, b"SIN LINUX", 0x3bceac);
        self.text(332, 440, 4, b"REINICIA EN", 0x98a2b3);
    }

    #[allow(dead_code)]
    /// Cuenta regresiva de un digito y barra de avance.
    pub fn countdown(&mut self, left: u32, total: u32) {
        self.rect(620, 426, 60, 60, 0x101828);
        self.text(630, 430, 7, &[b'0' + (left % 10) as u8], 0xffffff);
        self.rect(112, 530, 800, 20, 0x344054);
        self.rect(112, 530, (800 * left / total) as i32, 20, 0x3bceac);
    }
}

/// Letra de 5x7: 35 bits, fila superior primero. Fuente clasica por columnas,
/// del espacio a la tilde, con el bit 0 arriba.
fn glyph(c: u8) -> u64 {
    const F: &[u8; 475] = b"\
\x00\x00\x00\x00\x00\x00\x00\x5F\x00\x00\x00\x07\x00\x07\x00\x14\x7F\x14\x7F\x14\x24\x2A\x7F\x2A\x12\
\x23\x13\x08\x64\x62\x36\x49\x55\x22\x50\x00\x05\x03\x00\x00\x00\x1C\x22\x41\x00\x00\x41\x22\x1C\x00\
\x08\x2A\x1C\x2A\x08\x08\x08\x3E\x08\x08\x00\x50\x30\x00\x00\x08\x08\x08\x08\x08\x00\x60\x60\x00\x00\
\x20\x10\x08\x04\x02\x3E\x51\x49\x45\x3E\x00\x42\x7F\x40\x00\x42\x61\x51\x49\x46\x21\x41\x45\x4B\x31\
\x18\x14\x12\x7F\x10\x27\x45\x45\x45\x39\x3C\x4A\x49\x49\x30\x01\x71\x09\x05\x03\x36\x49\x49\x49\x36\
\x06\x49\x49\x29\x1E\x00\x36\x36\x00\x00\x00\x56\x36\x00\x00\x08\x14\x22\x41\x00\x14\x14\x14\x14\x14\
\x00\x41\x22\x14\x08\x02\x01\x51\x09\x06\x32\x49\x79\x41\x3E\x7E\x11\x11\x11\x7E\x7F\x49\x49\x49\x36\
\x3E\x41\x41\x41\x22\x7F\x41\x41\x22\x1C\x7F\x49\x49\x49\x41\x7F\x09\x09\x09\x01\x3E\x41\x49\x49\x7A\
\x7F\x08\x08\x08\x7F\x00\x41\x7F\x41\x00\x20\x40\x41\x3F\x01\x7F\x08\x14\x22\x41\x7F\x40\x40\x40\x40\
\x7F\x02\x0C\x02\x7F\x7F\x04\x08\x10\x7F\x3E\x41\x41\x41\x3E\x7F\x09\x09\x09\x06\x3E\x41\x51\x21\x5E\
\x7F\x09\x19\x29\x46\x46\x49\x49\x49\x31\x01\x01\x7F\x01\x01\x3F\x40\x40\x40\x3F\x1F\x20\x40\x20\x1F\
\x3F\x40\x38\x40\x3F\x63\x14\x08\x14\x63\x07\x08\x70\x08\x07\x61\x51\x49\x45\x43\x00\x7F\x41\x41\x00\
\x02\x04\x08\x10\x20\x00\x41\x41\x7F\x00\x04\x02\x01\x02\x04\x40\x40\x40\x40\x40\x00\x01\x02\x04\x00\
\x20\x54\x54\x54\x78\x7F\x48\x44\x44\x38\x38\x44\x44\x44\x20\x38\x44\x44\x48\x7F\x38\x54\x54\x54\x18\
\x08\x7E\x09\x01\x02\x0C\x52\x52\x52\x3E\x7F\x08\x04\x04\x78\x00\x44\x7D\x40\x00\x20\x40\x44\x3D\x00\
\x7F\x10\x28\x44\x00\x00\x41\x7F\x40\x00\x7C\x04\x18\x04\x78\x7C\x08\x04\x04\x78\x38\x44\x44\x44\x38\
\x7C\x14\x14\x14\x08\x08\x14\x14\x18\x7C\x7C\x08\x04\x04\x08\x48\x54\x54\x54\x20\x04\x3F\x44\x40\x20\
\x3C\x40\x40\x20\x7C\x1C\x20\x40\x20\x1C\x3C\x40\x30\x40\x3C\x44\x28\x10\x28\x44\x0C\x50\x50\x50\x3C\
\x44\x64\x54\x4C\x44\x00\x08\x36\x41\x00\x00\x00\x7F\x00\x00\x00\x41\x36\x08\x00\x10\x08\x08\x10\x08";
    if !(32..127).contains(&c) { return 0; }
    let g = &F[(c - 32) as usize * 5..][..5];
    let mut v = 0u64;
    for row in 0..7 { for col in 0..5 { v = v << 1 | (g[col] >> row & 1) as u64; } }
    v
}
