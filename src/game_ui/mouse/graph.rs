//! View graph: which view each button leads to, per view controller.

use super::*;

pub(super) const GRAPH_NODE_MS: u64 = 2_500;

pub(super) const GRAPH_MAX_NESTED: usize = 200;

pub(super) const GRAPH_METHOD_BUDGET: usize = 150;

pub(super) static VIEWS: Mutex<Option<std::sync::Arc<Views>>> = Mutex::new(None);

#[derive(Default)]
pub(super) struct Views {
    pub(super) names: HashMap<i64, String>,
    pub(super) controllers: HashMap<i64, String>,
}

pub(super) unsafe fn enum_values(scan: &mut Scan, class: *mut c_void) -> HashMap<i64, String> {
    let mut out = HashMap::new();
    let mut iter: *mut c_void = std::ptr::null_mut();
    loop {
        let f = (scan.rt.class_get_fields)(class, &mut iter);
        if f.is_null() {
            break;
        }
        let flags = (scan.rt.field_get_flags)(f);
        if flags & FIELD_ATTRIBUTE_STATIC == 0 || flags & FIELD_ATTRIBUTE_LITERAL == 0 {
            continue;
        }
        let mut buf = [0u8; 8];
        (scan.mapi.field_static_value)(f, buf.as_mut_ptr() as *mut c_void);
        let v = i32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as i64;
        out.entry(v)
            .or_insert_with(|| cstr((scan.rt.field_get_name)(f)));
    }
    out
}

pub(super) unsafe fn views(scan: &mut Scan, names: &[(String, usize)]) -> std::sync::Arc<Views> {
    let mut guard = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = guard.as_ref() {
        return v.clone();
    }
    let enum_class = names
        .iter()
        .find(|(n, _)| n.ends_with("SceneDefine.ViewId"))
        .map(|(_, c)| *c as *mut c_void);
    let v = std::sync::Arc::new(Views {
        names: enum_class.map(|c| enum_values(scan, c)).unwrap_or_default(),
        controllers: view_controllers(scan, names),
    });
    if !v.controllers.is_empty() {
        *guard = Some(v.clone());
    }
    v
}

/// Reads `SceneDefine.VIEW_DATA_DIC` to map each ViewId to the controller class the game builds for
/// it.
pub(super) unsafe fn view_controllers(scan: &mut Scan, names: &[(String, usize)]) -> HashMap<i64, String> {
    let mut out = HashMap::new();
    let Some(sd) = find_class(names, "Gallop.SceneDefine") else {
        return out;
    };
    let mut dict: *mut c_void = std::ptr::null_mut();
    let mut iter: *mut c_void = std::ptr::null_mut();
    loop {
        let f = (scan.rt.class_get_fields)(sd as *mut c_void, &mut iter);
        if f.is_null() {
            break;
        }
        if (scan.rt.field_get_flags)(f) & FIELD_ATTRIBUTE_STATIC != 0
            && cstr((scan.rt.field_get_name)(f)) == "VIEW_DATA_DIC"
        {
            (scan.mapi.field_static_value)(f, &mut dict as *mut *mut c_void as *mut c_void);
            break;
        }
    }
    if !object_readable(dict) {
        return out;
    }
    let mut entries = scan.ptr_field(dict, "_entries");
    if entries.is_null() {
        entries = scan.ptr_field(dict, "entries");
    }
    let count = scan
        .i32_field(dict, "_count")
        .or_else(|| scan.i32_field(dict, "count"))
        .unwrap_or(0)
        .max(0) as usize;
    if !object_readable(entries) {
        return out;
    }

    const STRIDE: usize = 0x18;
    let n = count.min(array_len(entries as *const u8)).min(4096);
    let base = (entries as *const u8).add(0x20);
    if !readable(base as *const c_void, n * STRIDE) {
        return out;
    }
    for i in 0..n {
        let e = base.add(i * STRIDE);
        let hash = std::ptr::read_unaligned(e as *const i32);
        if hash < 0 {
            continue;
        }
        let key = std::ptr::read_unaligned(e.add(8) as *const i32) as i64;
        let val = std::ptr::read_unaligned(e.add(0x10) as *const *mut c_void);
        let k = scan.class_of(val);
        if k.is_null() {
            continue;
        }

        let t = (scan.mapi.class_type)(k);
        if t.is_null() || (scan.rt.type_get_type)(t) != IL2CPP_TYPE_GENERICINST_U {
            continue;
        }
        let gc = std::ptr::read_unaligned(t as *const usize);
        if !readable(gc as *const c_void, 0x10) {
            continue;
        }
        let inst = std::ptr::read_unaligned((gc + 8) as *const usize);
        if !readable(inst as *const c_void, 0x10) {
            continue;
        }
        let argc = std::ptr::read_unaligned(inst as *const u32);
        let argv = std::ptr::read_unaligned((inst + 8) as *const usize);
        if argc == 0 || argc > 8 || !readable(argv as *const c_void, 8) {
            continue;
        }
        let arg0 = std::ptr::read_unaligned(argv as *const *const c_void);
        if !readable(arg0, 0x10) {
            continue;
        }
        let ctrl = (scan.rt.class_from_type)(arg0);
        if !ctrl.is_null() {
            out.insert(key, scan.class_name(ctrl));
        }
    }
    out
}

/// Outgoing edges from effects: (target class, kind, note).
pub(super) fn effect_targets(e: &Value, views: &Views) -> Vec<(String, &'static str, String)> {
    let kind = e["kind"].as_str().unwrap_or("");
    let label = e["label"].as_str().unwrap_or("");
    let (cls, method) = label.rsplit_once('.').unwrap_or(("", label));
    let mut out = Vec::new();
    match kind {
        "view" => {
            if let Some(v) = e["view_id"].as_i64() {
                let name = views.names.get(&v);
                match (views.controllers.get(&v), name) {
                    (Some(c), n) => out.push((
                        short_class(c).to_string(),
                        "view",
                        format!("ViewId.{} ({v})", n.map(String::as_str).unwrap_or("?")),
                    )),

                    (None, Some(n)) => out.push((
                        format!("{n}ViewController"),
                        "view",
                        format!("ViewId.{n} ({v}), guessed name"),
                    )),
                    (None, None) => out.push((
                        String::new(),
                        "view",
                        format!("{label}: ViewId {v} has no name"),
                    )),
                }
            }
            if let Some(rest) = method.strip_prefix("Goto").filter(|r| !r.is_empty()) {
                out.push((format!("{rest}ViewController"), "view", label.to_string()));
            }
            if out.is_empty() {
                out.push((String::new(), "view", format!("{label}: unknown ViewId")));
            }
        }
        "sequence" => {
            let short = cls.rsplit('.').next().unwrap_or(cls);
            if !short.is_empty() {
                out.push((short.to_string(), "sequence", label.to_string()));
            }
        }
        "dialog_open" | "dialog_ref" => {
            let is_dialog =
                |c: &str| c.starts_with("Dialog") && c != "DialogManager" && c != "DialogCommon";
            let short = cls.rsplit('.').next().unwrap_or(cls);
            if is_dialog(short) {
                out.push((short.to_string(), "dialog", label.to_string()));
            }
            for t in e["types"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if is_dialog(t) {
                    out.push((t.to_string(), "dialog", label.to_string()));
                }
            }
        }
        _ => {}
    }
    out
}

pub(super) fn dedup_effects(effects: &mut Vec<Value>) {
    let mut seen = HashSet::new();
    effects.retain(|e| {
        seen.insert(format!(
            "{}|{}|{}|{}",
            e["kind"], e["label"], e["args"], e["later"]
        ))
    });
}

/// One graph node: buttons wired in the class (nested and Gallop base classes included),
/// self-running methods with effects, unwired button fields and edges to other classes.
pub(super) unsafe fn graph_node(
    scan: &mut Scan,
    map: &mouse_code::MethodMap,
    index: &mouse_code::CodeIndex,
    names: &[(String, usize)],
    views: &Views,
    class: *mut c_void,
    node_ms: u64,
) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(node_ms);
    let full = scan.class_name(class);
    let mut owners: Vec<(usize, &str)> = vec![(class as usize, "self")];
    let prefix = format!("{full}.");
    let i = names.partition_point(|(n, _)| n.as_str() < prefix.as_str());
    for (_, c) in names[i..]
        .iter()
        .take_while(|(n, _)| n.starts_with(&prefix))
        .take(GRAPH_MAX_NESTED)
    {
        owners.push((*c, "nested"));
    }
    let mut k = (scan.rt.class_get_parent)(class);
    for _ in 0..16 {
        if k.is_null() {
            break;
        }
        let n = scan.class_name(k);
        if !n.starts_with("Gallop.") {
            break;
        }
        let canon = find_class(names, &n).unwrap_or(k as usize);
        owners.push((canon, "inherited"));
        k = (scan.rt.class_get_parent)(k);
    }

    let mut edges: Vec<Value> = Vec::new();
    let add_edges = |effects: &[Value], via: &str, edges: &mut Vec<Value>| {
        for e in effects {
            for (target, kind, note) in effect_targets(e, views) {
                let resolved = !target.is_empty() && find_class(names, &target).is_some();
                let key = json!({
                    "to": target, "kind": kind, "via": via, "note": note,
                    "later": e["later"], "resolved": resolved,
                });
                if !edges.contains(&key) {
                    edges.push(key);
                }
            }
        }
    };

    let mut buttons = Vec::new();
    let mut handled: HashSet<usize> = HashSet::new();
    let mut seen_bind = HashSet::new();
    let mut truncated = false;
    for (oc, relation) in owners.clone() {
        for b in index.bindings_of(oc) {
            if !seen_bind.insert((b.owner, b.button, b.handler)) {
                continue;
            }
            if std::time::Instant::now() > deadline {
                truncated = true;
                break;
            }
            let owner_class = mouse_code::method_class(b.owner) as *mut c_void;
            let button = scan
                .origin_text(map, b.button, owner_class)
                .unwrap_or_else(|| "?".to_string());
            let mut visited = HashSet::from([b.handler]);
            let mut budget = TRACE_BUDGET_PER_BUTTON;
            let mut effects = Vec::new();
            let tree = scan.trace_method(
                map,
                b.handler,
                std::ptr::null_mut(),
                0,
                &mut visited,
                &mut budget,
                &mut effects,
                false,
                deadline,
            );
            dedup_effects(&mut effects);
            add_edges(&effects, &format!("button {button}"), &mut edges);
            handled.insert(b.handler);
            let setter = map.method_at(b.setter).map(|m| scan.method_label(m));
            let caller = b.caller.map(|c| scan.method_label(c));
            buttons.push(json!({
                "button": button,
                "origin": (button == "?").then(|| format!("{:?}", b.button)),
                "bound_in": scan.method_label(b.owner),
                "caller": caller,
                "setter": setter,
                "handler": scan.method_label(b.handler),
                "relation": relation,
                "effects": effects,
                "tree": tree,
            }));
        }
    }

    let steps = graph_steps(
        scan,
        map,
        names,
        class,
        &full,
        &mut handled,
        &mut edges,
        &add_edges,
        node_ms * 2,
    );

    let mut auto = Vec::new();
    let mut iter: *mut c_void = std::ptr::null_mut();
    loop {
        let m = (scan.mapi.class_methods)(class, &mut iter);
        if m.is_null() {
            break;
        }
        let mi = m as usize;
        if handled.contains(&mi) {
            continue;
        }
        if std::time::Instant::now() > deadline {
            truncated = true;
            break;
        }
        let name = cstr((scan.mapi.get_name)(m));
        let mut visited = HashSet::from([mi]);
        let mut budget = GRAPH_METHOD_BUDGET;
        let mut effects = Vec::new();
        scan.trace_method(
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
        dedup_effects(&mut effects);
        if !effects.is_empty() {
            add_edges(&effects, &format!("method {name}"), &mut edges);
            auto.push(json!({ "method": name, "effects": effects }));
        }
    }

    let bound_text: Vec<String> = buttons
        .iter()
        .filter_map(|b| b["button"].as_str().map(str::to_string))
        .collect();
    let mut unbound = Vec::new();
    let mut k = class;
    while !k.is_null() {
        let declared = scan.class_name(k);
        if !declared.starts_with("Gallop.") {
            break;
        }
        let mut it: *mut c_void = std::ptr::null_mut();
        loop {
            let f = (scan.rt.class_get_fields)(k, &mut it);
            if f.is_null() {
                break;
            }
            if (scan.rt.field_get_flags)(f) & FIELD_ATTRIBUTE_STATIC != 0 {
                continue;
            }
            let ty = (scan.rt.field_get_type)(f);
            let tclass = if ty.is_null() {
                std::ptr::null_mut()
            } else {
                (scan.rt.class_from_type)(ty)
            };
            if tclass.is_null()
                || !scan
                    .rt
                    .ancestry(tclass)
                    .iter()
                    .any(|a| a == "UnityEngine.UI.Button")
            {
                continue;
            }
            let fname = cstr((scan.rt.field_get_name)(f));
            if !bound_text.iter().any(|t| t.split('.').any(|p| p == fname)) {
                unbound.push(json!({
                    "field": fname,
                    "type": short_class(&scan.class_name(tclass)).to_string(),
                    "declared_in": short_class(&declared).to_string(),
                }));
            }
        }
        k = (scan.rt.class_get_parent)(k);
    }

    json!({
        "class": full,
        "buttons": buttons,
        "steps": steps,
        "auto": auto,
        "unbound_buttons": unbound,
        "edges": edges,
        "truncated": truncated,
    })
}

/// Constant-to-method tables a class registers in code (e.g. sequence steps); each method is traced
/// like a button.
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn graph_steps(
    scan: &mut Scan,
    map: &mouse_code::MethodMap,
    names: &[(String, usize)],
    class: *mut c_void,
    full: &str,
    handled: &mut HashSet<usize>,
    edges: &mut Vec<Value>,
    add_edges: &dyn Fn(&[Value], &str, &mut Vec<Value>),
    steps_ms: u64,
) -> Vec<Value> {
    use mouse_code::Origin as O;
    let mut found: Vec<(String, i64, usize, String)> = Vec::new();
    let mut iter: *mut c_void = std::ptr::null_mut();
    loop {
        let m = (scan.mapi.class_methods)(class, &mut iter);
        if m.is_null() {
            break;
        }
        let code = std::ptr::read_unaligned(m as *const usize);
        if code == 0 {
            continue;
        }
        let a = mouse_code::analyze(map, code);

        let all = a
            .calls
            .iter()
            .filter(|c| !map.is_setter(c.callee))
            .map(|c| c.args)
            .chain(a.other_calls.iter().copied());
        for args in all {
            let (O::Imm(key), O::Delegate(h)) = (args[1], args[2]) else {
                continue;
            };
            let off = match args[0] {
                O::Field(off) => off,

                o @ O::Alloc(_) => match a
                    .stores
                    .iter()
                    .find(|st| st.base == O::This && st.value == o)
                {
                    Some(st) => st.off,
                    None => continue,
                },
                _ => continue,
            };
            let table = scan
                .field_name_at(class, off)
                .unwrap_or_else(|| format!("+{off:#x}"));
            if !found
                .iter()
                .any(|(t, k, hh, _)| *t == table && *k == key && *hh == h)
            {
                let mname = cstr((scan.mapi.get_name)(m));
                found.push((table, key, h, mname));
            }
        }
    }
    if found.is_empty() {
        return Vec::new();
    }

    let prefix = format!("{full}.");
    let i = names.partition_point(|(n, _)| n.as_str() < prefix.as_str());
    let mut best: HashMap<i64, String> = HashMap::new();
    let mut best_hits = 0;
    for (_, c) in names[i..]
        .iter()
        .take_while(|(n, _)| n.starts_with(&prefix))
        .take(GRAPH_MAX_NESTED)
    {
        if !(scan.rt.class_is_enum)(*c as *const c_void) {
            continue;
        }
        let vals = enum_values(scan, *c as *mut c_void);
        let hits = found
            .iter()
            .filter(|(_, k, _, _)| vals.contains_key(k))
            .count();
        if hits > best_hits {
            best_hits = hits;
            best = vals;
        }
    }
    found.sort_by_key(|(t, k, _, _)| (t.clone(), *k));
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(steps_ms);
    let mut out = Vec::new();
    for (table, key, h, registered_in) in found {
        let name = best.get(&key).cloned().unwrap_or_else(|| key.to_string());
        let mut visited = HashSet::from([h]);
        let mut budget = TRACE_BUDGET_PER_BUTTON;
        let mut effects = Vec::new();
        let tree = scan.trace_method(
            map,
            h,
            std::ptr::null_mut(),
            0,
            &mut visited,
            &mut budget,
            &mut effects,
            false,
            deadline,
        );
        dedup_effects(&mut effects);
        add_edges(&effects, &format!("step {name}"), edges);
        handled.insert(h);
        out.push(json!({
            "table": table,
            "key": key,
            "name": name,
            "handler": scan.method_label(h),
            "registered_in": registered_in,
            "effects": effects,
            "tree": tree,
        }));
    }
    out
}

/// `mouse/graph`: breadth-first walk from class `start` along view-change and dialog edges. Writes
/// a file and returns a summary.
pub(crate) fn mouse_graph(
    start: &str,
    max_nodes: usize,
    max_depth: usize,
) -> Result<Value, String> {
    let map = map_or_building()?;
    let index = index_or_building()?;
    let started = std::time::Instant::now();
    let wanted = start.to_string();
    let map_c = map.clone();
    let (names, views, first) = on_main(
        move || unsafe {
            let api = API.ok_or("API not ready")?;
            let mapi = method_api(&api)?;
            with_rt(|rt| {
                let mut scan = Scan::new(rt, mapi);
                let names = class_names(&mut scan, &map_c);
                let views = views(&mut scan, &names);
                let first = find_class(&names, &wanted).ok_or(format!("no class {wanted}"))?;
                Ok((names, views, first))
            })
        },
        30_000,
    )??;

    let mut queue = std::collections::VecDeque::from([(first, 0usize, String::new())]);
    let mut seen = HashSet::from([first]);
    let mut nodes: Vec<Value> = Vec::new();
    while let Some((class, depth, from)) = queue.pop_front() {
        if nodes.len() >= max_nodes {
            break;
        }
        let (map_c, index_c, names_c, views_c) =
            (map.clone(), index.clone(), names.clone(), views.clone());
        let node = on_main(
            move || unsafe {
                let api = API.ok_or("API not ready")?;
                let mapi = method_api(&api)?;
                with_rt(|rt| {
                    let mut scan = Scan::new(rt, mapi);
                    scan.names = Some(names_c.clone());
                    Ok(graph_node(
                        &mut scan,
                        &map_c,
                        &index_c,
                        &names_c,
                        &views_c,
                        class as *mut c_void,
                        GRAPH_NODE_MS,
                    ))
                })
            },
            20_000,
        );
        let mut node = match node {
            Ok(Ok(v)) => v,
            Ok(Err(e)) | Err(e) => json!({ "class_ptr": class, "error": e }),
        };
        node["depth"] = json!(depth);
        node["from"] = json!(from);
        let here = node["class"].as_str().unwrap_or("").to_string();

        let edges = if depth < max_depth {
            node["edges"].as_array().cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        for e in edges {
            let to = e["to"].as_str().unwrap_or("");
            if to.is_empty() {
                continue;
            }
            if let Some(c) = find_class(&names, to) {
                if seen.insert(c) {
                    queue.push_back((c, depth + 1, short_class(&here).to_string()));
                }
            }
        }
        nodes.push(node);
    }
    let pending: Vec<String> = queue
        .iter()
        .filter_map(|(c, _, _)| {
            names
                .iter()
                .find(|(_, p)| p == c)
                .map(|(n, _)| short_class(n).to_string())
        })
        .collect();
    let full = json!({
        "start": start,
        "max_depth": max_depth,
        "captured_ms": now_millis(),
        "elapsed_ms": started.elapsed().as_millis() as u64,
        "view_ids": views.names.len(),
        "view_controllers": views.controllers.len(),
        "nodes": nodes,
        "not_visited": pending,
    });
    let path = write_output(&format!("graph-{start}"), &full)?;
    let summary: Vec<Value> = nodes
        .iter()
        .map(|n| {
            let edges: Vec<String> = n["edges"]
                .as_array()
                .into_iter()
                .flatten()
                .take(40)
                .map(|e| {
                    format!(
                        "{} -> {}{}",
                        e["via"].as_str().unwrap_or(""),
                        e["to"].as_str().filter(|t| !t.is_empty()).unwrap_or("?"),
                        if e["resolved"].as_bool() == Some(true) {
                            ""
                        } else {
                            " (?)"
                        }
                    )
                })
                .collect();
            json!({
                "class": short_class(n["class"].as_str().unwrap_or("?")),
                "depth": n["depth"],
                "buttons": n["buttons"].as_array().map(Vec::len),
                "unbound": n["unbound_buttons"].as_array().map(Vec::len),
                "edges": edges,
                "error": n.get("error"),
            })
        })
        .collect();
    Ok(json!({
        "path": path,
        "nodes": summary,
        "not_visited": pending.len(),
        "elapsed_ms": started.elapsed().as_millis() as u64,
    }))
}
