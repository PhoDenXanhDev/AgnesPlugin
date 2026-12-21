use super::*;

#[test]
fn throttle_allows_one_call_per_window() {
    let t = Throttle::new();
    assert!(t.ready(10_000));
    assert!(!t.ready(10_000));
    assert!(t.ready(0));
}

#[test]
fn hook_timer_records_calls_and_time() {
    static STAT: HookStat = HookStat::new("test");
    {
        let _t = STAT.time();
        STAT.mark_work();
    }
    let _t = STAT.time();
    drop(_t);
    let j = STAT.json();
    assert_eq!(j["calls"], 2);
    assert_eq!(j["work"], 1);
}
