/* BLOCK_HEADER_BEGIN =======================================================================
File    : build.rs
Updated : 2026-12-30

# Description
Builds the C sources of MikkTSpace under vendor/.

# Notes and constraints
NDEBUG is not defined: should an assert of the library ever fail, the program stops instead of
going on with broken memory.
========================================================================= BLOCK_HEADER_END */

fn main() {
    println!("cargo:rerun-if-changed=vendor");

    cc::Build::new()
        .file("vendor/mikktspace.c")
        .include("vendor")
        // The sources are not ours to change.
        .warnings(false)
        .compile("mikktspace");
}
