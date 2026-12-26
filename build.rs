fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico").set("ProductName", "NetFuse").set("FileDescription", "NetFuse");
    res.compile().expect("could not embed the icon; is windres on PATH?");
}
