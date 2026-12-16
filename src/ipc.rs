/// Binds the control socket so it is never reachable with looser permissions.
///
/// A socket created by `bind` takes its mode from the umask, so binding to
/// the final path and calling `chmod` afterwards leaves a window in which
/// another local user can connect. Instead the socket is bound under a
/// private temporary name, restricted to `0600`, and only then renamed into
/// place. A failure at any step aborts startup rather than serving an open
/// socket.
#[cfg(unix)]
pub async fn bind_private(path: &std::path::Path) -> std::io::Result<tokio::net::UnixListener> {
    use std::os::unix::fs::PermissionsExt;

    let mut staging = path.as_os_str().to_owned();
    staging.push(format!(".{}.tmp", std::process::id()));
    let staging = std::path::PathBuf::from(staging);
    let _ = tokio::fs::remove_file(&staging).await;
    let listener = tokio::net::UnixListener::bind(&staging)?;
    let restricted = async {
        tokio::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o600)).await?;
        // `rename` over an existing socket would silently replace a foreign
        // owner, so keep the `AddrInUse` contract of a direct bind.
        if tokio::fs::try_exists(path).await.unwrap_or(false) {
            return Err(std::io::Error::from(std::io::ErrorKind::AddrInUse));
        }
        tokio::fs::rename(&staging, path).await
    }
    .await;
    if let Err(error) = restricted {
        let _ = tokio::fs::remove_file(&staging).await;
        return Err(error);
    }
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
