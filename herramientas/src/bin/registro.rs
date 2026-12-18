//! Lee (o borra, con `borrar`) el registro que deja el kernel propio en
//! memoria. Mapea solo esos 64 KB: leer otra direccion fisica puede colgar Linux.
use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

extern "C" { fn mmap(a: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8; }

fn main() {
    let f = OpenOptions::new().read(true).write(true).custom_flags(0x101000).open("/dev/mem").expect("/dev/mem");
    let p = unsafe { mmap(std::ptr::null_mut(), 0x10000, 3, 1, f.as_raw_fd(), 0xBF60_0000) };
    assert!(p as isize != -1, "mmap: {}", std::io::Error::last_os_error());
    let w = |i: usize| unsafe { (p as *const u32).add(i).read_volatile() };
    if std::env::args().nth(1).as_deref() == Some("borrar") {
        unsafe { (p as *mut u32).write_volatile(0) };
        println!("borrado");
        return;
    }
    if w(0) != 0x3242_4154 || w(1) != 0x3147_4F4C { println!("SIN REGISTRO"); return; }
    let n = (w(2) as usize).min(0xF000);
    let b: Vec<u8> = (0..n).map(|i| unsafe { p.add(16 + i).read_volatile() }).collect();
    println!("--- registro ({n} bytes)\n{}--- fin", String::from_utf8_lossy(&b));
}
