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

/// The UUID the linker gave the image that holds this code. A library cannot
/// read it through `_mh_execute_header`, which only executables define.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
#[allow(
    deprecated,
    reason = "libc prefers another crate for this one stable struct"
)]
pub fn linked_id() -> Option<&'static [u8]> {
    const LC_UUID: u32 = 0x1b;

    let header = loaded()?.dli_fbase.cast::<libc::mach_header_64>();
    // SAFETY: the loader maps an image's header with its load commands right
    // after it, `ncmds` of them, each `cmdsize` bytes long and aligned for
    // `load_command`. This image stays loaded while its code runs.
    unsafe {
        let mut command = header.add(1).cast::<libc::load_command>();
        for _ in 0..(*header).ncmds {
            let size = (*command).cmdsize as usize;
            if (*command).cmd == LC_UUID {
                let id = command.add(1).cast::<u8>();
                let length = size - size_of::<libc::load_command>();
                return Some(std::slice::from_raw_parts(id, length));
            }
            command = command.byte_add(size);
        }
    }
    None
}

/// What the loader knows about the image that holds this code.
#[cfg(unix)]
#[allow(unsafe_code)]
fn loaded() -> Option<libc::Dl_info> {
    let mut info = std::mem::MaybeUninit::<libc::Dl_info>::zeroed();
    // SAFETY: the address is a function in this image, and `info` is valid
    // for writes. A nonzero result means `info` was filled in.
    unsafe {
        (libc::dladdr(
            (loaded as fn() -> Option<libc::Dl_info>) as *const _,
            info.as_mut_ptr(),
        ) != 0)
            .then(|| info.assume_init())
    }
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn image() -> Option<PathBuf> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;

    let name = loaded()?.dli_fname;
    if name.is_null() {
        return None;
    }
    // SAFETY: a name from the loader is a string it keeps while this image is
    // loaded.
    let name = OsStr::from_bytes(unsafe { CStr::from_ptr(name) }.to_bytes());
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
