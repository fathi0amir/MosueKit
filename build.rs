fn main() {
    println!("cargo:rerun-if-changed=assets/mousekit.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon_with_id("assets/mousekit.ico", "1")
            .compile()
            .expect("could not embed the icon");
    }
}