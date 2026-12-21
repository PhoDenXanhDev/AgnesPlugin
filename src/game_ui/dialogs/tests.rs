use super::*;

fn il2cpp_string(text: &str) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut buf = vec![0u8; 0x14 + units.len() * 2];
    buf[0x10..0x14].copy_from_slice(&(units.len() as i32).to_le_bytes());
    for (i, u) in units.iter().enumerate() {
        buf[0x14 + i * 2..0x14 + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
    }
    buf
}

fn cap(source: &'static str, text: &str) -> DialogCapture {
    DialogCapture {
        source,
        text: text.to_owned(),
        ..Default::default()
    }
}

#[test]
fn dedupes_by_content_and_merges_sources() {
    let mut store = DialogStore::default();
    assert!(store
        .record(cap("PushDialog", "Quit the game?"), 10)
        .is_some());
    assert!(store
        .record(cap("PushSystemDialog", "Quit the game?"), 20)
        .is_none());
    assert!(store.record(cap("PushDialog", "Other"), 30).is_some());
    assert_eq!(store.entries.len(), 2);
    let first = &store.entries[0];
    assert_eq!(
        (first.count, first.first_seen_ms, first.last_seen_ms),
        (2, 10, 20)
    );
    assert_eq!(first.sources, vec!["PushDialog", "PushSystemDialog"]);
    assert_eq!((store.stats.pushes, store.stats.unique), (3, 2));
}

#[test]
fn same_text_different_buttons_is_a_different_dialog() {
    let mut store = DialogStore::default();
    let mut a = cap("PushDialog", "Are you sure?");
    a.right_button = "Yes".into();
    let mut b = cap("PushDialog", "Are you sure?");
    b.right_button = "Delete".into();
    assert!(store.record(a, 1).is_some());
    assert!(store.record(b, 2).is_some());
}

#[test]
fn empty_dialogs_are_counted_but_not_stored() {
    let mut store = DialogStore::default();
    assert!(store
        .record(
            DialogCapture {
                source: "PushDialog",
                ..Default::default()
            },
            1
        )
        .is_none());
    assert_eq!((store.stats.pushes, store.entries.len()), (1, 0));
}

#[test]
fn txt_line_matches_requested_format() {
    let mut store = DialogStore::default();
    let mut c = cap("PushDialog", "An \"odd\" error\nback to title");
    c.title = "Error".into();
    let entry = store.record(c, 1).unwrap();
    assert_eq!(
        txt_line(&entry),
        r#"["Error"] ["An \"odd\" error\nback to title"] []"#
    );
}

fn open_cap(title: &str, text: &str) -> DialogCapture {
    DialogCapture {
        source: "PushDialog",
        title: title.into(),
        text: text.into(),
        ..Default::default()
    }
}

#[test]
fn active_dialog_opens_and_closes_by_pointer() {
    let mut a = ActiveStore::default();
    a.open(open_cap("Confirm", "Delete?"), 0x1000, 0x2000, 10);
    a.open(open_cap("Notice", "Saved"), 0x3000, 0x4000, 20);
    assert_eq!(a.list.len(), 2);

    a.close(0x2000, 0);
    assert_eq!(a.list.len(), 1);
    assert_eq!(a.list[0].text, "Saved");

    a.close(0x9999, 0x3000);
    assert!(a.list.is_empty());

    a.close(0x1, 0x2);
}

#[test]
fn pushing_same_object_again_updates_instead_of_duplicating() {
    let mut a = ActiveStore::default();
    a.open(open_cap("T", "x"), 0x1000, 0x2000, 10);
    let mut again = open_cap("T", "x");
    again.right_button = "OK".into();
    a.open(again, 0x1000, 0x2000, 30);
    assert_eq!(a.list.len(), 1);
    assert_eq!(a.list[0].right_button, "OK");
    assert_eq!(a.list[0].opened_ms, 10);
}

#[test]
fn error_popup_without_object_is_matched_by_content_then_closes() {
    let mut a = ActiveStore::default();
    let mut err = open_cap("Error", "Returning to title screen.");
    err.source = "PushErrorCommon";
    err.popup_type = Some(0);
    a.open(err, 0, 0, 10);
    let mut real = open_cap("Error", "Returning to title screen.");
    real.right_button = "OK".into();
    a.open(real, 0x1000, 0x2000, 11);
    assert_eq!(a.list.len(), 1, "merged into the existing entry");
    assert_eq!(a.list[0].source, "PushErrorCommon");
    assert_eq!(a.list[0].right_button, "OK");
    a.close(0x2000, 0);
    assert!(a.list.is_empty());
}

#[test]
fn unmatched_error_popup_expires_but_matched_ones_do_not() {
    let mut a = ActiveStore::default();
    let mut err = open_cap("Error", "lost");
    err.source = "PushErrorCommon";
    a.open(err, 0, 0, 0);
    a.open(open_cap("T", "kept"), 0x1000, 0x2000, 0);
    a.prune(UNMATCHED_TTL_MS - 1);
    assert_eq!(a.list.len(), 2);
    a.prune(UNMATCHED_TTL_MS);
    assert_eq!(a.list.len(), 1);
    assert_eq!(a.list[0].text, "kept");
}

#[test]
fn active_list_is_capped_and_clear_all_works() {
    let mut a = ActiveStore::default();
    for i in 0..MAX_ACTIVE + 3 {
        a.open(
            open_cap("T", &format!("m{i}")),
            0x1000 + i * 8,
            0x9000 + i * 8,
            i as u64,
        );
    }
    assert_eq!(a.list.len(), MAX_ACTIVE);
    assert_eq!(a.list[0].text, "m3", "drops the oldest one");
    a.list.clear();
    assert!(a.list.is_empty());
}

#[test]
fn store_is_capped() {
    let mut store = DialogStore::default();
    for i in 0..MAX_ENTRIES + 5 {
        store.record(cap("PushDialog", &format!("msg {i}")), i as u64);
    }
    assert_eq!(store.entries.len(), MAX_ENTRIES);
    assert_eq!(store.stats.dropped, 5);

    store.record(cap("PushDialog", "msg 0"), 99_999);
    assert_eq!(store.entries[0].count, 2);
}

#[test]
fn reads_il2cpp_strings_including_long_and_invalid() {
    let s = il2cpp_string("Hello ✓");
    assert_eq!(unsafe { read_dialog_string(s.as_ptr()) }, "Hello ✓");
    let long = "a".repeat(3000);
    let l = il2cpp_string(&long);
    assert_eq!(unsafe { read_dialog_string(l.as_ptr()) }.len(), 3000);
    let too_long = il2cpp_string(&"a".repeat(MAX_STRING_CHARS as usize + 1));
    assert_eq!(unsafe { read_dialog_string(too_long.as_ptr()) }, "");
    assert_eq!(unsafe { read_dialog_string(std::ptr::null()) }, "");
    assert_eq!(unsafe { read_dialog_string(0x10 as *const u8) }, "");
    let mut neg = il2cpp_string("x");
    neg[0x10..0x14].copy_from_slice(&(-1i32).to_le_bytes());
    assert_eq!(unsafe { read_dialog_string(neg.as_ptr()) }, "");
}

#[test]
fn captures_fields_from_data_layout() {
    let title = il2cpp_string("Confirm");
    let text = il2cpp_string("Delete this deck?");
    let footer = il2cpp_string("Cannot be undone");
    let left = il2cpp_string("Cancel");
    let center = il2cpp_string("Mid");
    let right = il2cpp_string("Delete");
    let mut obj = vec![0u8; 0x150];
    let put_ptr = |obj: &mut Vec<u8>, off: usize, p: &Vec<u8>| {
        obj[off..off + 8].copy_from_slice(&(p.as_ptr() as usize).to_le_bytes());
    };
    put_ptr(&mut obj, OFF_TITLE, &title);
    put_ptr(&mut obj, OFF_TEXT, &text);
    put_ptr(&mut obj, OFF_FOOTER, &footer);
    put_ptr(&mut obj, OFF_LEFT_BUTTON, &left);
    put_ptr(&mut obj, OFF_CENTER_BUTTON, &center);
    put_ptr(&mut obj, OFF_RIGHT_BUTTON, &right);
    obj[OFF_FORM_TYPE..OFF_FORM_TYPE + 4].copy_from_slice(&6i32.to_le_bytes());
    obj[OFF_DIALOG_TYPE..OFF_DIALOG_TYPE + 4].copy_from_slice(&2i32.to_le_bytes());

    let got = unsafe { capture_data("PushDialog", obj.as_ptr()) }.unwrap();
    assert_eq!(got.title, "Confirm");
    assert_eq!(got.text, "Delete this deck?");
    assert_eq!(got.footer, "Cannot be undone");
    assert_eq!(got.left_button, "Cancel");
    assert_eq!(got.center_button, "Mid");
    assert_eq!(got.right_button, "Delete");
    assert_eq!((got.form_type, got.dialog_type), (Some(6), Some(2)));
    assert!(unsafe { capture_data("PushDialog", std::ptr::null()) }.is_none());
}
