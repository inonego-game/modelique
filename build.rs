/* BLOCK_HEADER_BEGIN =======================================================================
File    : build.rs
Updated : 2026-12-30

# Description
With the MSVC linker, has opengl32.dll loaded only when something calls it, so that the program
starts sooner. Every command pays for the start, also one that never touches the graphics card.

# Notes and constraints
Measured on Windows 11 with an RTX 3090 and an i5-13600KF: a start took 70 ms with the DLL loaded
at once. The DLL is there for the OpenGL backend of wgpu, which the program never asks for. Other
graphics DLLs stay as they are: a delayed DLL that is missing ends the program without a message at
its first call, so only one that is never called is delayed.
========================================================================= BLOCK_HEADER_END */

use std::env::var;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");

    let target = |key| var(key).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") == "windows" && target("CARGO_CFG_TARGET_ENV") == "msvc" {
        println!("cargo::rustc-link-arg-bins=/DELAYLOAD:opengl32.dll");
        println!("cargo::rustc-link-arg-bins=delayimp.lib");
    }
}
