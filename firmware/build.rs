fn main() {
    // esp-hal generates its linker scripts; linkall.x must come last.
    println!("cargo:rustc-link-arg=-Tlinkall.x");
}
