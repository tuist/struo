//! `struo-toolchain-guard`
//!
//! ```text
//! struo-toolchain-guard version
//! struo-toolchain-guard measure <manifest>
//! struo-toolchain-guard survey <manifest>
//! struo-toolchain-guard digest <request>
//! struo-toolchain-guard run <manifest> <marker> <output-root> -- <command>...
//! ```
//!
//! `measure` prints every candidate of every root with its evidence
//! digest as JSON. `survey` prints the same without digests, and `digest`
//! hashes only the installations its request names, a JSON list of
//! `{"real": <path>, "entries": [...]}`, printing their digests in order, so
//! a caller can choose an installation before paying to hash it. `run` exits with the command's status, or writes
//! `<marker>` and exits with the reserved status when the guard decides the
//! outcome. Relative output paths in the manifest resolve against
//! `<output-root>`.

use std::path::Path;
use std::process::ExitCode;

use struo_toolchain_guard::{
    measure, root_digest, run, survey, DigestRequest, Manifest, Marker, MarkerCode, PROTOCOL,
    RESERVED_STATUS,
};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["version"] => {
            println!("{PROTOCOL}");
            ExitCode::SUCCESS
        }
        ["measure", manifest] => match read_manifest(Path::new(manifest)).and_then(|manifest| {
            let measured = measure(&manifest.roots).map_err(|error| error.to_string())?;
            serde_json::to_string_pretty(&measured).map_err(|error| error.to_string())
        }) {
            Ok(json) => {
                println!("{json}");
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("struo-toolchain-guard: {message}");
                ExitCode::FAILURE
            }
        },
        ["survey", manifest] => print_json(
            read_manifest(Path::new(manifest))
                .and_then(|manifest| survey(&manifest.roots).map_err(|error| error.to_string())),
        ),
        ["digest", request] => {
            print_json(read_digest_request(Path::new(request)).and_then(|request| {
                request
                    .iter()
                    .map(|install| {
                        root_digest(&install.real, &install.entries).map_err(|error| {
                            format!("digesting `{}`: {error}", install.real.display())
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()
            }))
        }
        ["run", manifest, marker, output_root, "--", ..] => {
            let marker = Path::new(marker);
            let outcome = read_manifest(Path::new(manifest))
                .map_err(|message| Marker {
                    protocol: PROTOCOL,
                    code: MarkerCode::ToolchainGuardError,
                    message,
                    roots: Vec::new(),
                    outputs: Vec::new(),
                })
                .and_then(|manifest| run(&manifest, Path::new(output_root), &args[5..]));
            match outcome {
                Ok(code) => ExitCode::from(u8::try_from(code & 0xff).unwrap_or(1)),
                Err(found) => {
                    eprintln!(
                        "struo-toolchain-guard: {}: {}",
                        found.code.as_str(),
                        found.message
                    );
                    if let Err(error) = found.write(marker) {
                        eprintln!(
                            "struo-toolchain-guard: writing `{}`: {error}",
                            marker.display()
                        );
                    }
                    ExitCode::from(u8::try_from(RESERVED_STATUS).unwrap_or(1))
                }
            }
        }
        _ => {
            eprintln!(
                "usage: struo-toolchain-guard version | measure <manifest> | survey <manifest> | digest <request> | run <manifest> <marker> <output-root> -- <command>..."
            );
            ExitCode::from(2)
        }
    }
}

fn print_json<T: serde::Serialize>(value: Result<T, String>) -> ExitCode {
    match value.and_then(|value| serde_json::to_string(&value).map_err(|error| error.to_string())) {
        Ok(json) => {
            println!("{json}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("struo-toolchain-guard: {message}");
            ExitCode::FAILURE
        }
    }
}

fn read_digest_request(path: &Path) -> Result<Vec<DigestRequest>, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("reading `{}`: {error}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("parsing `{}`: {error}", path.display()))
}

fn read_manifest(path: &Path) -> Result<Manifest, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("reading `{}`: {error}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("parsing `{}`: {error}", path.display()))
}
