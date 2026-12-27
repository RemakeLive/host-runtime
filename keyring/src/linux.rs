//! libsecret owns D-Bus negotiation, encrypted sessions and native prompts.
//! Raw FFI uses stable distro sonames; requires libsecret-1.so.0 at runtime.
use super::*;
use std::{
    ffi::{c_char, c_int, c_void, CString},
    ptr::{null_mut, NonNull},
};

type Ptr = *mut c_void;
#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *mut c_char,
}
#[repr(C)]
struct GList {
    data: Ptr,
    next: *mut GList,
    prev: *mut GList,
}
#[link(name = "libsecret-1.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn secret_service_get_sync(flags: c_int, cancel: Ptr, error: *mut *mut GError) -> Ptr;
    fn secret_service_search_sync(
        service: Ptr,
        schema: Ptr,
        attrs: Ptr,
        flags: c_int,
        cancel: Ptr,
        error: *mut *mut GError,
    ) -> *mut GList;
    fn secret_service_store_sync(
        service: Ptr,
        schema: Ptr,
        attrs: Ptr,
        collection: *const c_char,
        label: *const c_char,
        value: Ptr,
        cancel: Ptr,
        error: *mut *mut GError,
    ) -> c_int;
    fn secret_item_get_locked(item: Ptr) -> c_int;
    fn secret_item_load_secret_sync(item: Ptr, cancel: Ptr, error: *mut *mut GError) -> c_int;
    fn secret_item_get_secret(item: Ptr) -> Ptr;
    fn secret_item_set_secret_sync(
        item: Ptr,
        value: Ptr,
        cancel: Ptr,
        error: *mut *mut GError,
    ) -> c_int;
    fn secret_item_delete_sync(item: Ptr, cancel: Ptr, error: *mut *mut GError) -> c_int;
    fn secret_value_new(secret: *const u8, len: isize, kind: *const c_char) -> Ptr;
    fn secret_value_get(value: Ptr, len: *mut usize) -> *const u8;
    fn secret_value_unref(value: Ptr);
    fn secret_error_get_quark() -> u32;
}
#[link(name = "libglib-2.0.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn g_hash_table_new(
        hash: unsafe extern "C" fn(*const c_void) -> u32,
        eq: unsafe extern "C" fn(*const c_void, *const c_void) -> c_int,
    ) -> Ptr;
    fn g_str_hash(key: *const c_void) -> u32;
    fn g_str_equal(a: *const c_void, b: *const c_void) -> c_int;
    fn g_hash_table_insert(table: Ptr, key: Ptr, value: Ptr) -> c_int;
    fn g_hash_table_unref(table: Ptr);
    fn g_error_free(error: *mut GError);
    fn g_list_free(list: *mut GList);
}
#[link(name = "libgobject-2.0.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn g_object_unref(obj: Ptr);
}

struct Object(NonNull<c_void>);
impl Drop for Object {
    fn drop(&mut self) {
        unsafe { g_object_unref(self.0.as_ptr()) }
    }
}
struct Value(NonNull<c_void>);
impl Drop for Value {
    fn drop(&mut self) {
        unsafe { secret_value_unref(self.0.as_ptr()) }
    }
}
struct Attributes {
    table: NonNull<c_void>,
    _service: CString,
    _account: CString,
}
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { g_hash_table_unref(self.table.as_ptr()) }
    }
}
struct Items(*mut GList);
impl Drop for Items {
    fn drop(&mut self) {
        unsafe {
            let mut p = self.0;
            while !p.is_null() {
                g_object_unref((*p).data);
                p = (*p).next;
            }
            g_list_free(self.0);
        }
    }
}
fn check(error: *mut GError) -> Result<()> {
    if error.is_null() {
        return Ok(());
    }
    // Never expose native diagnostics, which can contain credential metadata.
    unsafe {
        let e = if (*error).domain == secret_error_get_quark() && (*error).code == 2 {
            Error::Locked
        } else {
            Error::Unavailable
        };
        g_error_free(error);
        Err(e)
    }
}
impl Attributes {
    fn new(entry: &Entry) -> Result<Self> {
        let service = CString::new(entry.service.as_str()).map_err(|_| Error::InvalidIdentity)?;
        let account = CString::new(entry.account.as_str()).map_err(|_| Error::InvalidIdentity)?;
        unsafe {
            let table = NonNull::new(g_hash_table_new(g_str_hash, g_str_equal))
                .ok_or(Error::Unavailable)?;
            g_hash_table_insert(
                table.as_ptr(),
                c"service".as_ptr().cast_mut().cast(),
                service.as_ptr().cast_mut().cast(),
            );
            g_hash_table_insert(
                table.as_ptr(),
                c"username".as_ptr().cast_mut().cast(),
                account.as_ptr().cast_mut().cast(),
            );
            Ok(Self {
                table,
                _service: service,
                _account: account,
            })
        }
    }
}
fn service() -> Result<Object> {
    let mut err = null_mut();
    let p = unsafe { secret_service_get_sync(0, null_mut(), &mut err) };
    let obj = NonNull::new(p).map(Object);
    check(err)?;
    obj.ok_or(Error::Unavailable)
}
fn find(service: &Object, attrs: &Attributes) -> Result<Items> {
    let mut err = null_mut();
    // Search ALL without unlocking/reading secrets. Reject ambiguous identities
    // instead of silently clearing or overwriting multiple credentials.
    let items = Items(unsafe {
        secret_service_search_sync(
            service.0.as_ptr(),
            null_mut(),
            attrs.table.as_ptr(),
            2,
            null_mut(),
            &mut err,
        )
    });
    check(err)?;
    unsafe {
        if !items.0.is_null() {
            if !(*items.0).next.is_null() {
                return Err(Error::Ambiguous);
            }
            if secret_item_get_locked((*items.0).data) != 0 {
                return Err(Error::Locked);
            }
        }
    }
    Ok(items)
}
pub fn get(entry: &Entry) -> Result<Option<Secret>> {
    let attrs = Attributes::new(entry)?;
    let service = service()?;
    let items = find(&service, &attrs)?;
    if items.0.is_null() {
        return Ok(None);
    }
    unsafe {
        let item = (*items.0).data;
        let mut err = null_mut();
        let ok = secret_item_load_secret_sync(item, null_mut(), &mut err);
        check(err)?;
        if ok == 0 {
            return Err(Error::Unavailable);
        }
        let val = Value(NonNull::new(secret_item_get_secret(item)).ok_or(Error::Locked)?);
        let mut len = 0;
        let ptr = secret_value_get(val.0.as_ptr(), &mut len);
        if len > isize::MAX as usize {
            return Err(Error::TooLarge);
        }
        if len == 0 {
            return Ok(Some(Zeroizing::new(Vec::new())));
        }
        if ptr.is_null() {
            return Err(Error::Unavailable);
        }
        Ok(Some(Zeroizing::new(
            std::slice::from_raw_parts(ptr, len).to_vec(),
        )))
    }
}
pub fn set(entry: &Entry, secret: &[u8], text: bool) -> Result<()> {
    if secret.len() > isize::MAX as usize {
        return Err(Error::TooLarge);
    }
    let attrs = Attributes::new(entry)?;
    let service = service()?;
    let items = find(&service, &attrs)?;
    let label = CString::new(format!("keyring:{}@{}", entry.account, entry.service))
        .map_err(|_| Error::InvalidIdentity)?;
    unsafe {
        let val = Value(
            NonNull::new(secret_value_new(
                secret.as_ptr(),
                secret.len() as isize,
                if text {
                    c"text/plain".as_ptr()
                } else {
                    c"application/octet-stream".as_ptr()
                },
            ))
            .ok_or(Error::Unavailable)?,
        );
        let mut err = null_mut();
        let ok = if items.0.is_null() {
            secret_service_store_sync(
                service.0.as_ptr(),
                null_mut(),
                attrs.table.as_ptr(),
                c"default".as_ptr(),
                label.as_ptr(),
                val.0.as_ptr(),
                null_mut(),
                &mut err,
            )
        } else {
            secret_item_set_secret_sync((*items.0).data, val.0.as_ptr(), null_mut(), &mut err)
        };
        check(err)?;
        if ok == 0 {
            Err(Error::Unavailable)
        } else {
            Ok(())
        }
    }
}
pub fn delete(entry: &Entry) -> Result<()> {
    let attrs = Attributes::new(entry)?;
    let service = service()?;
    let items = find(&service, &attrs)?;
    if items.0.is_null() {
        return Ok(());
    }
    let mut err = null_mut();
    let ok = unsafe { secret_item_delete_sync((*items.0).data, null_mut(), &mut err) };
    check(err)?;
    if ok == 0 {
        Err(Error::Unavailable)
    } else {
        Ok(())
    }
}
