#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mapping {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) readable: bool,
}

pub(crate) fn parse_line(line: &str) -> Option<Mapping> {
    let mut parts = line.split_ascii_whitespace();
    let (start, end) = parts.next()?.split_once('-')?;
    let perms = parts.next()?;
    let start = usize::from_str_radix(start, 16).ok()?;
    let end = usize::from_str_radix(end, 16).ok()?;
    (start < end).then_some(Mapping {
        start,
        end,
        readable: perms.starts_with('r'),
    })
}

pub(crate) fn parse(maps: &str) -> Vec<Mapping> {
    maps.lines().filter_map(parse_line).collect()
}

pub(crate) fn readable_region(mappings: &[Mapping], p: usize, len: usize) -> Option<(usize, usize)> {
    let want_end = p.checked_add(len)?;
    let index = mappings.partition_point(|m| m.end <= p);
    let mapping = mappings.get(index).filter(|m| m.start <= p)?;
    (mapping.readable && want_end <= mapping.end).then_some((mapping.start, mapping.end))
}

#[cfg(target_os = "android")]
pub(crate) fn query(p: usize, len: usize) -> Option<(usize, usize)> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    const SNAPSHOT_TTL: Duration = Duration::from_millis(200);
    static SNAPSHOT: Mutex<Option<(Instant, Vec<Mapping>)>> = Mutex::new(None);

    let mut snapshot = SNAPSHOT.lock().unwrap_or_else(|e| e.into_inner());
    if !snapshot.as_ref().is_some_and(|(at, _)| at.elapsed() < SNAPSHOT_TTL) {
        let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
        *snapshot = Some((Instant::now(), parse(&maps)));
    }
    let (_, mappings) = snapshot.as_ref()?;
    readable_region(mappings, p, len)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAPS: &str = "\
5d6e2a1000-5d6e2a3000 r--p 00000000 fd:05 1234   /system/bin/app_process64
5d6e2a3000-5d6e2a4000 ---p 00000000 00:00 0
7a1c000000-7a1c400000 rw-p 00000000 00:00 0      [anon:libc_malloc]
7a1c400000-7a1c401000 r-xp 00000000 fd:05 99     /data/app/~~x/com.example-y/lib/arm64/libil2cpp.so
not a maps line
";

    #[test]
    fn parses_ranges_and_read_permission() {
        let m = parse_line("7a1c000000-7a1c400000 rw-p 00000000 00:00 0 [anon:libc_malloc]").unwrap();
        assert_eq!((m.start, m.end, m.readable), (0x7a1c000000, 0x7a1c400000, true));
        assert!(!parse_line("5d6e2a3000-5d6e2a4000 ---p 00000000 00:00 0").unwrap().readable);
        assert_eq!(parse_line("garbage"), None);
        assert_eq!(parse_line("2000-1000 r--p 0 0:0 0"), None);
        assert_eq!(parse(MAPS).len(), 4);
    }

    #[test]
    fn finds_the_readable_mapping_of_a_range() {
        let maps = parse(MAPS);
        assert_eq!(readable_region(&maps, 0x7a1c000010, 0x18), Some((0x7a1c000000, 0x7a1c400000)));
        assert_eq!(readable_region(&maps, 0x5d6e2a1000, 8), Some((0x5d6e2a1000, 0x5d6e2a3000)));
        assert_eq!(readable_region(&maps, 0x7a1c400000, 8), Some((0x7a1c400000, 0x7a1c401000)));
    }

    #[test]
    fn refuses_guard_pages_unmapped_and_overrunning_ranges() {
        let maps = parse(MAPS);
        assert_eq!(readable_region(&maps, 0x5d6e2a3000, 8), None, "---p guard page");
        assert_eq!(readable_region(&maps, 0x1000, 8), None, "below every mapping");
        assert_eq!(readable_region(&maps, 0x6000000000, 8), None, "between mappings");
        assert_eq!(readable_region(&maps, 0x7f00000000, 8), None, "above every mapping");
        assert_eq!(readable_region(&maps, 0x7a1c3ffff8, 0x10), None, "runs past the mapping");
        assert_eq!(readable_region(&maps, usize::MAX - 4, 8), None, "address overflow");
    }
}
