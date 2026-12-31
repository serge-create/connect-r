fn main() {
    println!("cargo:rerun-if-changed=c/sqlite3mc_bridge.c");
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_TEST_UTILS");
    let mc_dir = sqlite3mc_src::source_dir();

    let mut build = cc::Build::new();
    build
        .file("c/sqlite3mc_bridge.c")
        .include(mc_dir)
        .define("SQLITE_HAS_CODEC", Some("1"))
        .define("SQLITE_THREADSAFE", Some("1"))
        .define("SQLITE_TEMP_STORE", Some("2"))
        .define("SQLITE_OMIT_LOAD_EXTENSION", Some("1"))
        .define("SQLITE_TRUSTED_SCHEMA", Some("0"))
        .define("SQLITE_DQS", Some("0"))
        .warnings(false);

    if std::env::var_os("CARGO_FEATURE_TEST_UTILS").is_some() {
        build.define("CONNECT_SQLITE3MC_TEST_UTILS", Some("1"));
    }

    build.compile("connect_sqlite3mc_bridge");
}
