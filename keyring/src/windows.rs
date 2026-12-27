use super::*;
use std::ptr::{null_mut, NonNull};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_NOT_FOUND},
    Security::Credentials::*,
};
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn target(e: &Entry) -> Vec<u16> {
    wide(&format!("{}.{}", e.account, e.service))
}
fn error() -> Error {
    Error::Unavailable
}
struct Credential(NonNull<CREDENTIALW>);
impl Drop for Credential {
    fn drop(&mut self) {
        unsafe {
            let c = self.0.as_mut();
            if !c.CredentialBlob.is_null() && c.CredentialBlobSize != 0 {
                use zeroize::Zeroize;
                std::slice::from_raw_parts_mut(c.CredentialBlob, c.CredentialBlobSize as usize)
                    .zeroize();
            }
            CredFree(self.0.as_ptr().cast());
        }
    }
}
pub fn get(e: &Entry) -> Result<Option<Secret>> {
    unsafe {
        let mut raw = null_mut();
        if CredReadW(target(e).as_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) == 0 {
            return if GetLastError() == ERROR_NOT_FOUND {
                Ok(None)
            } else {
                Err(error())
            };
        }
        let c = Credential(NonNull::new(raw).ok_or(Error::Unavailable)?);
        let c_ref = c.0.as_ref();
        let len = c_ref.CredentialBlobSize as usize;
        if len == 0 {
            return Ok(Some(Zeroizing::new(Vec::new())));
        }
        if c_ref.CredentialBlob.is_null() {
            return Err(Error::Unavailable);
        }
        Ok(Some(Zeroizing::new(
            std::slice::from_raw_parts(c_ref.CredentialBlob, len).to_vec(),
        )))
    }
}
pub fn set(e: &Entry, secret: &[u8], _: bool) -> Result<()> {
    if secret.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
        return Err(Error::TooLarge);
    }
    let mut target = target(e);
    let mut account = wide(&e.account);
    let mut data = Zeroizing::new(secret.to_vec());
    let mut credential: CREDENTIALW = unsafe { std::mem::zeroed() };
    credential.Type = CRED_TYPE_GENERIC;
    credential.TargetName = target.as_mut_ptr();
    credential.UserName = account.as_mut_ptr();
    credential.CredentialBlobSize = data.len() as u32;
    credential.CredentialBlob = data.as_mut_ptr();
    // Preserve legacy default persistence.
    credential.Persist = CRED_PERSIST_ENTERPRISE;
    if unsafe { CredWriteW(&credential, 0) } == 0 {
        Err(error())
    } else {
        Ok(())
    }
}
pub fn delete(e: &Entry) -> Result<()> {
    unsafe {
        if CredDeleteW(target(e).as_ptr(), CRED_TYPE_GENERIC, 0) != 0
            || GetLastError() == ERROR_NOT_FOUND
        {
            Ok(())
        } else {
            Err(error())
        }
    }
}
