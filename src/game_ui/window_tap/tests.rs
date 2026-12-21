use super::*;

#[test]
fn window_fraction_to_client_pixels() {
    assert_eq!(to_client(0.0, 0.0, 1920, 1080), Ok((0, 0)));
    assert_eq!(to_client(1.0, 1.0, 1920, 1080), Ok((1919, 1079)));

    assert_eq!(to_client(0.288, 0.827, 1920, 1080), Ok((553, 892)));
    assert!(to_client(1.2, 0.5, 1920, 1080).is_err());
    assert!(to_client(f64::NAN, 0.5, 1920, 1080).is_err());
    assert!(to_client(0.5, 0.5, 0, 1080).is_err());
}

#[test]
fn lparam_packs_x_low_y_high() {
    assert_eq!(lparam(553, 892), (892 << 16 | 553) as isize);
    assert_eq!(lparam(0, 0), 0);
}
