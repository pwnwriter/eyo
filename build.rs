//! Link eyo as a fixed-address executable: with nothing for the dynamic
//! loader to relocate at startup, every run (and every prompt hook) starts
//! about half a millisecond sooner.
fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("linux") && std::env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo:rustc-link-arg-bins=-no-pie");
    }
}
