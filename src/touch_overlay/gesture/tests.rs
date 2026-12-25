use super::*;

const SLOP: f32 = 50.0;

fn finger(id: i32, x: f32, y: f32) -> Finger {
    Finger { id, x, y }
}

fn two(dx: f32) -> [Finger; 2] {
    [finger(0, 100.0 + dx, 100.0), finger(1, 300.0, 400.0 + dx)]
}

#[test]
fn fires_once_after_three_seconds_of_two_still_fingers() {
    let t0 = Instant::now();
    let mut g = TwoFingerHold::new();
    assert!(!g.update(&two(0.0), SLOP, t0));
    assert!(g.holding());
    assert!(!g.update(&two(10.0), SLOP, t0 + Duration::from_millis(2900)));
    assert!(g.update(&two(10.0), SLOP, t0 + HOLD));
    assert!(!g.update(&two(10.0), SLOP, t0 + HOLD * 2));
    assert!(!g.poll(t0 + HOLD * 3));
}

#[test]
fn poll_fires_when_the_fingers_send_nothing() {
    let t0 = Instant::now();
    let mut g = TwoFingerHold::new();
    g.update(&two(0.0), SLOP, t0);
    assert!(!g.poll(t0 + Duration::from_millis(2999)));
    assert!(g.poll(t0 + HOLD));
    assert!(!g.poll(t0 + HOLD * 2));
}

#[test]
fn rearms_only_after_every_finger_is_up() {
    let t0 = Instant::now();
    let mut g = TwoFingerHold::new();
    g.update(&two(0.0), SLOP, t0);
    assert!(g.poll(t0 + HOLD));
    g.update(&two(0.0)[..1], SLOP, t0 + HOLD);
    g.update(&two(0.0), SLOP, t0 + HOLD);
    assert!(!g.poll(t0 + HOLD * 3));
    g.update(&[], SLOP, t0 + HOLD * 3);
    let t1 = t0 + HOLD * 4;
    g.update(&two(0.0), SLOP, t1);
    assert!(g.poll(t1 + HOLD));
}

#[test]
fn moving_a_finger_cancels_the_hold() {
    let t0 = Instant::now();
    let mut g = TwoFingerHold::new();
    g.update(&two(0.0), SLOP, t0);
    g.update(&two(SLOP + 1.0), SLOP, t0 + Duration::from_secs(1));
    assert!(!g.holding());
    assert!(!g.poll(t0 + HOLD * 2));
}

#[test]
fn a_third_finger_or_a_lifted_one_cancels_the_hold() {
    let t0 = Instant::now();
    let mut g = TwoFingerHold::new();
    g.update(&two(0.0), SLOP, t0);
    let mut three = two(0.0).to_vec();
    three.push(finger(2, 500.0, 500.0));
    g.update(&three, SLOP, t0 + Duration::from_secs(1));
    g.update(&two(0.0), SLOP, t0 + Duration::from_secs(1));
    assert!(!g.poll(t0 + HOLD * 2));

    let mut g = TwoFingerHold::new();
    g.update(&two(0.0), SLOP, t0);
    g.update(&two(0.0)[..1], SLOP, t0 + Duration::from_secs(1));
    assert!(!g.holding());
    assert!(!g.poll(t0 + HOLD * 2));
}

#[test]
fn a_new_finger_id_restarts_nothing_but_cancels() {
    let t0 = Instant::now();
    let mut g = TwoFingerHold::new();
    g.update(&two(0.0), SLOP, t0);
    let swapped = [finger(0, 100.0, 100.0), finger(7, 300.0, 400.0)];
    g.update(&swapped, SLOP, t0 + Duration::from_secs(1));
    assert!(!g.poll(t0 + HOLD * 2));
}
