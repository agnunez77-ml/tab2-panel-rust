//! Prueba minima: confirma que la std de Rust funciona sobre el kernel 3.0.31
//! de la Galaxy Tab 2 (GT-P3110). Solo lee; no modifica nada y termina sola.
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn check(name: &str, r: io::Result<String>) -> bool {
    match r {
        Ok(v) => { println!("OK    {name}: {v}"); true }
        Err(e) => { println!("FALLA {name}: {e}"); false }
    }
}

fn read(path: &str) -> io::Result<String> {
    Ok(fs::read_to_string(path)?.trim().to_string())
}

fn tcp() -> io::Result<String> {
    let l = TcpListener::bind("127.0.0.1:0")?;
    let addr = l.local_addr()?;
    let client = thread::spawn(move || -> io::Result<String> {
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut out = String::new();
        s.read_to_string(&mut out)?;
        Ok(out)
    });
    l.accept()?.0.write_all(b"hola")?;
    let got = client.join().map_err(|_| io::Error::other("panico en el hilo"))??;
    if got == "hola" { Ok(format!("eco correcto en {addr}")) }
    else { Err(io::Error::other(format!("se recibio {got:?}"))) }
}

fn main() {
    let mut ok = true;
    ok &= check("kernel", read("/proc/sys/kernel/osrelease"));
    ok &= check("hora UTC (epoch)", SystemTime::now().duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string()).map_err(io::Error::other));
    let t = Instant::now();
    thread::sleep(Duration::from_millis(100));
    let ms = t.elapsed().as_millis();
    ok &= check("reloj monotonico", if (100..500).contains(&ms) { Ok(format!("100 ms -> {ms} ms")) }
        else { Err(io::Error::other(format!("{ms} ms"))) });
    let m: HashMap<u32, u32> = (0..1000).map(|i| (i, i * i)).collect();
    ok &= check("HashMap (aleatorio)", if m[&999] == 998001 { Ok("1000 entradas".into()) }
        else { Err(io::Error::other("valor incorrecto")) });
    ok &= check("CPUs", thread::available_parallelism().map(|n| n.to_string()));
    ok &= check("hilos + TCP local", tcp());
    println!("--- hardware (informativo, depende de permisos)");
    check("pantalla", read("/sys/class/graphics/fb0/virtual_size"));
    check("abrir fb0 en lectura", File::open("/dev/graphics/fb0").map(|_| "permitido".into()));
    check("abrir tactil event0", File::open("/dev/input/event0").map(|_| "permitido".into()));
    println!("RESULTADO: {}", if ok { "PASA" } else { "NO PASA" });
    std::process::exit(if ok { 0 } else { 1 });
}