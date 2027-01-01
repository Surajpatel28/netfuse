fn main() {
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico").set("ProductName", "DownDelta").set("FileDescription", "DownDelta");
    res.compile().expect("could not embed the icon; is windres on PATH?");
}
