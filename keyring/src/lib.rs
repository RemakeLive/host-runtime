//! Native OS credential storage. No file, mock, or automatic insecure fallback.
//! Operations are blocking: call from a worker rather than the UI thread.
use std::fmt;
use zeroize::Zeroizing;

pub type Secret = Zeroizing<Vec<u8>>;
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidIdentity,
    TooLarge,
    InvalidEncoding,
    Locked,
    Ambiguous,
    Unavailable,
    Unsupported,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidIdentity => "invalid credential identity",
            Self::TooLarge => "credential exceeds the platform limit",
            Self::InvalidEncoding => "credential has invalid text encoding",
            Self::Locked => "credential store is locked",
            Self::Ambiguous => "multiple matching credentials",
            Self::Unavailable => "credential store unavailable",
            Self::Unsupported => "credential storage unavailable on this platform",
        })
    }
}
impl std::error::Error for Error {}

/// Identity matches the previous native keyring backend. In particular on
/// Windows, service names may not contain the legacy separator ('.').
#[derive(Clone)]
pub struct Entry {
    service: String,
    account: String,
}
impl Entry {
    pub fn new(service: &str, account: &str) -> Result<Self> {
        if service.is_empty()
            || account.is_empty()
            || service.contains('.')
            || service.contains('\0')
            || account.contains('\0')
            || service.encode_utf16().count() + account.encode_utf16().count() > 1024
        {
            return Err(Error::InvalidIdentity);
        }
        Ok(Self {
            service: service.into(),
            account: account.into(),
        })
    }
    pub fn get(&self) -> Result<Option<Secret>> {
        platform::get(self)
    }
    pub fn set(&self, secret: &[u8]) -> Result<()> {
        platform::set(self, secret, false)
    }
    pub fn delete(&self) -> Result<()> {
        platform::delete(self)
    }
    /// Text uses the legacy platform representation, including Windows UTF-16LE.
    pub fn set_password(&self, password: &str) -> Result<()> {
        #[cfg(windows)]
        let encoded = Zeroizing::new(
            password
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        );
        #[cfg(not(windows))]
        let encoded = Zeroizing::new(password.as_bytes().to_vec());
        platform::set(self, &encoded, true)
    }
    pub fn get_password(&self) -> Result<Option<Zeroizing<String>>> {
        let Some(bytes) = self.get()? else {
            return Ok(None);
        };
        #[cfg(windows)]
        let text = {
            if bytes.len() % 2 != 0 {
                return Err(Error::InvalidEncoding);
            }
            let units = Zeroizing::new(
                bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| u16::from_le_bytes([b[0], b[1]]))
                    .collect::<Vec<_>>(),
            );
            String::from_utf16(&units).map_err(|_| Error::InvalidEncoding)?
        };
        #[cfg(not(windows))]
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| Error::InvalidEncoding)?
            .to_owned();
        Ok(Some(Zeroizing::new(text)))
    }
}
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
mod platform {
    use super::*;
    pub fn get(_: &Entry) -> Result<Option<Secret>> {
        Err(Error::Unsupported)
    }
    pub fn set(_: &Entry, _: &[u8], _: bool) -> Result<()> {
        Err(Error::Unsupported)
    }
    pub fn delete(_: &Entry) -> Result<()> {
        Err(Error::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identities_cannot_be_wildcards_or_collide() {
        for (s, a) in [
            ("", "a"),
            ("svc", ""),
            ("a.b", "c"),
            ("svc\0", "a"),
            ("svc", "a\0"),
        ] {
            assert!(matches!(Entry::new(s, a), Err(Error::InvalidIdentity)));
        }
        assert!(Entry::new("TikTools Cloud v1", "a.b").is_ok());
    }
    #[test]
    fn no_secret_in_errors() {
        assert_eq!(
            Error::Unavailable.to_string(),
            "credential store unavailable"
        );
    }
}
