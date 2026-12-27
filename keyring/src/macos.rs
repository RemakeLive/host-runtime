//! Security.framework generic-password items, using the standard user keychain.
use super::*;
use std::{
    ffi::c_void,
    ptr::{null, null_mut, NonNull},
};
type CF = *const c_void;
type CFMut = *mut c_void;
type Status = i32;
const NOT_FOUND: Status = -25300;
const DUPLICATE: Status = -25299;
const INTERACTION_NOT_ALLOWED: Status = -25308;
const UTF8: u32 = 0x08000100;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: CF;
    fn CFArrayCreate(allocator: CF, values: *const CF, count: isize, callbacks: CF) -> CF;
    fn CFStringCreateWithBytes(
        allocator: CF,
        bytes: *const u8,
        len: isize,
        encoding: u32,
        external: u8,
    ) -> CF;
    fn CFDataCreate(allocator: CF, bytes: *const u8, len: isize) -> CF;
    fn CFDataGetLength(data: CF) -> isize;
    fn CFDataGetBytePtr(data: CF) -> *const u8;
    fn CFDataGetTypeID() -> usize;
    fn CFGetTypeID(data: CF) -> usize;
    fn CFDictionaryCreateMutable(
        allocator: CF,
        capacity: isize,
        key_callbacks: CF,
        value_callbacks: CF,
    ) -> CFMut;
    fn CFDictionarySetValue(dict: CFMut, key: CF, value: CF);
    fn CFRelease(value: CF);
}
#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecClass: CF;
    static kSecClassGenericPassword: CF;
    static kSecAttrService: CF;
    static kSecAttrAccount: CF;
    static kSecValueData: CF;
    static kSecReturnData: CF;
    static kSecMatchLimit: CF;
    static kSecMatchLimitOne: CF;
    static kSecMatchSearchList: CF;
    static kSecUseKeychain: CF;
    fn SecKeychainCopyDomainDefault(domain: u32, keychain: *mut CF) -> Status;
    fn SecItemCopyMatching(query: CF, result: *mut CF) -> Status;
    fn SecItemAdd(attributes: CF, result: *mut CF) -> Status;
    fn SecItemUpdate(query: CF, attributes: CF) -> Status;
    fn SecItemDelete(query: CF) -> Status;
}
struct Owned(NonNull<c_void>);
impl Owned {
    fn new(p: CF) -> Result<Self> {
        NonNull::new(p.cast_mut())
            .map(Self)
            .ok_or(Error::Unavailable)
    }
    fn get(&self) -> CF {
        self.0.as_ptr()
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.get()) }
    }
}
fn string(s: &str) -> Result<Owned> {
    unsafe {
        Owned::new(CFStringCreateWithBytes(
            null(),
            s.as_ptr(),
            s.len() as isize,
            UTF8,
            0,
        ))
    }
}
fn dictionary() -> Result<Owned> {
    unsafe { Owned::new(CFDictionaryCreateMutable(null(), 0, null(), null())) }
}
struct Query {
    dict: Owned,
    _service: Owned,
    _account: Owned,
    keychain: Owned,
    search_list: Owned,
}
impl Query {
    fn restrict_search(&self) {
        unsafe {
            CFDictionarySetValue(
                self.dict.0.as_ptr(),
                kSecMatchSearchList,
                self.search_list.get(),
            );
        }
    }
    fn new(e: &Entry) -> Result<Self> {
        let service = string(&e.service)?;
        let account = string(&e.account)?;
        let dict = dictionary()?;
        let mut raw = null();
        // kSecPreferencesDomainUser = 0: match the prior store precisely.
        status(unsafe { SecKeychainCopyDomainDefault(0, &mut raw) })?;
        let keychain = Owned::new(raw)?;
        let search_list = unsafe { Owned::new(CFArrayCreate(null(), &raw, 1, null()))? };
        // No dictionary callbacks: keep all dynamic values alive explicitly.
        unsafe {
            CFDictionarySetValue(dict.0.as_ptr(), kSecClass, kSecClassGenericPassword);
            CFDictionarySetValue(dict.0.as_ptr(), kSecAttrService, service.get());
            CFDictionarySetValue(dict.0.as_ptr(), kSecAttrAccount, account.get());
        }
        Ok(Self {
            dict,
            _service: service,
            _account: account,
            keychain,
            search_list,
        })
    }
}
fn status(s: Status) -> Result<()> {
    match s {
        0 => Ok(()),
        INTERACTION_NOT_ALLOWED => Err(Error::Locked),
        _ => Err(Error::Unavailable),
    }
}
pub fn get(e: &Entry) -> Result<Option<Secret>> {
    let q = Query::new(e)?;
    q.restrict_search();
    unsafe {
        CFDictionarySetValue(q.dict.0.as_ptr(), kSecReturnData, kCFBooleanTrue);
        CFDictionarySetValue(q.dict.0.as_ptr(), kSecMatchLimit, kSecMatchLimitOne);
        let mut raw = null();
        let result = SecItemCopyMatching(q.dict.get(), &mut raw);
        let object = NonNull::new(raw.cast_mut()).map(Owned);
        if result == NOT_FOUND {
            return Ok(None);
        }
        status(result)?;
        let data = object.ok_or(Error::Unavailable)?;
        if CFGetTypeID(data.get()) != CFDataGetTypeID() {
            return Err(Error::Unavailable);
        }
        let len = CFDataGetLength(data.get());
        if len < 0 {
            return Err(Error::Unavailable);
        }
        if len == 0 {
            return Ok(Some(Zeroizing::new(Vec::new())));
        }
        let p = CFDataGetBytePtr(data.get());
        if p.is_null() {
            return Err(Error::Unavailable);
        }
        Ok(Some(Zeroizing::new(
            std::slice::from_raw_parts(p, len as usize).to_vec(),
        )))
    }
}
pub fn set(e: &Entry, secret: &[u8], _: bool) -> Result<()> {
    if secret.len() > isize::MAX as usize {
        return Err(Error::TooLarge);
    }
    let q = Query::new(e)?;
    q.restrict_search();
    unsafe {
        let data = Owned::new(CFDataCreate(null(), secret.as_ptr(), secret.len() as isize))?;
        let attrs = dictionary()?;
        CFDictionarySetValue(attrs.0.as_ptr(), kSecValueData, data.get());
        // Update exact identity first; add only if absent, retry update on race.
        let mut result = SecItemUpdate(q.dict.get(), attrs.get());
        if result == NOT_FOUND {
            let add = Query::new(e)?;
            CFDictionarySetValue(add.dict.0.as_ptr(), kSecUseKeychain, add.keychain.get());
            CFDictionarySetValue(add.dict.0.as_ptr(), kSecValueData, data.get());
            result = SecItemAdd(add.dict.get(), null_mut());
            if result == DUPLICATE {
                result = SecItemUpdate(q.dict.get(), attrs.get())
            }
        }
        status(result)
    }
}
pub fn delete(e: &Entry) -> Result<()> {
    let q = Query::new(e)?;
    q.restrict_search();
    let result = unsafe { SecItemDelete(q.dict.get()) };
    if result == NOT_FOUND {
        Ok(())
    } else {
        status(result)
    }
}
