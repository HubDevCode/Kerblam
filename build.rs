fn main() {
    // Su Android OpenH264 (C++) ha bisogno di libc++: la si collega
    // staticamente, così l'APK non deve portare libc++_shared.so.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-lib=static=c++_static");
        println!("cargo:rustc-link-lib=static=c++abi");
        // Pagine da 16 KB (Android 15+).
        println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
    }
}
