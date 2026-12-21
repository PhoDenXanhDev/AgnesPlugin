//! Secure random bytes from the OS (BCryptGenRandom).

#[cfg(windows)]
pub(crate) fn os_random(buffer: &mut [u8]) -> Result<(), String> {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(
            algorithm: *mut std::ffi::c_void,
            buffer: *mut u8,
            length: u32,
            flags: u32,
        ) -> i32;
    }

    const SYSTEM_PREFERRED_RNG: u32 = 0x2;
    let length = u32::try_from(buffer.len()).map_err(|_| "buffer too large".to_string())?;

    // SAFETY: `buffer` is valid for `length` bytes and a null algorithm handle is allowed with this
    // flag.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buffer.as_mut_ptr(),
            length,
            SYSTEM_PREFERRED_RNG,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(format!(
            "BCryptGenRandom failed (NTSTATUS 0x{status:08x})"
        ))
    }
}

#[cfg(not(windows))]
pub(crate) fn os_random(buffer: &mut [u8]) -> Result<(), String> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(buffer))
        .map_err(|error| format!("could not read /dev/urandom: {error}"))
}
