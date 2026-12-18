//! Red, clave y direccion de HA. Por ahora viven solo en memoria: sobreviven a
//! un reinicio, pero no a un apagado. Nunca se escriben en el registro.
const BASE: usize = 0xBF62_0000;
const N: usize = core::mem::size_of::<Conf>();

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Conf { pub ssid: [u8; 32], pub pass: [u8; 64], pub host: [u8; 64], pub lens: [u8; 4] }

impl Conf {
    pub const fn new() -> Conf { Conf { ssid: [0; 32], pass: [0; 64], host: [0; 64], lens: [0; 4] } }
    pub fn ssid(&self) -> &[u8] { &self.ssid[..self.lens[0] as usize] }
    pub fn pass(&self) -> &[u8] { &self.pass[..self.lens[1] as usize] }
    pub fn host(&self) -> &[u8] { &self.host[..self.lens[2] as usize] }
    fn bytes(&self) -> [u8; N] { unsafe { core::mem::transmute_copy(self) } }

    pub fn save(&self) {
        let mut sum = 0x5461_6232u32;
        for (i, b) in self.bytes().iter().enumerate() {
            unsafe { ((BASE + 4 + i) as *mut u8).write_volatile(*b) };
            sum = sum.rotate_left(5) ^ *b as u32;
        }
        crate::io::wr(BASE, sum);
    }
    pub fn load() -> Option<Conf> {
        let mut sum = 0x5461_6232u32;
        let mut b = [0u8; N];
        for (i, v) in b.iter_mut().enumerate() {
            *v = unsafe { ((BASE + 4 + i) as *const u8).read_volatile() };
            sum = sum.rotate_left(5) ^ *v as u32;
        }
        if sum != crate::io::rd(BASE) { return None; }
        let c: Conf = unsafe { core::mem::transmute_copy(&b) };
        if c.lens[0] == 0 || c.lens[0] > 32 || c.lens[1] < 8 || c.lens[1] > 63 || c.lens[2] > 64 { return None; }
        Some(c)
    }
}
