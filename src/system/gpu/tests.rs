use super::*;

extern "system" {
    fn GetCurrentProcessId() -> u32;
}

#[test]
fn counters_open_and_read_for_this_process() {
    let Some(mut c) = GpuCounters::open(unsafe { GetCurrentProcessId() }) else {
        return;
    };
    std::thread::sleep(std::time::Duration::from_millis(100));
    let r = c.read().expect("read");
    assert!(r.util.map_or(true, |u| (0.0..=1000.0).contains(&u)));
}

#[test]
#[ignore]
fn gpu_of_pid() {
    let pid: u32 = std::env::var("AGNES_GPU_PID").unwrap().parse().unwrap();
    let mut c = GpuCounters::open(pid).expect("open");
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(1000));
        let r = c.read().expect("read");
        println!(
            "util={:?} engines={:?} dedicated={} MB shared={} MB",
            r.util,
            r.engines,
            r.dedicated / (1 << 20),
            r.shared / (1 << 20)
        );
    }
}
