fn main() {
    println!("cargo:rerun-if-changed=c/sqlite3mc_bridge.c");
    let mc_dir = sqlite3mc_src::source_dir();

    let mut build = cc::Build::new();
    build
        .file("c/sqlite3mc_bridge.c")
        .include(mc_dir)
        .define("SQLITE_HAS_CODEC", Some("1"))
        .define("SQLITE_THREADSAFE", Some("1"))
        .define("SQLITE_TEMP_STORE", Some("2"))
        .define("SQLITE_OMIT_LOAD_EXTENSION", Some("1"))
        .warnings(false);

    build.compile("connect_sqlite3mc_bridge");
}
