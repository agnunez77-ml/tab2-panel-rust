//! Lee registros de un chip I2C desde Android: leer_i2c <bus> <chip> <desde> <hasta> (hexadecimal).
//! Solo lectura, en una unica transaccion (I2C_RDWR) para no cruzarse con el controlador.
use std::{env, fs::OpenOptions, os::fd::AsRawFd};
#[repr(C)]
struct Msg { addr: u16, flags: u16, len: u16, buf: *mut u8 }
#[repr(C)]
struct Data { msgs: *mut Msg, n: u32 }
extern "C" { fn ioctl(fd: i32, req: i32, ...) -> i32; }
fn main() {
    let a: Vec<u32> = env::args().skip(1).map(|s| u32::from_str_radix(&s, 16).expect("hexadecimal")).collect();
    let f = OpenOptions::new().read(true).write(true).open(format!("/dev/i2c-{}", a[0])).expect("bus");
    for r in a[2]..=a[3] {
        let (mut reg, mut v) = (r as u8, 0u8);
        let mut m = [Msg { addr: a[1] as u16, flags: 0, len: 1, buf: &mut reg }, Msg { addr: a[1] as u16, flags: 1, len: 1, buf: &mut v }];
        let mut d = Data { msgs: m.as_mut_ptr(), n: 2 };
        let e = unsafe { ioctl(f.as_raw_fd(), 0x707, &mut d) };
        if e < 0 { print!("{r:02x}:-- ") } else { print!("{r:02x}:{v:02x} ") }
    }
    println!();
}
