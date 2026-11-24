//! Release builds embed the web client's `web/dist` (src/web.rs). rust-embed
//! watches the files it embedded, but not a folder that was missing, so a
//! release build made before the client was built would keep lacking it:
//! watch the folder itself. Debug builds read it from disk, so they don't.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo:rerun-if-changed=../../web/dist");
    }
}
