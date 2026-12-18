//! Corre la misma pizarra y los mismos drivers del kernel, pero sobre Linux,
//! accediendo al hardware por /dev/mem. Requiere root, la interfaz de Android
//! detenida y el driver melfas_ts desvinculado. Hasta reiniciar, Android puede
//! quedar sin tactil.
#[path = "../../../kernel/src/app.rs"]
mod app;
#[path = "../../../kernel/src/draw.rs"]
mod draw;
#[path = "../../../kernel/src/hw.rs"]
mod hw;

use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

extern "C" {
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn ioctl(fd: i32, req: i32, ...) -> i32;
}

mod io {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    pub const PAGES: [usize; 6] = [0x4A30_4000, 0x4A31_0000, 0x4A31_E000, 0x4805_5000,
                                   0x4805_B000, 0x4A10_0000];
    pub static MAP: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];
    fn at(a: usize) -> usize {
        let i = PAGES.iter().position(|p| *p == a & !0xfff).expect("direccion no prevista");
        MAP[i].load(Relaxed) + (a & 0xfff)
    }
    pub fn rd(a: usize) -> u32 { unsafe { (at(a) as *const u32).read_volatile() } }
    pub fn wr(a: usize, v: u32) { unsafe { (at(a) as *mut u32).write_volatile(v) } }
    pub fn wr16(a: usize, v: u16) { unsafe { (at(a) as *mut u16).write_volatile(v) } }
    pub fn ticks() -> u32 { rd(0x4A30_4010) }
}

/// Sobre Linux la memoria y los errores los maneja el.
mod plat {
    pub fn cache_is_on() -> bool { false }
    pub fn cache_on() -> Result<(), &'static [u8]> { Err(b"SOLO EN EL KERNEL PROPIO") }
    pub fn fail() {}
    pub fn note(n: &[u8], v: u32) { println!("{}={v}", String::from_utf8_lossy(n)); }
}

fn map(fd: i32, len: usize, off: usize) -> *mut u8 {
    let p = unsafe { mmap(std::ptr::null_mut(), len, 3, 1, fd, off as i64) };
    assert!(p as isize != -1, "mmap {off:#x}: {}", std::io::Error::last_os_error());
    p
}

fn main() {
    if std::path::Path::new("/sys/bus/i2c/drivers/melfas_ts/3-0048").exists() {
        eprintln!("ABORTA: el driver melfas_ts sigue vinculado");
        std::process::exit(1);
    }
    let secs = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(30);
    // 0x101000 = O_SYNC en ARM: accesos sin cache.
    let mem = OpenOptions::new().read(true).write(true).custom_flags(0x101000).open("/dev/mem").expect("/dev/mem");
    for (p, m) in io::PAGES.iter().zip(&io::MAP) {
        m.store(map(mem.as_raw_fd(), 4096, *p) as usize, std::sync::atomic::Ordering::Relaxed);
    }
    let fb = OpenOptions::new().read(true).write(true).open("/dev/graphics/fb0").expect("fb0");
    let mut var = [0u32; 40];
    unsafe {
        assert!(ioctl(fb.as_raw_fd(), 0x4600, var.as_mut_ptr()) == 0);
        assert!(var[0] == 1024 && var[1] == 600 && var[6] == 32 && var[4] == 0 && var[5] == 0);
        ioctl(fb.as_raw_fd(), 0x4611, 0);
        ioctl(fb.as_raw_fd(), 0x4601, var.as_mut_ptr());
    }
    let px = map(fb.as_raw_fd(), 1024 * 600 * 4, 0);
    let mut s = unsafe { draw::Screen::new(px as *mut u32) };
    println!("inicia");
    app::run(&mut s, secs);
    hw::touch_release();
    let shot = unsafe { std::slice::from_raw_parts(px, 1024 * 600 * 4) };
    std::fs::write("/data/local/tmp/pizarra.raw", shot).expect("captura");
    println!("fin de la prueba");
}
