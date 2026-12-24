//! Which files hold Struo's code, for code that may run inside another
//! program.
//!
//! The command line is its own executable, so the running executable
//! identifies the Struo build and can be started again as a helper. A library
//! loaded by another program has neither property: the running executable is
//! the host's.

use std::fs::File;
use std::io;
use std::path::PathBuf;
use std::sync::OnceLock;

static EMBEDDED: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Declare that another program hosts this code. Call it before any other
/// Struo work; later calls do nothing.
pub fn embed() {
    EMBEDDED.get_or_init(image);
}

/// The file that holds this build of Struo: its library when a program
/// embeds it, else the running executable.
pub fn code() -> io::Result<PathBuf> {
    match EMBEDDED.get() {
        None => std::env::current_exe(),
        Some(image) => image.clone().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "cannot find the library that holds Struo",
            )
        }),
    }
}

/// Open the file that holds this build of Struo, even if a rebuild or an
/// upgrade has replaced the running executable since it started.
pub fn open_code() -> io::Result<File> {
    if cfg!(target_os = "linux") && EMBEDDED.get().is_none() {
        return File::open("/proc/self/exe");
    }
    File::open(code()?)
}

/// The `struo` executable, to start again as a helper process. Fails when a
/// program embeds Struo, because the running executable is that program.
pub fn helper() -> io::Result<PathBuf> {
    if EMBEDDED.get().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this needs a helper process that only the struo command line provides",
        ));
    }
    std::env::current_exe()
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn image() -> Option<PathBuf> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;

    let mut info = std::mem::MaybeUninit::<libc::Dl_info>::zeroed();
    // SAFETY: the address is a function in this image, and `info` is valid
    // for writes. A nonzero result means `info` was filled in, and its name
    // then points to a string the loader keeps while this image is loaded.
    let name = unsafe {
        if libc::dladdr(
            (image as fn() -> Option<PathBuf>) as *const _,
            info.as_mut_ptr(),
        ) == 0
        {
            return None;
        }
        let name = info.assume_init().dli_fname;
        if name.is_null() {
            return None;
        }
        OsStr::from_bytes(CStr::from_ptr(name).to_bytes())
    };
    // The loader names a program by its first argument, which need not be a
    // path, or may be relative to a directory the program has since left.
    let program = std::env::args_os()
        .next()
        .is_some_and(|first| first == name);
    if program || !name.as_bytes().contains(&b'/') {
        std::env::current_exe().ok()
    } else {
        std::fs::canonicalize(name).ok()
    }
}

#[cfg(not(unix))]
fn image() -> Option<PathBuf> {
    None
}
