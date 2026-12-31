fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=../assets/branding/icon.ico");
    winresource::WindowsResource::new()
        .set_icon("../assets/branding/icon.ico")
        .set("ProductName", "Luma")
        .set("FileDescription", "Luma Launcher")
        .set("OriginalFilename", "Luma.exe")
        .compile()
}
