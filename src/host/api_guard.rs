use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const HACHIMI_API: &[&str] = &[
    "hachimi_instance", "hachimi_get_interceptor", "interceptor_hook", "interceptor_hook_vtable",
    "interceptor_get_trampoline_addr", "interceptor_unhook", "il2cpp_resolve_symbol", "il2cpp_get_assembly_image",
    "il2cpp_get_class", "il2cpp_get_method", "il2cpp_get_method_overload", "il2cpp_get_method_addr",
    "il2cpp_get_method_overload_addr", "il2cpp_get_method_cached", "il2cpp_get_method_addr_cached",
    "il2cpp_find_nested_class", "il2cpp_resolve_icall", "il2cpp_class_get_methods", "il2cpp_get_field_from_name",
    "il2cpp_get_field_value", "il2cpp_set_field_value", "il2cpp_get_static_field_value",
    "il2cpp_set_static_field_value", "il2cpp_object_new", "il2cpp_unbox", "il2cpp_get_main_thread",
    "il2cpp_get_attached_threads", "il2cpp_schedule_on_thread", "il2cpp_create_array",
    "il2cpp_get_singleton_like_instance", "log", "gui_register_menu_item", "gui_register_menu_section",
    "gui_show_notification", "gui_ui_heading", "gui_ui_label", "gui_ui_small", "gui_ui_separator", "gui_ui_button",
    "gui_ui_small_button", "gui_ui_checkbox", "gui_ui_slider_u32", "gui_ui_slider_i32", "gui_ui_slider_f32",
    "gui_ui_drag_value_i32", "gui_ui_drag_value_f32", "gui_ui_enabled", "gui_ui_progress_bar", "gui_ui_image",
    "gui_ui_scroll_area", "gui_ui_vertical", "gui_ui_horizontal_wrapped", "gui_ui_group", "gui_ui_add_space",
    "gui_ui_with_layout", "gui_ui_collapsing_header", "gui_ui_tabs", "gui_ui_color_edit",
    "gui_ui_text_edit_singleline", "gui_ui_horizontal", "gui_ui_grid", "gui_ui_end_row", "gui_ui_colored_label",
    "gui_register_menu_item_icon", "gui_register_menu_section_with_icon", "gui_new_window_id", "gui_show_window",
    "gui_close_window", "android_dex_load", "android_dex_unload", "android_dex_call_static_noargs",
    "android_dex_call_static_string", "il2cpp_runtime_object_init", "il2cpp_string_new", "il2cpp_string_chars",
    "il2cpp_string_length", "gui_ui_combo_menu", "hachimi_register_on_game_initialized",
    "hachimi_register_present_callback", "gui_get_menu_width", "gui_set_menu_width", "hachimi_get_base_dir",
    "hachimi_get_data_path",
];

const NOT_ON_ANDROID: &[&str] = &[
    "src/debug_api/",
    "src/link/",
    "src/overlay/",
    "src/system/",
    "src/host/hachimi.rs",
    "src/host/android/",
    "src/host/api_guard.rs",
    "src/game_ui/click_log",
    "src/game_ui/mouse",
    "src/game_ui/photo",
    "src/game_ui/ui_map",
    "src/game_ui/window_tap",
    "src/telemetry/codec",
    "src/telemetry/shaders",
    "src/graphics/cameras",
];

fn android_table() -> BTreeSet<String> {
    include_str!("android/api.rs")
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix('"')?;
            let (name, tail) = rest.split_once('"')?;
            tail.trim_start().starts_with("=>").then(|| name.to_owned())
        })
        .collect()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("source folder").flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn requested_on_android() -> BTreeMap<&'static str, Vec<String>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    let mut requested: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    for file in files {
        let relative = file.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        if NOT_ON_ANDROID.iter().any(|skip| relative.starts_with(skip)) {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        for name in HACHIMI_API {
            if text.contains(&format!("\"{name}\"")) {
                requested.entry(name).or_default().push(relative.clone());
            }
        }
    }
    requested
}

#[test]
fn android_table_serves_only_hachimi_names() {
    let table = android_table();
    assert!(table.len() > 10, "could not read the table: {table:?}");
    let unknown: Vec<_> = table.iter().filter(|name| !HACHIMI_API.contains(&name.as_str())).collect();
    assert!(unknown.is_empty(), "not in Hachimi's plugin API: {unknown:?}");
}

#[test]
fn android_table_serves_every_hachimi_name_the_plugin_asks_for() {
    let table = android_table();
    let requested = requested_on_android();
    assert!(requested.contains_key("il2cpp_get_class"), "the source scan found nothing");
    let missing: Vec<_> = requested.iter().filter(|(name, _)| !table.contains(**name)).collect();
    assert!(missing.is_empty(), "asked for on Android but not served by the Android host: {missing:?}");
    let unused: Vec<_> = table.iter().filter(|name| !requested.contains_key(name.as_str())).collect();
    assert!(unused.is_empty(), "served by the Android host but never asked for: {unused:?}");
}
