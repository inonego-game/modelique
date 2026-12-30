/* BLOCK_HEADER_BEGIN =======================================================================
파일명 : main.rs
수정일 : 2026-12-30

# 설명
Entry of the program. The first word names the section that does the work.

# 특이사항, 제약사항
No section has been moved in yet, so each one only says so and ends with exit code 2.
========================================================================= BLOCK_HEADER_END */

use std::process::ExitCode;

const HELP: &str = "\
modelique <section> <command>

  make        make something new
  mesh        change a mesh by hand
  weathering  let years of use and weather pass

No section works yet.";

fn main() -> ExitCode {
    let section = std::env::args().nth(1);

    match section.as_deref() {
        None | Some("help" | "--help" | "-h") => {
            println!("{HELP}");
            ExitCode::SUCCESS
        }
        Some(name @ ("make" | "mesh" | "weathering")) => {
            eprintln!("{name} has not been moved in yet");
            ExitCode::from(2)
        }
        Some(name) => {
            eprintln!("there is no section \"{name}\"\n\n{HELP}");
            ExitCode::from(2)
        }
    }
}
