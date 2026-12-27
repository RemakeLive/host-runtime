#![cfg(all(feature = "ipc", unix))]
#[tokio::test]
async fn concurrent_binds_preserve_the_first_listener() {
    use remakelive_host::ipc::bind_private;
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("host-socket-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("ipc");
    let (a, b) = tokio::join!(bind_private(&path), bind_private(&path));
    let (listener, error) = match (a, b) {
        (Ok(listener), Err(error)) | (Err(error), Ok(listener)) => (listener, error),
        _ => panic!("expected one owner"),
    };
    assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse);
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let entries: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(
        entries.as_slice(),
        std::slice::from_ref(&path),
        "only the final socket remains"
    );
    let _client = tokio::net::UnixStream::connect(&path).await.unwrap();
    listener.accept().await.unwrap();
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
