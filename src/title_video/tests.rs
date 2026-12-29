use super::player::{cover, Rect};
use super::*;

#[test]
fn only_the_title_video_opens_the_title_screen() {
    for path in [
        "C:/Game/StreamingAssets/PreinResource/Movie/m/Title/title_movie_01_landscape.usm",
        "PreinResource/Movie/m/Title/title_movie_01.usm",
        r"D:\hachimi\tl\assets\movies\title\title_movie_01_landscape.usm",
    ] {
        assert!(is_title(path), "{path}");
    }
    for path in ["", "Movie/m/Tutorial/tutorial_movie_01.usm", "Movie/m/Race/RaceTitle/mov_race_rt_0001_01.usm", "title_movie_01.usm.bak"] {
        assert!(!is_title(path), "{path}");
    }
}

#[test]
fn only_an_mp4_that_exists_is_taken() {
    let dir = std::env::temp_dir().join(format!("agnes-title-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let good = write("video thử.mp4", b"\0\0\0\x20ftypisom\0\0\x02\0");
    assert_eq!(check(&good).as_deref(), Ok(good.to_str().unwrap()));
    for path in [write("a.mp4", b"CRID\0\0\x07\xf8\0\x18"), write("b.mp4", b"\0\0"), write("c.mp4", b"")] {
        assert_eq!(check(&path).unwrap_err(), "This is not an .mp4 video.");
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(check(&good).unwrap_err(), "The file is gone.");
}

#[test]
fn the_video_fills_the_box_and_is_never_stretched() {
    let full = Rect { x: -960.0, y: -540.0, width: 1920.0, height: 1080.0 };
    assert_eq!(cover(full, 1280, 720), Rect { x: 0.0, y: 0.0, width: 1.0, height: 1.0 });
    for (width, height) in [(720, 1600), (3440, 1440), (640, 480), (1000, 1000)] {
        let uv = cover(full, width, height);
        let part = (uv.width * width as f32) / (uv.height * height as f32);
        assert!((part - 1920.0 / 1080.0).abs() < 0.001, "{width} x {height}: {uv:?}");
        assert!((uv.x * 2.0 + uv.width - 1.0).abs() < 0.001 && (uv.y * 2.0 + uv.height - 1.0).abs() < 0.001, "{uv:?}");
        assert!((uv.width - 1.0).abs() < 0.001 || (uv.height - 1.0).abs() < 0.001, "{uv:?}");
        assert!(uv.width <= 1.001 && uv.height <= 1.001, "{uv:?}");
    }
    assert_eq!(cover(Rect::default(), 1280, 720), cover(full, 0, 0));
}

#[test]
fn title_bgm_is_skipped_only_when_the_custom_video_is_on() {
    assert!(!skip_bgm(100000000));
    with(|s| s.settings.enabled = true);
    assert!(skip_bgm(100000000) && skip_bgm(100000001));
    assert!(!skip_bgm(100000002));
}

#[test]
fn old_settings_files_leave_the_title_video_off() {
    assert_eq!(serde_json::from_str::<Settings>("{}").unwrap(), Settings::default());
    assert!(!Settings::default().enabled);
}
