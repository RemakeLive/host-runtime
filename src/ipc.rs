/// Binds the control socket so it is never reachable with looser permissions.
///
/// A socket created by `bind` takes its mode from the umask, so binding to
/// the final path and calling `chmod` afterwards leaves a window in which
/// another local user can connect. Instead the socket is bound under a
/// private temporary name, restricted to `0600`, and only then linked into
/// place. A failure at any step aborts startup rather than serving an open
/// socket. Use a private runtime directory owned by the current user.
#[cfg(unix)]
pub async fn bind_private(path: &std::path::Path) -> std::io::Result<tokio::net::UnixListener> {
    use std::os::unix::fs::PermissionsExt;

    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let mut staging = path.as_os_str().to_owned();
    staging.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let staging = std::path::PathBuf::from(staging);
    let listener = tokio::net::UnixListener::bind(&staging)?;
    let restricted = async {
        tokio::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o600)).await?;
        // Publish atomically without replacing an existing endpoint.
        tokio::fs::hard_link(&staging, path).await.map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                std::io::Error::from(std::io::ErrorKind::AddrInUse)
            } else {
                error
            }
        })
    }
    .await;
    let _ = tokio::fs::remove_file(&staging).await;
    restricted?;
    Ok(listener)
}
/// Wrap a connected Unix socket or authorized Windows named pipe.
pub async fn serve<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: S,
    host: &impl crate::Dispatch,
    limit: usize,
) -> std::io::Result<()> {
    let (read, write) = tokio::io::split(stream);
    crate::rpc::serve(tokio::io::BufReader::new(read), write, host, limit).await
}
