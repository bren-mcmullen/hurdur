#[cfg(unix)]
mod unix;

#[cfg(unix)]
pub(crate) use unix::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::wait_for_child;

#[cfg(not(target_os = "linux"))]
pub(crate) use wait_for_child_blocking as wait_for_child;

pub(crate) async fn wait_for_child_blocking(
    mut child: Box<dyn portable_pty::Child + Send + Sync>,
) -> std::io::Result<portable_pty::ExitStatus> {
    tokio::task::spawn_blocking(move || child.wait())
        .await
        .map_err(std::io::Error::other)?
}
