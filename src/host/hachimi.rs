use super::GetApiFn;
use crate::telemetry::debug_log;

#[repr(i32)]
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum InitResult {
    Error,
    Ok,
}

#[no_mangle]
pub extern "C" fn hachimi_init_v3(get_api: GetApiFn, version: i32) -> InitResult {
    debug_log("=== AgnesPlugin hachimi_init_v3 called ===");
    debug_log(&format!("version = {}", version));
    if version < 3 {
        debug_log("version < 3, rejecting");
        return InitResult::Error;
    }
    super::start(get_api);
    InitResult::Ok
}
