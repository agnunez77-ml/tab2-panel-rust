// Si no existe src/casa.rs (tus datos, que no se suben), se parte del ejemplo.
fn main() {
    let casa = std::path::Path::new("src/casa.rs");
    if !casa.exists() {
        std::fs::copy("src/casa.ejemplo.rs", casa).expect("no se pudo copiar casa.ejemplo.rs");
        println!("cargo:warning=Se creo src/casa.rs desde el ejemplo: completalo con tus datos.");
    }
    println!("cargo:rerun-if-changed=src/casa.rs");
    println!("cargo:rerun-if-changed=src/casa.ejemplo.rs");
}
