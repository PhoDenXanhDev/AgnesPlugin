use super::*;

#[test]
fn home_tab_names_follow_home_top_state() {
    assert_eq!(
        home_tab_of_class("MyPageHomeTopUI"),
        Some(("MyPage", HOME_TAB_MY_PAGE))
    );
    assert_eq!(home_tab_of_class("RaceHomeTopUI"), Some(("Race", 4)));
    assert_eq!(home_tab_of_class("JukeboxHomeTopUI"), Some(("Jukebox", 10)));
    assert_eq!(home_tab_of_class("HomeTopUIBase"), None);
}
