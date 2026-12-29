//! Gives the Windows program its icon and name.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/icons/sc-aio.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("../../assets/icons/sc-aio.ico")
            .set("FileDescription", "SC All-In-One")
            .set("ProductName", "SC All-In-One")
            .compile()
            .expect("the program's icon could not be added");
    }
}
