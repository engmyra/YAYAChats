//! SQLCipher, compiled by this crate's build script on its LibTomCrypt
//! provider (no OpenSSL), for rusqlite's `sqlcipher` feature.
//!
//! There is no Rust API: depending on this crate is what puts the built
//! `sqlcipher` static library on the linker's search path. Every crate
//! whose graph links libsqlite3-sys needs that -- through
//! whatsapp-rust's SQLite store (`natizap-protocol`) or through rusqlite
//! alone (`natizap-backup`) -- or its test binary fails to link with
//! LNK1181 cannot open input file 'sqlcipher.lib' (fix593).
