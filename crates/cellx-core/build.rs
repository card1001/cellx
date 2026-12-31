//! Compiles `native/duck_secure.cpp` against the headers of the bundled DuckDB.

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=native/duck_secure.cpp");
    // Set by libduckdb-sys: `<source>/duckdb/src/include`.
    let include = PathBuf::from(std::env::var("DEP_DUCKDB_INCLUDE").expect("the bundled DuckDB's include directory"));
    let mut root = include.parent().and_then(|p| p.parent()).expect("the DuckDB source directory").to_path_buf();
    if !root.join("src/include/duckdb/main/config.hpp").is_file() {
        // The unpacked source is outside DuckDB's own OUT_DIR, and a CI cache
        // of `target` keeps the compiled DuckDB without it.
        root = unpack_headers();
    }
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .file("native/duck_secure.cpp")
        .include(root.join("src/include"))
        .include(root.join("third_party/mbedtls/include"))
        // As libduckdb-sys builds DuckDB itself.
        .flag_if_supported("-std=c++17")
        .flag_if_supported("/std:c++17")
        .flag_if_supported("/utf-8")
        .flag_if_supported("/bigobj")
        .flag_if_supported("-w")
        .warnings(false)
        // Linked statically: no `dllimport` on Windows.
        .define("DUCKDB_STATIC_BUILD", None);
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        build.flag("/EHsc");
    }
    build.compile("cellx_duck_secure");
}

/// The headers from libduckdb-sys's own archive, unpacked to our `OUT_DIR`.
fn unpack_headers() -> PathBuf {
    let cargo = std::env::var("CARGO").expect("CARGO");
    let out = std::process::Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--offline"])
        .output()
        .expect("cargo metadata");
    let metadata: serde_json::Value = serde_json::from_slice(&out.stdout).expect("cargo metadata output");
    let manifest = metadata["packages"]
        .as_array()
        .and_then(|all| all.iter().find(|p| p["name"] == "libduckdb-sys"))
        .and_then(|p| p["manifest_path"].as_str())
        .expect("libduckdb-sys in cargo metadata");
    let archive = Path::new(manifest).with_file_name("duckdb.tar.gz");
    let to = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let file = std::fs::File::open(&archive).expect("libduckdb-sys's duckdb.tar.gz");
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    for entry in tar.entries().expect("duckdb.tar.gz") {
        let mut entry = entry.expect("duckdb.tar.gz entry");
        let wanted = entry.path().is_ok_and(|p| {
            p.starts_with("duckdb/src/include") || p.starts_with("duckdb/third_party/mbedtls/include")
        });
        if wanted {
            entry.unpack_in(&to).expect("unpacking DuckDB's headers");
        }
    }
    to.join("duckdb")
}
