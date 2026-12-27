use remakelive_keyring::Entry;
use std::time::{SystemTime, UNIX_EPOCH};
#[test]
#[ignore = "requires a disposable native credential store session"]
fn synthetic_roundtrip() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let account = format!("test-{}-{nonce}", std::process::id());
    let entry = Entry::new("RemakeLive Keyring Test", &account).unwrap();
    struct Cleanup<'a>(&'a Entry);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = self.0.delete();
        }
    }
    let _cleanup = Cleanup(&entry);
    assert!(entry.get().unwrap().is_none());
    let data = [0, 255, 1, 42, 0];
    entry.set(&data).unwrap();
    assert_eq!(entry.get().unwrap().unwrap().as_slice(), data);
    let fresh = Entry::new("RemakeLive Keyring Test", &account).unwrap();
    assert_eq!(fresh.get().unwrap().unwrap().as_slice(), data);
    fresh.set_password("synthetic-🔑").unwrap();
    assert_eq!(
        fresh.get_password().unwrap().unwrap().as_str(),
        "synthetic-🔑"
    );
    entry.delete().unwrap();
    assert!(entry.get().unwrap().is_none());
    entry.delete().unwrap();
}
#[cfg(target_os = "linux")]
#[test]
#[ignore = "run only in a private empty session bus, with no keyring daemon"]
fn unavailable_store_fails_closed() {
    let e = Entry::new("RemakeLive Keyring Test", "missing-store").unwrap();
    assert!(e.get().is_err());
    assert!(e.set(b"test-only").is_err());
    assert!(e.delete().is_err());
}
