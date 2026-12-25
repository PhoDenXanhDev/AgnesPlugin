use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;

pub(super) const OK: c_int = 0;
pub(super) const NOT_A_DB: c_int = 26;
const ERROR: c_int = 1;
const ROW: c_int = 100;
const DONE: c_int = 101;

const OPEN_READWRITE: c_int = 0x2;
const OPEN_CREATE: c_int = 0x4;
const OPEN_FULLMUTEX: c_int = 0x1_0000;

type OpenFn = unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
type CloseFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type KeyFn = unsafe extern "C" fn(*mut c_void, *const c_void, c_int) -> c_int;
type ExecFn = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_void, *mut c_void, *mut *mut c_char) -> c_int;
type PrepareFn = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int;
type StmtFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type BindTextFn = unsafe extern "C" fn(*mut c_void, c_int, *const c_char, c_int, isize) -> c_int;
type BindIntFn = unsafe extern "C" fn(*mut c_void, c_int, i64) -> c_int;
type ColumnTextFn = unsafe extern "C" fn(*mut c_void, c_int) -> *const u8;
type ColumnBytesFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type ColumnIntFn = unsafe extern "C" fn(*mut c_void, c_int) -> i64;

const TRANSIENT: isize = -1;

#[derive(Clone, Copy)]
pub(super) struct Lib {
    open: OpenFn,
    close: CloseFn,
    key: KeyFn,
    exec: ExecFn,
    prepare: PrepareFn,
    step: StmtFn,
    finalize: StmtFn,
    bind_text: BindTextFn,
    bind_int: BindIntFn,
    column_text: ColumnTextFn,
    column_bytes: ColumnBytesFn,
    column_int: ColumnIntFn,
}

impl Lib {
    pub(super) fn load() -> Result<Self, String> {
        unsafe {
            let threadsafe: unsafe extern "C" fn() -> c_int = symbol(c"sqlite3_threadsafe")?;
            if threadsafe() == 0 {
                return Err("the game's SQLite cannot be used next to the game".to_owned());
            }
            Ok(Self {
                open: symbol(c"sqlite3_open_v2")?,
                close: symbol(c"sqlite3_close")?,
                key: symbol(c"sqlite3_key")?,
                exec: symbol(c"sqlite3_exec")?,
                prepare: symbol(c"sqlite3_prepare_v2")?,
                step: symbol(c"sqlite3_step")?,
                finalize: symbol(c"sqlite3_finalize")?,
                bind_text: symbol(c"sqlite3_bind_text")?,
                bind_int: symbol(c"sqlite3_bind_int64")?,
                column_text: symbol(c"sqlite3_column_text")?,
                column_bytes: symbol(c"sqlite3_column_bytes")?,
                column_int: symbol(c"sqlite3_column_int64")?,
            })
        }
    }
}

unsafe fn symbol<F: Copy>(name: &CStr) -> Result<F, String> {
    let addr = address(name);
    if addr == 0 {
        return Err(format!("the game's SQLite has no {}", name.to_string_lossy()));
    }
    Ok(std::mem::transmute_copy(&addr))
}

#[cfg(target_os = "android")]
fn address(name: &CStr) -> usize {
    crate::host::sqlite_symbol(name)
}

#[cfg(all(test, windows))]
fn address(name: &CStr) -> usize {
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }
    unsafe {
        let module = LoadLibraryA(super::tests::LIBNATIVE.as_ptr());
        if module.is_null() {
            0
        } else {
            GetProcAddress(module, name.as_ptr().cast()) as usize
        }
    }
}

pub(super) enum Arg<'a> {
    Text(&'a str),
    Int(i64),
}

pub(super) struct Db {
    lib: Lib,
    raw: *mut c_void,
}

unsafe impl Send for Db {}

impl Drop for Db {
    fn drop(&mut self) {
        unsafe { (self.lib.close)(self.raw) };
    }
}

impl Db {
    pub(super) fn open(lib: Lib, path: &Path, create: bool) -> Result<Self, c_int> {
        let path = CString::new(path.to_string_lossy().as_bytes()).map_err(|_| ERROR)?;
        let flags = OPEN_READWRITE | OPEN_FULLMUTEX | if create { OPEN_CREATE } else { 0 };
        let mut raw = std::ptr::null_mut();
        let code = unsafe { (lib.open)(path.as_ptr(), &mut raw, flags, std::ptr::null()) };
        if raw.is_null() {
            return Err(if code == OK { ERROR } else { code });
        }
        let db = Self { lib, raw };
        check(code).map(|()| db)
    }

    pub(super) fn key(&self, passphrase: &str) -> Result<(), c_int> {
        check(unsafe { (self.lib.key)(self.raw, passphrase.as_ptr().cast(), passphrase.len() as c_int) })
    }

    pub(super) fn exec(&self, sql: &CStr) -> Result<(), c_int> {
        let null = std::ptr::null_mut();
        check(unsafe { (self.lib.exec)(self.raw, sql.as_ptr(), std::ptr::null(), null, null.cast()) })
    }

    pub(super) fn query(&self, sql: &CStr, args: &[Arg], mut row: impl FnMut(&Row)) -> Result<(), c_int> {
        let mut raw = std::ptr::null_mut();
        check(unsafe { (self.lib.prepare)(self.raw, sql.as_ptr(), -1, &mut raw, std::ptr::null_mut()) })?;
        if raw.is_null() {
            return Err(ERROR);
        }
        let stmt = Row { lib: &self.lib, raw };
        for (i, arg) in (1..).zip(args) {
            check(unsafe {
                match arg {
                    Arg::Text(t) => (self.lib.bind_text)(raw, i, t.as_ptr().cast(), t.len() as c_int, TRANSIENT),
                    Arg::Int(v) => (self.lib.bind_int)(raw, i, *v),
                }
            })?;
        }
        loop {
            match unsafe { (self.lib.step)(raw) } {
                ROW => row(&stmt),
                DONE => return Ok(()),
                code => return Err(code),
            }
        }
    }
}

pub(super) struct Row<'a> {
    lib: &'a Lib,
    raw: *mut c_void,
}

impl Drop for Row<'_> {
    fn drop(&mut self) {
        unsafe { (self.lib.finalize)(self.raw) };
    }
}

impl Row<'_> {
    pub(super) fn int(&self, column: c_int) -> i64 {
        unsafe { (self.lib.column_int)(self.raw, column) }
    }

    pub(super) fn text(&self, column: c_int) -> String {
        unsafe {
            let text = (self.lib.column_text)(self.raw, column);
            let len = (self.lib.column_bytes)(self.raw, column);
            if text.is_null() || len <= 0 {
                return String::new();
            }
            String::from_utf8_lossy(std::slice::from_raw_parts(text, len as usize)).into_owned()
        }
    }
}

fn check(code: c_int) -> Result<(), c_int> {
    if code == OK {
        Ok(())
    } else {
        Err(code)
    }
}
