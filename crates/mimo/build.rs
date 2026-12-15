fn main() {
    println!("cargo:rerun-if-changed=../../resources/icon.ico");
    println!("cargo:rerun-if-changed=../../resources/mimo.manifest");
    winresource::WindowsResource::new()
        .set_icon("../../resources/icon.ico")
        .set("ProductName", "听稿")
        .set("FileDescription", "听稿")
        .set_manifest_file("../../resources/mimo.manifest")
        .compile()
        .expect("Windows 资源编译失败");
}
