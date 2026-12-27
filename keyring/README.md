# Native credential storage (experimental)

A small OS adapter. Linux uses the installed libsecret/GLib shared libraries; Windows uses Credential Manager; macOS uses Security.framework. No encryption implementation, plaintext fallback, or globally replaceable store. Call blocking operations off the UI thread. A locked/ambiguous/unavailable store is not treated as an empty store.

```rust
let entry = remakelive_keyring::Entry::new("Example App", "account-id")?;
entry.set_password("synthetic-secret")?;
let secret = entry.get_password()?;
entry.delete()?;
```

Raw bytes use `set/get`; text uses `set_password/get_password`. Returned values zeroize their Rust buffers on drop. OS libraries own their own allocations. Preserve the old cloud-client service/account identity: Linux attributes `service` and `username`, Windows target `account.service` and UTF-16LE passwords, macOS user-default keychain generic-password service/account. Linux requires system libsecret (not another Rust D-Bus stack); Windows size limits still apply. Do not change identity when replacing the old adapter.

Native compatibility is not guaranteed until the isolated interoperability tests pass on each supported OS. This experiment is not a release or a replacement of any installed credential store.
