//! Atlas: a background crawl of every view graph, saved to disk.

use super::*;

pub(super) const ATLAS_PAUSE_MS: u64 = 40;

pub(super) const ATLAS_CHECKPOINT: usize = 100;

pub(super) static ATLAS: Mutex<Option<AtlasStatus>> = Mutex::new(None);

pub(super) static ATLAS_STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Default, Clone)]
pub(super) struct AtlasStatus {
    pub(super) state: String,
    pub(super) done: usize,
    pub(super) total: usize,
    pub(super) current: String,
    pub(super) path: Option<String>,
    pub(super) errors: usize,
    pub(super) started_ms: u64,
    pub(super) elapsed_ms: u64,
    pub(super) message: String,
}

pub(super) fn atlas_set(f: impl FnOnce(&mut AtlasStatus)) {
    let mut g = ATLAS.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(AtlasStatus::default));
}

pub(super) fn atlas_status() -> Value {
    let g = ATLAS.lock().unwrap_or_else(|e| e.into_inner());
    match g.as_ref() {
        None => json!({ "state": "idle" }),
        Some(s) => json!({
            "state": s.state, "done": s.done, "total": s.total, "current": s.current,
            "path": s.path, "errors": s.errors, "started_ms": s.started_ms,
            "elapsed_ms": s.elapsed_ms, "message": s.message,
        }),
    }
}

pub(super) fn index_or_building() -> Result<std::sync::Arc<mouse_code::CodeIndex>, String> {
    mouse_code::index().ok_or_else(|| {
        let s = mouse_code::map_status();
        format!(
            "method table not ready: code index {} ({}/{} methods), try again later",
            s["index"]["state"].as_str().unwrap_or("?"),
            s["index"]["methods"],
            s["index"]["total"]
        )
    })
}

pub(super) fn atlas_kind(full: &str, parts: bool) -> Option<&'static str> {
    if !full.starts_with("Gallop.") || full.contains('<') || full.contains('`') {
        return None;
    }
    let last = full.rsplit('.').next().unwrap_or(full);
    if last.ends_with("ViewController") {
        Some("view")
    } else if last.starts_with("Dialog") && last.len() > 6 && last != "DialogManager" {
        Some("dialog")
    } else if last.ends_with("Sequence") {
        Some("sequence")
    } else if parts && last.ends_with("Parts") {
        Some("parts")
    } else {
        None
    }
}

pub(crate) fn mouse_atlas(
    action: &str,
    node_ms: u64,
    parts: bool,
    trees: bool,
) -> Result<Value, String> {
    match action {
        "status" => return Ok(atlas_status()),
        "stop" => {
            ATLAS_STOP.store(true, std::sync::atomic::Ordering::SeqCst);
            return Ok(atlas_status());
        }
        "start" => {}
        _ => return Err("action: start | status | stop".into()),
    }
    {
        let g = ATLAS.lock().unwrap_or_else(|e| e.into_inner());
        if g.as_ref()
            .is_some_and(|s| s.state == "preparing" || s.state == "running")
        {
            drop(g);
            return Ok(atlas_status());
        }
    }
    let map = map_or_building()?;
    let index = index_or_building()?;
    ATLAS_STOP.store(false, std::sync::atomic::Ordering::SeqCst);
    atlas_set(|s| {
        *s = AtlasStatus {
            state: "preparing".into(),
            started_ms: now_millis(),
            ..Default::default()
        }
    });
    std::thread::Builder::new()
        .name("agnes-mouse-atlas".into())
        .spawn(move || {
            let started = std::time::Instant::now();
            let result = atlas_run(map, index, node_ms, parts, trees, started);
            atlas_set(|s| {
                s.elapsed_ms = started.elapsed().as_millis() as u64;
                s.current.clear();
                match result {
                    Ok((path, stopped)) => {
                        s.path = Some(path);
                        s.state = if stopped { "stopped" } else { "done" }.into();
                    }
                    Err(e) => {
                        s.state = "error".into();
                        s.message = e;
                    }
                }
            });
        })
        .map_err(|e| e.to_string())?;
    Ok(atlas_status())
}

/// Builds the atlas: view controllers in ViewId order, then dialogs, sequences and parts.
pub(super) fn atlas_run(
    map: std::sync::Arc<mouse_code::MethodMap>,
    index: std::sync::Arc<mouse_code::CodeIndex>,
    node_ms: u64,
    parts: bool,
    trees: bool,
    started: std::time::Instant,
) -> Result<(String, bool), String> {
    let stamp = now_millis();
    let map_c = map.clone();

    let (names, views, list) = on_main(
        move || unsafe {
            let api = API.ok_or("API not ready")?;
            let mapi = method_api(&api)?;
            with_rt(|rt| {
                let mut scan = Scan::new(rt, mapi);
                let names = class_names(&mut scan, &map_c);
                let views = views(&mut scan, &names);
                let mut list: Vec<(usize, &'static str)> = Vec::new();
                let mut seen = HashSet::new();
                let mut ctrl: Vec<(&i64, &String)> = views.controllers.iter().collect();
                ctrl.sort();
                for (_, c) in ctrl {
                    if let Some(k) = find_class(&names, c) {
                        if seen.insert(k) {
                            list.push((k, "view"));
                        }
                    }
                }
                let order = |k: &str| match k {
                    "view" => 0,
                    "dialog" => 1,
                    "sequence" => 2,
                    _ => 3,
                };
                let mut rest: Vec<(usize, &'static str, &str)> = Vec::new();
                for (n, c) in names.iter() {
                    let Some(kind) = atlas_kind(n, parts) else {
                        continue;
                    };
                    let k = *c as *const c_void;
                    if (scan.rt.class_is_enum)(k) || (scan.rt.class_is_valuetype)(k) {
                        continue;
                    }
                    if seen.insert(*c) {
                        rest.push((*c, kind, n.as_str()));
                    }
                }
                rest.sort_by_key(|(_, kind, n)| (order(kind), *n));
                list.extend(rest.into_iter().map(|(c, k, _)| (c, k)));
                Ok((names, views, list))
            })
        },
        60_000,
    )??;

    let mut ids_of: HashMap<String, Vec<Value>> = HashMap::new();
    let mut view_list: Vec<Value> = Vec::new();
    let mut all_ids: Vec<&i64> = views.names.keys().chain(views.controllers.keys()).collect();
    all_ids.sort();
    all_ids.dedup();
    for id in all_ids {
        let name = views.names.get(id);
        let ctrl = views.controllers.get(id);
        if let Some(c) = ctrl {
            ids_of
                .entry(c.clone())
                .or_default()
                .push(json!({ "id": id, "name": name }));
        }
        view_list
            .push(json!({ "id": id, "name": name, "controller": ctrl.map(|c| short_class(c)) }));
    }

    atlas_set(|s| {
        s.state = "running".into();
        s.total = list.len();
    });
    let mut nodes: Vec<Value> = Vec::new();
    let mut errors = 0usize;
    let mut stopped = false;
    let name_of = |c: usize| {
        names
            .iter()
            .find(|(_, p)| *p == c)
            .map(|(n, _)| n.clone())
            .unwrap_or_default()
    };
    let write = |nodes: &[Value], partial: bool| {
        write_output(
            &format!("atlas-{stamp}"),
            &json!({
                "start": "atlas",
                "atlas": true,
                "partial": partial,
                "parts": parts,
                "node_ms": node_ms,
                "captured_ms": now_millis(),
                "elapsed_ms": started.elapsed().as_millis() as u64,
                "view_ids": views.names.len(),
                "view_controllers": views.controllers.len(),
                "views": view_list,
                "nodes": nodes,
                "not_visited": [],
            }),
        )
    };
    for (i, (class, kind)) in list.iter().copied().enumerate() {
        if ATLAS_STOP.load(std::sync::atomic::Ordering::SeqCst) {
            stopped = true;
            break;
        }
        let cname = name_of(class);
        atlas_set(|s| {
            s.done = i;
            s.current = short_class(&cname).to_string();
            s.errors = errors;
            s.elapsed_ms = started.elapsed().as_millis() as u64;
        });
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
                        node_ms,
                    ))
                })
            },
            node_ms * 3 + 10_000,
        );
        let mut node = match node {
            Ok(Ok(v)) => v,
            Ok(Err(e)) | Err(e) => {
                errors += 1;
                json!({ "class": cname, "error": e, "buttons": [], "steps": [], "auto": [], "edges": [], "unbound_buttons": [] })
            }
        };
        if !trees {
            for key in ["buttons", "steps"] {
                if let Some(arr) = node[key].as_array_mut() {
                    for b in arr {
                        if let Some(o) = b.as_object_mut() {
                            o.remove("tree");
                        }
                    }
                }
            }
        }
        node["kind"] = json!(kind);
        node["depth"] = json!(0);
        node["from"] = json!("");
        if let Some(ids) = ids_of.get(&cname) {
            node["view_ids"] = json!(ids);
        }
        nodes.push(node);
        if nodes.len() % ATLAS_CHECKPOINT == 0 {
            if let Ok(p) = write(&nodes, true) {
                atlas_set(|s| s.path = Some(p));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(ATLAS_PAUSE_MS));
    }
    atlas_set(|s| {
        s.done = nodes.len();
        s.errors = errors;
    });
    let path = write(&nodes, stopped)?;
    Ok((path, stopped))
}

pub(crate) fn mouse_slots(rvas: Vec<usize>) -> Result<Value, String> {
    let map = map_or_building()?;
    on_main(
        move || unsafe {
            let api = API.ok_or("API not ready")?;
            let mapi = method_api(&api)?;
            if mapi.game_assembly == 0 {
                return Err("GameAssembly.dll not found".to_string());
            }
            with_rt(|rt| {
                let mut scan = Scan::new(rt, mapi);
                let mut out = Vec::new();
                for rva in rvas {
                    let addr = mapi.game_assembly + rva;
                    let raw = if readable(addr as *const c_void, 8) {
                        std::ptr::read_unaligned(addr as *const usize)
                    } else {
                        0
                    };
                    let (o, state) = mouse_code::read_slot(&map, addr);
                    let name = match o {
                        mouse_code::Origin::Method(m) => {
                            let (cls, cname, mname) = scan.method_parts(m);
                            if cls.is_null() {
                                Value::Null
                            } else {
                                json!([cname, mname])
                            }
                        }
                        mouse_code::Origin::Class(c) => json!([scan.class_name(c as *mut c_void)]),
                        _ => Value::Null,
                    };
                    out.push(json!([format!("{rva:#x}"), state, raw & 1 == 1, name]));
                }
                Ok(json!({ "slots": out }))
            })
        },
        20_000,
    )?
}
