fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=assets/app-icon.ico");
        println!("cargo:rerun-if-changed=assets/connect-r.manifest");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app-icon.ico");
        res.set("ProductName", "Коннект-Р");
        res.set("FileDescription", "Коннект-Р — быстрый клиент 1С-Коннект");
        res.set("OriginalFilename", "connect-r.exe");
        res.set("InternalName", "connect-r");
        res.set("CompanyName", "Коннект-Р Contributors");
        res.set("LegalCopyright", "Copyright (c) 2026 Коннект-Р (GPL-3.0-only)");
        res.set_manifest_file("assets/connect-r.manifest");
        res.compile().expect("Failed to compile Windows resources");
    }
}
