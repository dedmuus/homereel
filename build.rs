/// Loaded on first use instead of at start, so the app can first say where they are.
const GSTREAMER: [&str; 8] = [
    "gio-2.0-0",
    "glib-2.0-0",
    "gobject-2.0-0",
    "gstapp-1.0-0",
    "gstbase-1.0-0",
    "gstd3d12-1.0-0",
    "gstreamer-1.0-0",
    "gstvideo-1.0-0",
];

fn main() {
    for dll in GSTREAMER {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}.dll");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    slint_build::compile("ui/main.slint").expect("the interface has an error");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=assets/icons/app.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/icons/app.ico")
        .set_manifest_file("app.manifest")
        .compile()
        .expect("could not embed the icon and manifest");
}
