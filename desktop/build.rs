fn main() {
    println!("cargo:rerun-if-changed=assets/Campfire.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new().set_icon("assets/Campfire.ico").compile().expect("embed Campfire application icon");
}
