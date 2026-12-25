use std::time::Duration;

use super::*;

fn settle(w: u32, h: u32, t: &mut Instant) {
    for _ in 0..100 {
        *t += Duration::from_millis(16);
        run(w, h, *t);
        if unchanged(w, h) {
            return;
        }
    }
    panic!("the closed overlay never comes to rest");
}

fn tap(x: f32, y: f32) {
    pointer(Phase::Down, x, y);
    pointer(Phase::Up, x, y);
}

fn run(width: u32, height: u32, now: Instant) -> egui::FullOutput {
    frame(width, height, now).1
}

#[test]
fn the_bubble_opens_the_menu_which_fits_a_small_screen_and_takes_its_touches() {
    let mut t = Instant::now();
    let (w, h) = (492, 602);
    let ppp = scale::pixels_per_point(w, h);
    reset_context();
    set_visible(false);
    lock(&EVENTS).clear();
    settle(w, h, &mut t);
    assert!(!unchanged(h, w), "a turned screen needs a new frame");

    lock(&TOASTS).push("hello", t);
    changed();
    assert!(!unchanged(w, h));
    let out = run(w, h, t);
    assert!(!out.shapes.is_empty() && !unchanged(w, h));
    assert!(!hits(246.0, 580.0));
    t += toast::SHOW_FOR;
    settle(w, h, &mut t);

    let screen = screen_points().unwrap();
    let at = |b: &Mutex<Bubble>| lock(b).center(screen).to_vec2() * ppp;
    let start = at(&BUBBLE);
    assert!(hits(start.x, start.y) && !hits(246.0, 300.0));
    pointer(Phase::Down, start.x, start.y);
    assert!(!unchanged(w, h));
    pointer(Phase::Move, 400.0, 300.0);
    pointer(Phase::Up, 400.0, 300.0);
    assert!(!is_visible());
    let moved = at(&BUBBLE);
    assert!(moved.x > 400.0 && (moved.y - 300.0).abs() < 1.0, "{moved:?}");
    assert!(hits(moved.x, moved.y) && !hits(start.x, start.y));
    settle(w, h, &mut t);

    tap(moved.x, moved.y);
    assert!(is_visible());
    assert!(lock(&EVENTS).is_empty(), "the menu does not see the bubble's tap");
    for _ in 0..3 {
        t += Duration::from_millis(16);
        run(w, h, t);
        assert!(!unchanged(w, h), "the open menu is drawn anew every frame");
    }
    let ctx = lock(&CONTEXT).clone().unwrap();
    let screen = ctx.content_rect();
    let window = ctx
        .memory(|m| m.area_rect(egui::Id::new("AgnesPlugin")))
        .expect("the menu window was drawn");
    assert!(screen.contains_rect(window), "{window:?} is not inside {screen:?}");
    assert!((window.width() - 342.0).abs() < 1.0, "{window:?}");

    for knob in crate::graphics::KNOBS {
        crate::graphics::set_override(knob.id, Some(knob.default));
    }
    crate::graphics::set_low_render(true, true);
    crate::graphics::set_hollow_models(true);
    crate::graphics::set_skip_textures(true);
    panel::accounts::tests::fill();
    for (i, (name, _)) in panel::PAGES.iter().enumerate() {
        panel::open_page(i);
        for _ in 0..3 {
            t += Duration::from_millis(1);
            run(w, h, t);
        }
        let page = ctx.memory(|m| m.area_rect(egui::Id::new("AgnesPlugin"))).unwrap();
        assert!(screen.contains_rect(page), "{name}: {page:?} is not inside {screen:?}");
        assert!((page.width() - window.width()).abs() < 1.0, "{name}: {page:?}, Home: {window:?}");
    }
    let graphics = panel::PAGES.iter().position(|(name, _)| *name == "Graphics").unwrap();
    panel::open_page(graphics);
    crate::graphics::set_low_render(false, true);
    for hollow in [true, false] {
        crate::graphics::set_hollow_models(hollow);
        for _ in 0..3 {
            t += Duration::from_millis(1);
            run(w, h, t);
        }
        let view = crate::graphics::view();
        assert!(!view.low_render && view.skip_textures && view.hollow_models == hollow && !view.hollow_paused);
        let page = ctx.memory(|m| m.area_rect(egui::Id::new("AgnesPlugin"))).unwrap();
        assert!((page.width() - window.width()).abs() < 1.0, "cameras on: {page:?}, Home: {window:?}");
    }
    panel::open_page(panel::PAGES.len() - 1);
    crate::graphics::reset_all();
    crate::graphics::set_skip_textures(false);
    panel::accounts::tests::fill_empty();
    for _ in 0..3 {
        t += Duration::from_millis(1);
        run(w, h, t);
    }
    assert!(!is_typing());
    take_keyboard_request();
    let mut y = 150.0;
    while !is_typing() {
        assert!(y < 580.0, "no text field was found on the page");
        tap(140.0, y);
        t += Duration::from_millis(400);
        run(w, h, t);
        y += 12.0;
    }
    assert_eq!(take_keyboard_request(), Some(true));
    assert_eq!(take_keyboard_request(), None);
    text("se\ncretX");
    key(egui::Key::Backspace, true);
    for _ in 0..2 {
        t += Duration::from_millis(1);
        run(w, h, t);
    }
    assert_eq!(panel::accounts::tests::passphrase(), "secret");
    let above = ctx.memory(|m| m.area_rect(egui::Id::new("AgnesPlugin"))).unwrap();
    assert!(above.bottom() <= screen.height() / 2.0 + 1.0, "{above:?} is under the keyboard");

    set_visible(false);
    assert_eq!(take_keyboard_request(), Some(false));
    set_visible(true);
    for _ in 0..3 {
        t += Duration::from_millis(1);
        run(w, h, t);
    }
    assert!(!is_typing());
    assert_eq!(take_keyboard_request(), None);
    panel::open_page(0);

    assert!(hits(246.0, 300.0));
    assert!(!hits(1.0, 300.0));

    tap(246.0, 300.0);
    assert_eq!(lock(&EVENTS).len(), 4);
    t += Duration::from_millis(16);
    run(w, h, t);
    assert!(lock(&EVENTS).is_empty());

    set_visible(false);
    assert!(!hits(246.0, 300.0));
    assert!(hits(moved.x, moved.y));
    settle(w, h, &mut t);

    let two = [Finger { id: 0, x: 120.0, y: 200.0 }, Finger { id: 1, x: 300.0, y: 260.0 }];
    fingers(&two, t);
    poll_hold(t + gesture::HOLD);
    assert!(!is_visible());

    set_bubble_enabled(false);
    assert!(!hits(moved.x, moved.y));
    settle(w, h, &mut t);
    let out = run(w, h, t);
    assert!(ctx.tessellate(out.shapes, out.pixels_per_point).is_empty());
    fingers(&two, t);
    poll_hold(t + Duration::from_secs(2));
    assert!(!is_visible());
    poll_hold(t + gesture::HOLD);
    assert!(is_visible() && !unchanged(w, h));
    fingers(&[], t + gesture::HOLD);

    t += gesture::HOLD * 2;
    fingers(&two, t);
    poll_hold(t + gesture::HOLD);
    assert!(!is_visible());
    fingers(&[], t + gesture::HOLD);

    fingers(&two, t);
    set_bubble_enabled(true);
    poll_hold(t + gesture::HOLD);
    assert!(!is_visible() && hits(moved.x, moved.y));
}
