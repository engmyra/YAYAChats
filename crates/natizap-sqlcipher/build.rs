//! fix593: builds SQLCipher on its LibTomCrypt provider, no OpenSSL.
//!
//! This lived in natizap-backup (fix558b), but a build script's link
//! search path reaches only that crate's dependents. rusqlite's
//! `sqlcipher` feature turns on libsqlite3-sys's, so every binary that
//! links libsqlite3-sys -- through whatsapp-rust's SQLite store as much
//! as through rusqlite -- asks the linker for `sqlcipher.lib`, and test
//! binaries with no natizap-backup in their graph (natizap-extras,
//! natizap-contacts) failed LNK1181 cannot open input file. As its own
//! crate depended on by natizap-protocol (the whatsapp-rust path) and
//! natizap-backup (the rusqlite-only path), the search path reaches
//! every binary that needs the library.
//!
//! `bundled-sqlcipher-vendored-openssl` (fix555) builds OpenSSL with NMAKE
//! and Perl, which fails on Boss's Windows. Instead rusqlite's `sqlcipher`
//! feature only asks the linker for a `sqlcipher` library, and this script
//! compiles sqlcipher-src's SQLCipher + LibTomCrypt sources into that static
//! library. SQLCipher 4's on-disk format is provider independent, so a
//! database written under OpenSSL opens unchanged. Sources are copied into
//! OUT_DIR first so deep CARGO_HOME paths stay under Windows MAX_PATH.

use std::path::{Path, PathBuf};

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("create the SQLCipher source copy directory");
    for entry in std::fs::read_dir(from).expect("read the sqlcipher-src source directory") {
        let entry = entry.expect("read a sqlcipher-src directory entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("stat a sqlcipher-src entry").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy a sqlcipher-src file");
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let dir = out_dir.join("src");
    copy_tree(sqlcipher_src::source_dir(), &dir);
    let include = dir.join(sqlcipher_src::LIBTOMCRYPT_INCLUDE_DIR);

    let mut ltc = cc::Build::new();
    ltc.include(&include)
        .define("LTC_SOURCE", None)
        .warnings(false)
        .cargo_metadata(false);
    for source in sqlcipher_src::LIBTOMCRYPT_SOURCES {
        ltc.file(dir.join(source));
    }
    let ltc_objects = ltc.compile_intermediates();

    let mut sqlcipher = cc::Build::new();
    sqlcipher
        .file(dir.join(sqlcipher_src::SOURCE_FILE))
        .include(&dir)
        .include(&include)
        .define("SQLITE_CORE", None)
        .define("SQLITE_THREADSAFE", "1")
        .define("SQLITE_DEFAULT_FOREIGN_KEYS", "1")
        .define("SQLITE_ENABLE_COLUMN_METADATA", None)
        .define("SQLITE_ENABLE_DBSTAT_VTAB", None)
        .define("SQLITE_ENABLE_FTS3", None)
        .define("SQLITE_ENABLE_FTS3_PARENTHESIS", None)
        .define("SQLITE_ENABLE_FTS5", None)
        .define("SQLITE_ENABLE_JSON1", None)
        .define("SQLITE_ENABLE_RTREE", None)
        .define("SQLITE_ENABLE_STAT4", None)
        .define("SQLITE_SOUNDEX", None)
        .define("SQLITE_USE_URI", None)
        .define("SQLITE_HAS_CODEC", None)
        .define("SQLCIPHER_CRYPTO_LIBTOMCRYPT", None)
        .define("SQLITE_TEMP_STORE", "2")
        .define("SQLITE_EXTRA_INIT", "sqlcipher_extra_init")
        .define("SQLITE_EXTRA_SHUTDOWN", "sqlcipher_extra_shutdown")
        .define("HAVE_STDINT_H", "1")
        .objects(ltc_objects)
        .warnings(false)
        .cargo_metadata(false);
    sqlcipher.compile("sqlcipher");
    println!("cargo:rustc-link-search=native={}", out_dir.display());
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        println!("cargo:rustc-link-lib=advapi32");
    }
}
