//! Game process GPU usage from Windows performance counters (PDH).

use std::collections::BTreeMap;
use std::ffi::c_void;

const PDH_MORE_DATA: u32 = 0x8000_07D2;
const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
const PDH_FMT_LARGE: u32 = 0x0000_0400;
const PDH_FMT_NOCAP100: u32 = 0x0000_8000;
const PDH_CSTATUS_VALID_DATA: u32 = 0;
const PDH_CSTATUS_NEW_DATA: u32 = 1;

type PdhHandle = *mut c_void;

#[link(name = "pdh")]
extern "system" {
    fn PdhOpenQueryW(source: *const u16, user: usize, query: *mut PdhHandle) -> u32;
    fn PdhAddEnglishCounterW(
        query: PdhHandle,
        path: *const u16,
        user: usize,
        counter: *mut PdhHandle,
    ) -> u32;
    fn PdhCollectQueryData(query: PdhHandle) -> u32;
    fn PdhGetFormattedCounterArrayW(
        counter: PdhHandle,
        format: u32,
        size: *mut u32,
        count: *mut u32,
        items: *mut FmtItem,
    ) -> u32;
    fn PdhCloseQuery(query: PdhHandle) -> u32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FmtValue {
    status: u32,
    raw: u64,
}

#[repr(C)]
struct FmtItem {
    name: *mut u16,
    value: FmtValue,
}

#[derive(Clone, Default)]
pub(super) struct GpuReading {
    pub(super) util: Option<f64>,

    pub(super) engines: BTreeMap<String, f64>,

    pub(super) dedicated: u64,
    pub(super) shared: u64,
}

pub(super) struct GpuCounters {
    query: PdhHandle,
    engine: PdhHandle,
    dedicated: PdhHandle,
    shared: PdhHandle,
    prefix: String,
}

unsafe impl Send for GpuCounters {}

impl GpuCounters {
    pub(super) fn open(pid: u32) -> Option<Self> {
        unsafe {
            let mut query: PdhHandle = std::ptr::null_mut();
            if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 {
                return None;
            }
            let add = |path: &str| -> Option<PdhHandle> {
                let mut c: PdhHandle = std::ptr::null_mut();
                let p = wide(path);
                (PdhAddEnglishCounterW(query, p.as_ptr(), 0, &mut c) == 0).then_some(c)
            };
            let made = (
                add("\\GPU Engine(*)\\Utilization Percentage"),
                add("\\GPU Process Memory(*)\\Dedicated Usage"),
                add("\\GPU Process Memory(*)\\Shared Usage"),
            );
            let (Some(engine), Some(dedicated), Some(shared)) = made else {
                PdhCloseQuery(query);
                return None;
            };
            PdhCollectQueryData(query);
            Some(Self {
                query,
                engine,
                dedicated,
                shared,
                prefix: format!("pid_{pid}_"),
            })
        }
    }

    unsafe fn items(&self, counter: PdhHandle, format: u32) -> Vec<(String, u64)> {
        let mut size = 0u32;
        let mut count = 0u32;
        let st = PdhGetFormattedCounterArrayW(
            counter,
            format,
            &mut size,
            &mut count,
            std::ptr::null_mut(),
        );
        if st != PDH_MORE_DATA || size == 0 {
            return Vec::new();
        }

        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let items = buf.as_mut_ptr() as *mut FmtItem;
        if PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, items) != 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for i in 0..count as usize {
            let it = &*items.add(i);
            if !matches!(
                it.value.status,
                PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
            ) || it.name.is_null()
            {
                continue;
            }
            let mut len = 0;
            while *it.name.add(len) != 0 {
                len += 1;
            }
            let name = String::from_utf16_lossy(std::slice::from_raw_parts(it.name, len));
            if name.starts_with(&self.prefix) {
                out.push((name, it.value.raw));
            }
        }
        out
    }

    pub(super) fn read(&mut self) -> Option<GpuReading> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let mut r = GpuReading::default();
            let engines = self.items(self.engine, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100);
            for (name, raw) in &engines {
                let kind = name
                    .rsplit_once("engtype_")
                    .map_or("other", |(_, k)| k)
                    .to_ascii_lowercase();
                *r.engines.entry(kind).or_insert(0.0) += f64::from_bits(*raw);
            }
            if !engines.is_empty() {
                r.util = r.engines.values().copied().reduce(f64::max);
            }
            r.dedicated = self
                .items(self.dedicated, PDH_FMT_LARGE)
                .iter()
                .map(|(_, v)| *v)
                .sum();
            r.shared = self
                .items(self.shared, PDH_FMT_LARGE)
                .iter()
                .map(|(_, v)| *v)
                .sum();
            Some(r)
        }
    }
}

impl Drop for GpuCounters {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests;
