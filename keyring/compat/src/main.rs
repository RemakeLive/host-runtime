//! Compatibility probe for synthetic, unique entries only. This fixture is not
//! part of the production workspace and never reads existing user credentials.
use keyring_core::api::CredentialStoreApi as _;
use remakelive_keyring::Entry;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    let service = "RemakeLive Keyring Interop";
    let account = format!(
        "synthetic-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    #[cfg(target_os = "linux")]
    let store = dbus_secret_service_keyring_store::Store::new().unwrap();
    #[cfg(windows)]
    let store = windows_native_keyring_store::Store::new().unwrap();
    #[cfg(target_os = "macos")]
    let store = apple_native_keyring_store::keychain::Store::new().unwrap();
    let old = store.build(service, &account, None).unwrap();
    let new = Entry::new(service, &account).unwrap();
    struct Cleanup<'a>(&'a Entry);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = self.0.delete();
        }
    }
    let _cleanup = Cleanup(&new);
    assert!(new.get().unwrap().is_none());
    old.set_password("old-🔑").unwrap();
    assert_eq!(new.get_password().unwrap().unwrap().as_str(), "old-🔑");
    new.set_password("new-🔑").unwrap();
    assert_eq!(old.get_password().unwrap(), "new-🔑");
    old.set_secret(&[255, 0, 42]).unwrap();
    assert_eq!(new.get().unwrap().unwrap().as_slice(), &[255, 0, 42]);
    new.set(&[0, 255, 17]).unwrap();
    assert_eq!(old.get_secret().unwrap(), [0, 255, 17]);
    new.delete().unwrap();
    assert!(matches!(
        old.get_secret(),
        Err(keyring_core::Error::NoEntry)
    ));
    old.set_password("remove-me").unwrap();
    old.delete_credential().unwrap();
    assert!(new.get().unwrap().is_none());
    println!("Legacy/native compatibility passed in both directions.");
}
