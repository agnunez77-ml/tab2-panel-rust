//! Dibuja directo en el framebuffer de la Galaxy Tab 2 y lee el tactil.
//!   pantalla info            solo consulta pantalla y tactil
//!   pantalla dibujar <seg>   pinta y dibuja donde se toca (requiere root y la
//!                            interfaz de Android detenida)
//! Se sale con el boton SALIR, con Volumen abajo o al vencer el tiempo.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

const FBIOGET_VSCREENINFO: i32 = 0x4600;
const FBIOPUT_VSCREENINFO: i32 = 0x4601;
const FBIOGET_FSCREENINFO: i32 = 0x4602;
const FBIOBLANK: i32 = 0x4611;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const ABS_MT_SLOT: u16 = 0x2f;
const ABS_MT_X: u16 = 0x35;
const ABS_MT_Y: u16 = 0x36;
const ABS_MT_ID: u16 = 0x39;
const KEY_VOLUMEDOWN: u16 = 114;
const WAKE: &str = "tab2rust";

#[repr(C)]
struct PollFd { fd: i32, events: i16, revents: i16 }

extern "C" {
    fn ioctl(fd: i32, req: i32, ...) -> i32;
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn poll(fds: *mut PollFd, n: usize, ms: i32) -> i32;
}

fn cv(r: i32) -> io::Result<()> {
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

struct Fb { file: File, var: [u32; 40], mem: *mut u32, stride: usize, w: i32, h: i32, off: usize }

impl Fb {
    fn query(file: &File) -> io::Result<([u32; 40], [u32; 17])> {
        let (mut v, mut f) = ([0u32; 40], [0u32; 17]);
        unsafe {
            cv(ioctl(file.as_raw_fd(), FBIOGET_VSCREENINFO, v.as_mut_ptr()))?;
            cv(ioctl(file.as_raw_fd(), FBIOGET_FSCREENINFO, f.as_mut_ptr()))?;
        }
        Ok((v, f))
    }

    fn open() -> io::Result<Fb> {
        let file = OpenOptions::new().read(true).write(true).open("/dev/graphics/fb0")?;
        let (var, fix) = Fb::query(&file)?;
        let (smem, line) = (fix[5] as usize, fix[11] as usize);
        if var[6] != 32 { return Err(io::Error::other(format!("bpp no soportado: {}", var[6]))); }
        let off = var[5] as usize * line + var[4] as usize * 4;
        if line == 0 || off + line * var[1] as usize > smem {
            return Err(io::Error::other(format!("memoria insuficiente: smem={smem} line={line}")));
        }
        // PROT_READ|PROT_WRITE, MAP_SHARED
        let mem = unsafe { mmap(std::ptr::null_mut(), smem, 3, 1, file.as_raw_fd(), 0) };
        if mem as isize == -1 { return Err(io::Error::last_os_error()); }
        Ok(Fb { w: var[0] as i32, h: var[1] as i32, file, var, mem: mem as *mut u32,
                stride: line / 4, off: off / 4 })
    }

    fn show(&mut self) -> io::Result<()> {
        unsafe {
            cv(ioctl(self.file.as_raw_fd(), FBIOBLANK, 0))?;
            cv(ioctl(self.file.as_raw_fd(), FBIOPUT_VSCREENINFO, self.var.as_mut_ptr()))
        }
    }

    fn rgb(&self, c: u32) -> u32 {
        let v = &self.var;
        let a = if v[18] > 0 { 0xffu32 << v[17] } else { 0 };
        ((c >> 16 & 255) << v[8]) | ((c >> 8 & 255) << v[11]) | ((c & 255) << v[14]) | a
    }

    fn idx(&self, x: i32, y: i32) -> usize { self.off + y as usize * self.stride + x as usize }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        let p = self.rgb(c);
        for j in y.max(0)..(y + h).min(self.h) {
            for i in x.max(0)..(x + w).min(self.w) {
                unsafe { self.mem.add(self.idx(i, j)).write_volatile(p) }
            }
        }
    }

    fn disc(&mut self, cx: i32, cy: i32, r: i32, c: u32) {
        for dy in -r..=r {
            let dx = ((r * r - dy * dy) as f32).sqrt() as i32;
            self.rect(cx - dx, cy + dy, 2 * dx + 1, 1, c);
        }
    }

    fn line(&mut self, a: (i32, i32), b: (i32, i32), c: u32) {
        let n = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) / 3).max(1);
        for i in 0..=n {
            self.disc(a.0 + (b.0 - a.0) * i / n, a.1 + (b.1 - a.1) * i / n, 7, c);
        }
    }

    fn text(&mut self, mut x: i32, y: i32, s: i32, t: &str, c: u32) {
        for ch in t.chars() {
            for (row, bits) in glyph(ch).iter().enumerate() {
                for col in 0..5 {
                    if bits >> (4 - col) & 1 == 1 {
                        self.rect(x + col * s, y + row as i32 * s, s, s, c);
                    }
                }
            }
            x += 6 * s;
        }
    }

    /// Guarda lo que hay en la memoria de pantalla como BMP de 24 bits.
    fn save(&self, path: &str) -> io::Result<()> {
        let (w, h) = (self.w as u32, self.h as u32);
        let row = (w * 3 + 3) & !3;
        let mut o = Vec::with_capacity((54 + row * h) as usize);
        o.extend(b"BM");
        for v in [54 + row * h, 0, 54, 40, w, h] { o.extend(v.to_le_bytes()); }
        o.extend([1, 0, 24, 0]);
        for v in [0, row * h, 2835, 2835, 0, 0] { o.extend(v.to_le_bytes()); }
        for y in (0..self.h).rev() {
            for x in 0..self.w {
                let p = unsafe { self.mem.add(self.idx(x, y)).read_volatile() };
                o.extend([p >> self.var[14], p >> self.var[11], p >> self.var[8]].map(|v| v as u8));
            }
            while (o.len() - 54) % 4 != 0 { o.push(0); }
        }
        fs::write(path, o)
    }
}

fn glyph(c: char) -> [u8; 7] {
    match c {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        _ => [0; 7],
    }
}

fn abs_range(f: &File, code: u16) -> io::Result<(i32, i32)> {
    let mut a = [0i32; 6];
    cv(unsafe { ioctl(f.as_raw_fd(), (0x8018_4540u32 + code as u32) as i32, a.as_mut_ptr()) })?;
    Ok((a[1], a[2]))
}

fn scale(v: i32, (lo, hi): (i32, i32), size: i32) -> i32 {
    ((v - lo) as i64 * (size - 1) as i64 / (hi - lo).max(1) as i64) as i32
}

fn info() -> io::Result<()> {
    let f = File::open("/dev/graphics/fb0")?;
    let (v, x) = Fb::query(&f)?;
    println!("visible {}x{} virtual {}x{} offset {},{} bpp {}", v[0], v[1], v[2], v[3], v[4], v[5], v[6]);
    println!("R {}:{} G {}:{} B {}:{} A {}:{}", v[8], v[9], v[11], v[12], v[14], v[15], v[17], v[18]);
    println!("smem_len {} line_length {}", x[5], x[11]);
    let t = File::open("/dev/input/event0")?;
    println!("tactil X {:?} Y {:?} slots {:?}", abs_range(&t, ABS_MT_X)?, abs_range(&t, ABS_MT_Y)?,
             abs_range(&t, ABS_MT_SLOT)?);
    Ok(())
}

fn draw(secs: u64) -> io::Result<()> {
    let mut fb = Fb::open()?;
    let mut touch = File::open("/dev/input/event0")?;
    let mut keys = File::open("/dev/input/event1")?;
    let (rx, ry) = (abs_range(&touch, ABS_MT_X)?, abs_range(&touch, ABS_MT_Y)?);
    fb.show()?;
    const COL: [u32; 6] = [0xffffff, 0xffd23f, 0x3bceac, 0xff6b6b, 0x7aa2ff, 0xd58bff];
    let (w, h) = (fb.w, fb.h);
    fb.rect(0, 0, w, h, 0x101828);
    for (i, c) in [0xff0000, 0x00ff00, 0x0000ff].into_iter().enumerate() {
        fb.rect(24 + i as i32 * 70, 24, 60, 60, c);
    }
    fb.text(w / 2 - 216, 24, 8, "HOLA RUST", 0xffffff);
    fb.rect(w - 180, 16, 164, 76, 0xb42318);
    fb.text(w - 158, 40, 4, "SALIR", 0xffffff);
    fb.text(w / 2 - 69, h - 60, 4, "TOCA", 0x98a2b3);
    println!("pintado {w}x{h}");

    let end = Instant::now() + Duration::from_secs(secs);
    let mut slot = 0usize;
    // Por dedo: activo, x, y, ultimo punto dibujado
    let mut st = [(false, 0i32, 0i32, None::<(i32, i32)>); 16];
    let (mut touches, mut points) = (0u32, 0u32);
    let (mut lo, mut hi) = ((i32::MAX, i32::MAX), (i32::MIN, i32::MIN));
    let mut why = "tiempo cumplido";
    'run: loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() { break; }
        let mut p = [PollFd { fd: touch.as_raw_fd(), events: 1, revents: 0 },
                     PollFd { fd: keys.as_raw_fd(), events: 1, revents: 0 }];
        cv(unsafe { poll(p.as_mut_ptr(), 2, left.as_millis().min(1000) as i32) })?;
        let mut b = [0u8; 16 * 64];
        if p[1].revents & 1 != 0 {
            let n = keys.read(&mut b)?;
            for e in b[..n].chunks_exact(16) {
                let (t, c) = (u16::from_le_bytes([e[8], e[9]]), u16::from_le_bytes([e[10], e[11]]));
                if t == EV_KEY && c == KEY_VOLUMEDOWN { why = "Volumen abajo"; break 'run; }
            }
        }
        if p[0].revents & 1 == 0 { continue; }
        let n = touch.read(&mut b)?;
        for e in b[..n].chunks_exact(16) {
            let (t, c) = (u16::from_le_bytes([e[8], e[9]]), u16::from_le_bytes([e[10], e[11]]));
            let v = i32::from_le_bytes([e[12], e[13], e[14], e[15]]);
            match (t, c) {
                (EV_ABS, ABS_MT_SLOT) => slot = (v.max(0) as usize).min(15),
                (EV_ABS, ABS_MT_ID) => {
                    if v >= 0 { touches += 1; }
                    st[slot].0 = v >= 0;
                    st[slot].3 = None;
                }
                // El tactil esta en vertical y la pantalla en horizontal (hwrotation=270).
                (EV_ABS, ABS_MT_X) => st[slot].2 = h - 1 - scale(v, rx, h),
                (EV_ABS, ABS_MT_Y) => st[slot].1 = scale(v, ry, w),
                (0, 0) => for i in 0..16 {
                    let (on, x, y, last) = st[i];
                    if !on || last == Some((x, y)) { continue; }
                    if x >= w - 180 && y < 92 { why = "boton SALIR"; break 'run; }
                    fb.line(last.unwrap_or((x, y)), (x, y), COL[i % COL.len()]);
                    st[i].3 = Some((x, y));
                    points += 1;
                    lo = (lo.0.min(x), lo.1.min(y));
                    hi = (hi.0.max(x), hi.1.max(y));
                },
                _ => {}
            }
        }
    }
    println!("fin: {why}; toques {touches}; puntos {points}");
    if points > 0 { println!("zona tocada {lo:?} a {hi:?}"); }
    fb.save("/data/local/tmp/pantalla.bmp")
}

fn sys(path: &str, v: &str) {
    if let Err(e) = OpenOptions::new().write(true).open(path).and_then(|mut f| f.write_all(v.as_bytes())) {
        println!("aviso: {path}: {e}");
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let r = match a.get(1).map(String::as_str) {
        Some("info") => info(),
        Some("dibujar") => {
            let secs = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(60).min(600);
            sys("/sys/power/wake_lock", WAKE);
            sys("/sys/power/state", "on");
            let r = draw(secs);
            sys("/sys/power/wake_unlock", WAKE);
            r
        }
        _ => { eprintln!("uso: pantalla info | dibujar <segundos>"); std::process::exit(2) }
    };
    if let Err(e) = r { println!("ERROR: {e}"); std::process::exit(1); }
}
