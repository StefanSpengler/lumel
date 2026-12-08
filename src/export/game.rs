//! Running as a game made by `lumel export`: `main` finds the pack before
//! anything else and mounts it (`lumel::assets`), and this takes over.
//! With no arguments the start scene opens in a window titled with the
//! game's name; the window leaves out every dev tool when a pack is
//! mounted (`window.rs`: debug keys, recording, screenshots, live reload,
//! the stats title). `--version` prints the name and version; `--test RUN`
//! plays a play script against the packed game without a window, as
//! `lumel play` does, so a build can be checked on the machine it ships to.
//! Nothing else is accepted.
//!
//! The .exe is a GUI program (no console flashes up when a player starts
//! it), so an error goes to stderr only if something reads it (a terminal
//! that redirects, a test); otherwise it is a message box. `--version` and
//! `--test` started from a terminal write into that terminal.

use crate::cli::{Cli, Command};
use crate::Failure;
use lumel::assets::pack::Pack;

/// Runs the game in `pack` with the program's arguments, then exits.
pub fn main(pack: &'static Pack) -> ! {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let title = &pack.meta.name;
    let start = Some(pack.meta.start.clone());
    let cli = match words[..] {
        [] => Cli { command: Command::Window, scene_file: start, ..Cli::default() },
        ["--version"] => {
            console();
            match pack.meta.version.as_str() {
                "" => println!("{title}"),
                v => println!("{title} {v}"),
            }
            std::process::exit(0)
        }
        ["--test", script] => {
            console();
            Cli { command: Command::Play { script: script.to_string() }, scene_file: start, ..Cli::default() }
        }
        _ => fail(title, &format!("{title} takes no arguments but --version (got '{}')", args.join(" ")), 2),
    };
    match crate::run(&cli) {
        Ok(()) => std::process::exit(0),
        Err(Failure::Usage(e)) => fail(title, &e, 2),
        Err(Failure::Runtime(e)) => fail(title, &e, 1),
    }
}

/// Says `message` where the player sees it, then exits with `code`.
pub fn fail(title: &str, message: &str, code: i32) -> ! {
    #[cfg(windows)]
    if !has(lumel::sys::win32::STD_ERROR_HANDLE) {
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (text, caption) = (wide(message), wide(title));
        // SAFETY: both are NUL-terminated wide strings that live through the call; no owner window.
        unsafe {
            lumel::sys::win32::MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                caption.as_ptr(),
                lumel::sys::win32::MB_ICONERROR,
            )
        };
        std::process::exit(code);
    }
    eprintln!("error: {message}");
    std::process::exit(code)
}

/// Whether the standard handle `which` goes somewhere.
#[cfg(windows)]
fn has(which: u32) -> bool {
    // SAFETY: no arguments to get wrong; the handle is only compared.
    let handle = unsafe { lumel::sys::win32::GetStdHandle(which) };
    !handle.is_null() && handle as isize != -1
}

/// Writes go to the terminal that started the game, if nothing else takes them.
fn console() {
    #[cfg(windows)]
    if !has(lumel::sys::win32::STD_OUTPUT_HANDLE) {
        // SAFETY: a plain call; it fails harmlessly when there is no terminal.
        unsafe { lumel::sys::win32::AttachConsole(lumel::sys::win32::ATTACH_PARENT_PROCESS) };
    }
}
