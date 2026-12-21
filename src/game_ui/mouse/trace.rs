//! Callback tracing: follows a button's listeners into the methods they call.

use super::*;

pub(super) const MAX_TRACE_DEPTH: usize = 5;

pub(super) const TRACE_BUDGET_PER_BUTTON: usize = 400;

pub(super) const TRACE_DEADLINE_MS: u64 = 4_000;

pub(super) const MAX_STATIC_CALLBACKS: usize = 6;

/// Fields of one class and the call/effect tree of each method (no live object needed).
pub(super) unsafe fn trace_class(
    scan: &mut Scan,
    map: &mouse_code::MethodMap,
    class: *mut c_void,
    method_filter: Option<&str>,
    deadline: std::time::Instant,
) -> Value {
    let mut fields = Vec::new();
    let mut k = class;
    while !k.is_null() {
        let declared = scan.class_name(k);
        if declared.starts_with("UnityEngine.") || declared.starts_with("System.") {
            break;
        }
        let mut iter: *mut c_void = std::ptr::null_mut();
        loop {
            let f = (scan.rt.class_get_fields)(k, &mut iter);
            if f.is_null() {
                break;
            }
            let ty = (scan.rt.field_get_type)(f);
            let tclass = if ty.is_null() {
                std::ptr::null_mut()
            } else {
                (scan.rt.class_from_type)(ty)
            };
            let is_static = (scan.rt.field_get_flags)(f) & FIELD_ATTRIBUTE_STATIC != 0;
            fields.push(json!({
                "name": cstr((scan.rt.field_get_name)(f)),
                "type": short_class(&scan.class_name(tclass)).to_string(),
                "static": is_static,
                "offset": if is_static { Value::Null } else { json!(format!("{:#x}", (scan.rt.field_get_offset)(f))) },
                "declared_in": short_class(&declared).to_string(),
            }));
        }
        k = (scan.rt.class_get_parent)(k);
    }
    let mut methods = Vec::new();
    let mut iter: *mut c_void = std::ptr::null_mut();
    loop {
        let m = (scan.mapi.class_methods)(class, &mut iter);
        if m.is_null() {
            break;
        }
        let mi = m as usize;
        let name = cstr((scan.mapi.get_name)(m));
        if method_filter.is_some_and(|f| f != name) {
            continue;
        }
        let mut visited = HashSet::from([mi]);
        let mut budget = TRACE_BUDGET_PER_BUTTON * 2;
        let mut effects = Vec::new();
        let tree = scan.trace_method(
            map,
            mi,
            std::ptr::null_mut(),
            0,
            &mut visited,
            &mut budget,
            &mut effects,
            false,
            deadline,
        );
        let mut seen = HashSet::new();
        effects.retain(|e| {
            seen.insert(format!(
                "{}|{}|{}|{}",
                e["kind"], e["label"], e["args"], e["later"]
            ))
        });
        methods.push(json!({ "method": name, "effects": effects, "tree": tree }));
    }
    json!({ "class": scan.class_name(class), "fields": fields, "methods": methods })
}

pub(crate) fn mouse_trace(class: &str, method: Option<&str>) -> Result<Value, String> {
    let map = map_or_building()?;
    let wanted = class.to_string();
    let method = method.map(str::to_string);
    let full = on_main(
        move || unsafe {
            let api = API.ok_or("API not ready")?;
            let mapi = method_api(&api)?;
            with_rt(|rt| {
                let mut scan = Scan::new(rt, mapi);
                let names = class_names(&mut scan, &map);
                let short_eq = |n: &str| n == wanted || short_class(n) == wanted;
                let hits: Vec<usize> = names
                    .iter()
                    .filter(|(n, _)| short_eq(n))
                    .map(|(_, c)| *c)
                    .collect();
                let Some(&class) = hits.first() else {
                    return Err(format!("no class {wanted}"));
                };
                let deadline = std::time::Instant::now() + std::time::Duration::from_millis(15_000);
                let mut v = trace_class(
                    &mut scan,
                    &map,
                    class as *mut c_void,
                    method.as_deref(),
                    deadline,
                );
                v["same_name_classes"] = json!(hits.len());
                v["captured_ms"] = json!(now_millis());
                Ok(v)
            })
        },
        30_000,
    )??;
    let name = full["class"].as_str().unwrap_or(class).to_string();
    let path = write_output(&format!("trace-{name}"), &full)?;
    let methods = full["methods"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let summary: Vec<Value> = methods
        .iter()
        .filter(|m| m["effects"].as_array().is_some_and(|e| !e.is_empty()))
        .map(|m| json!({ "method": m["method"], "effects": m["effects"].as_array().map(Vec::len) }))
        .collect();
    Ok(json!({
        "class": name,
        "path": path,
        "fields": full["fields"].as_array().map(Vec::len),
        "methods": methods.len(),
        "with_effects": summary,
    }))
}
