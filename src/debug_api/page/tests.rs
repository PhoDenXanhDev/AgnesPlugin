use super::*;

#[test]
fn include_lines_are_recognised_in_each_comment_style() {
    assert_eq!(
        include_target("    <!-- @include a/b.html -->"),
        Some("a/b.html")
    );
    assert_eq!(include_target("  /* @include a/b.css */"), Some("a/b.css"));
    assert_eq!(include_target("    // @include a/b.js"), Some("a/b.js"));
    assert_eq!(include_target("// include a/b.js"), None);
    assert_eq!(include_target("const x = 1; // @include a.js"), None);
}

#[test]
fn assembles_and_reports_missing_files() {
    let files = [("a.js", "let a = 1;"), ("b.css", "p {}\n")];
    let page = assemble(
        "<style>\n/* @include b.css */\n</style>\n// @include a.js\n",
        &files,
    )
    .unwrap();
    assert_eq!(page, "<style>\np {}\n</style>\nlet a = 1;\n");
    assert!(assemble("// @include missing.js", &files).is_err());
}

#[test]
fn real_dashboard_has_no_leftover_includes() {
    let page = assemble(SHELL, FILES).expect("every include file must exist");
    assert!(!page.contains("@include"));

    for id in [
        "panel-trace",
        "panel-dialogs",
        "panel-controller",
        "panel-requester",
        "panel-system",
    ] {
        assert!(page.contains(id), "missing {id}");
    }
    assert!(page.contains("startSession();"));

    assert_eq!(page.matches("<script>").count(), 1);
    assert_eq!(page.matches("<style>").count(), 1);
}

#[test]
fn mouse_page_assembles_with_login_and_scan() {
    let page = assemble(MOUSE_SHELL, FILES).expect("every include file must exist");
    assert!(!page.contains("@include"));
    for id in ["panel-mouse", "otp-form", "ms-scan", "/html/mouse/scan"] {
        assert!(page.contains(id), "missing {id}");
    }
    assert!(page.contains("startSession();"));
    assert_eq!(page.matches("<script>").count(), 1);
    assert_eq!(page.matches("<style>").count(), 1);
}
