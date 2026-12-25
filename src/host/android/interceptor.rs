use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard};

struct HookHandle {
    orig_addr: usize,
    trampoline_addr: usize,
}

struct Hooks {
    active: BTreeMap<usize, HookHandle>,
    removed: BTreeMap<usize, usize>,
}

pub(super) struct Interceptor {
    hooks: Mutex<Hooks>,
}

pub(super) static INTERCEPTOR: Interceptor = Interceptor {
    hooks: Mutex::new(Hooks {
        active: BTreeMap::new(),
        removed: BTreeMap::new(),
    }),
};

impl Interceptor {
    fn lock(&self) -> MutexGuard<'_, Hooks> {
        self.hooks.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn hook(&self, orig_addr: usize, hook_addr: usize) -> Result<usize, String> {
        let mut hooks = self.lock();
        if let Some(handle) = hooks.active.get(&hook_addr) {
            return Ok(handle.trampoline_addr);
        }
        if orig_addr == 0 {
            return Err("hook target is null".to_owned());
        }
        let trampoline_addr =
            unsafe { dobby_rs::hook(orig_addr as *mut c_void, hook_addr as *mut c_void) }
                .map_err(|e| format!("hooking {orig_addr:#x} failed: {e}"))? as usize;
        hooks.removed.remove(&hook_addr);
        hooks.active.insert(
            hook_addr,
            HookHandle {
                orig_addr,
                trampoline_addr,
            },
        );
        Ok(trampoline_addr)
    }

    pub(super) fn original(&self, hook_addr: usize) -> usize {
        let hooks = self.lock();
        match hooks.active.get(&hook_addr) {
            Some(handle) => handle.trampoline_addr,
            None => hooks.removed.get(&hook_addr).copied().unwrap_or(0),
        }
    }

    pub(super) fn is_hooked(&self, hook_addr: usize) -> bool {
        self.lock().active.contains_key(&hook_addr)
    }

    pub(super) fn unhook(&self, hook_addr: usize) {
        let mut hooks = self.lock();
        let Some(orig_addr) = hooks.active.get(&hook_addr).map(|handle| handle.orig_addr) else {
            return;
        };
        match unsafe { dobby_rs::unhook(orig_addr as *mut c_void) } {
            Ok(()) => {
                hooks.active.remove(&hook_addr);
                hooks.removed.insert(hook_addr, orig_addr);
            }
            Err(e) => super::warn(&format!("unhooking {orig_addr:#x} failed: {e}")),
        }
    }
}

pub(super) fn find_symbol(module: &str, symbol: &str) -> Result<usize, String> {
    dobby_rs::resolve_symbol(module, symbol)
        .map(|addr| addr as usize)
        .ok_or_else(|| format!("{symbol} not found in {module}"))
}
