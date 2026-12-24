mod console;
mod frames;
mod policy;
mod status;
mod text;

pub use console::{output, ConsoleOut, ConsoleWriter, PanelGuard};
pub use frames::SyncFrames;
pub use policy::Policy;
pub use status::{install_panic_hook, StatusGuard};
pub use text::captured_text;

use std::io::{self, Write};

pub async fn report_cancellation(report: impl FnOnce() + Send + 'static) {
    let (finished, receiver) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        status::cancel_active();
        report();
        let _ = finished.send(());
    });
    let _ = tokio::time::timeout(std::time::Duration::from_millis(100), receiver).await;
}

#[derive(Debug)]
pub struct StderrWriter;

impl Write for StderrWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        io::stderr().lock().write_all(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        io::stderr().lock().flush()
    }
}
