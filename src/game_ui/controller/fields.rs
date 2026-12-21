//! Field targeting: finds a component through an owner class and a field chain, then presses it.

use super::*;

pub(super) const MAX_OWNER_INSTANCES: usize = 16;

pub(super) const MAX_FIELD_STEPS: usize = 8;

pub(super) const STEP_BASE: &str = "Gallop.SingleModeStartStepBase";

pub(super) const MAX_SELECT_INSTANCES: usize = 64;

pub(super) const MAX_PATH_DEPTH: usize = 64;

#[derive(Debug, PartialEq)]
pub(crate) struct FieldStep {
    pub name: String,
    pub index: Option<usize>,
}

pub(crate) struct FieldTarget {
    pub canvas: String,
    pub ip: Vec<usize>,
    pub names: Vec<String>,
    pub kind: crate::game_ui::dialog_tree::ActionKind,
    pub class: String,
    pub path: String,
    pub instances: usize,
}

#[derive(Debug)]
pub(crate) struct FieldSelect {
    pub steps: Vec<FieldStep>,
    pub getter: String,
    pub equals: i64,
}

pub(crate) fn parse_field_path(path: &str) -> Result<Vec<FieldStep>, String> {
    let mut steps = Vec::new();
    for part in path.split('.') {
        let (name, index) = match part.find('[') {
            Some(i) => {
                let rest = &part[i + 1..];
                let digits = rest
                    .strip_suffix(']')
                    .ok_or_else(|| format!("missing ']' in \"{part}\""))?;
                let n: usize = digits
                    .parse()
                    .map_err(|_| format!("invalid index in \"{part}\""))?;
                (&part[..i], Some(n))
            }
            None => (part, None),
        };
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '<' | '>'))
        {
            return Err(format!("invalid field name: \"{part}\""));
        }
        steps.push(FieldStep {
            name: name.to_owned(),
            index,
        });
    }
    if steps.is_empty() || steps.len() > MAX_FIELD_STEPS {
        return Err(format!("field chain must have 1..{MAX_FIELD_STEPS} steps"));
    }
    Ok(steps)
}

pub(crate) fn split_owner(owner: &str) -> Result<(String, String), String> {
    if owner.is_empty()
        || !owner
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
    {
        return Err(format!("invalid class name: \"{owner}\""));
    }
    Ok(match owner.rsplit_once('.') {
        Some((ns, name)) if !ns.is_empty() && !name.is_empty() => (ns.to_owned(), name.to_owned()),
        Some(_) => return Err(format!("invalid class name: \"{owner}\"")),
        None => ("Gallop".to_owned(), owner.to_owned()),
    })
}

pub(super) unsafe fn follow_fields(
    rt: &mut Rt,
    mut obj: *mut c_void,
    steps: &[FieldStep],
) -> Result<*mut c_void, String> {
    use crate::game_ui::dialog_tree::object_readable;
    for step in steps {
        if !object_readable(obj) {
            return Err(format!("could not read the object before \"{}\"", step.name));
        }
        let class = (rt.object_get_class)(obj);
        let off = rt.field_offset_named(class, &step.name).ok_or_else(|| {
            format!(
                "{} has no field \"{}\"",
                rt.class_full_name(class),
                step.name
            )
        })?;
        let value = std::ptr::read_unaligned((obj as *const u8).add(off) as *const *mut c_void);
        if value.is_null() {
            return Err(format!("field \"{}\" is empty", step.name));
        }
        obj = match step.index {
            None => value,
            Some(i) => {
                if !object_readable(value) {
                    return Err(format!("could not read \"{}\"", step.name));
                }
                let vcls = (rt.object_get_class)(value);
                let is_list = rt
                    .class_full_name(vcls)
                    .starts_with("System.Collections.Generic.List`1");
                let (items, len) = if is_list {
                    let items_off = rt
                        .field_offset_named(vcls, "_items")
                        .ok_or("List has no _items")?;
                    let size_off = rt
                        .field_offset_named(vcls, "_size")
                        .ok_or("List has no _size")?;
                    let items = std::ptr::read_unaligned(
                        (value as *const u8).add(items_off) as *const *const u8
                    );
                    let size =
                        std::ptr::read_unaligned((value as *const u8).add(size_off) as *const i32)
                            .max(0) as usize;
                    (items, size.min(array_len(items)))
                } else {
                    (value as *const u8, array_len(value as *const u8))
                };
                if i >= len {
                    return Err(format!(
                        "\"{}\" has only {len} items, no [{i}]",
                        step.name
                    ));
                }
                array_item(items, i)
            }
        };
    }
    Ok(obj)
}

pub(super) fn current_step_path() -> Vec<FieldStep> {
    ["<ViewController>k__BackingField", "_currentStepUI"]
        .iter()
        .map(|n| FieldStep {
            name: (*n).to_owned(),
            index: None,
        })
        .collect()
}

pub(crate) fn parse_field_select(v: Option<&Value>) -> Result<Option<FieldSelect>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let field = v["field"].as_str().ok_or("where.field (field chain) is required")?;
    let getter = v["getter"].as_str().ok_or("where.getter (a get_… method name) is required")?;
    if !getter.starts_with("get_") || !getter.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(format!("where.getter must be a get_… method without parameters, not \"{getter}\""));
    }
    let equals = v["equals"].as_i64().ok_or("where.equals (integer) is required")?;
    Ok(Some(FieldSelect {
        steps: parse_field_path(field)?,
        getter: getter.to_owned(),
        equals,
    }))
}

pub(super) unsafe fn select_matches(rt: &mut Rt, owner_obj: *mut c_void, select: &FieldSelect) -> Result<bool, String> {
    let go = (rt.component_game_object)(owner_obj);
    if !alive(go) || (rt.go_active_self)(go) == 0 {
        return Ok(false);
    }
    let obj = follow_fields(rt, owner_obj, &select.steps)?;
    let boxed = rt.call0(std::ptr::null_mut(), obj, &select.getter)?;
    if boxed.is_null() {
        return Err(format!("{} returned no value", select.getter));
    }
    let value = std::ptr::read_unaligned((boxed as *const u8).add(0x10) as *const i32);
    Ok(value as i64 == select.equals)
}

/// Finds the visible instance of `owner`, follows `field` to the component to press and maps it to
/// canvas/ip/names. `kind` None means Toggle for toggles, Click otherwise.
pub(crate) fn resolve_field_target(
    owner: &str,
    field: &str,
    kind: Option<&str>,
    select: Option<FieldSelect>,
) -> Result<FieldTarget, String> {
    use crate::game_ui::dialog_tree::ActionKind;
    let (ns, name) = split_owner(owner)?;
    let steps = parse_field_path(field)?;
    let wanted = match kind {
        None => None,
        Some("click") => Some(ActionKind::Click),
        Some("toggle") => Some(ActionKind::Toggle),
        Some(k) => {
            return Err(format!(
                "kind must be \"click\" or \"toggle\", not \"{k}\""
            ))
        }
    };
    ensure_monitor();
    let r = on_main(
        move || unsafe {
            let api = API.ok_or("API not ready")?;
            let cls = ["umamusume", "umamusume.dll"]
                .iter()
                .find_map(|img| resolve_class(&api, img, &ns, &name))
                .ok_or_else(|| format!("class {ns}.{name} not found"))?;
            let limit = if select.is_some() { MAX_SELECT_INSTANCES } else { MAX_OWNER_INSTANCES };
            let owners = find_objects(&api, cls as usize, limit);
            if owners.is_empty() {
                return Err(format!("{ns}.{name} is not on screen"));
            }
            let count = owners.len();
            with_rt(|rt| {
                let mut last_err = String::new();
                for owner_obj in owners {
                    if let Some(sel) = &select {
                        match select_matches(rt, owner_obj, sel) {
                            Ok(true) => {}
                            Ok(false) => {
                                if last_err.is_empty() {
                                    last_err = format!(
                                        "no active {ns}.{name} has {}.{}() = {} (not on screen)",
                                        sel.steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join("."),
                                        sel.getter,
                                        sel.equals,
                                    );
                                }
                                continue;
                            }
                            Err(e) => {
                                last_err = format!("could not read where: {e}");
                                continue;
                            }
                        }
                    }

                    let ocls = (rt.object_get_class)(owner_obj);
                    if rt.ancestry(ocls).iter().any(|a| a == STEP_BASE) {
                        match follow_fields(rt, owner_obj, &current_step_path()) {
                            Ok(cur) if cur == owner_obj => {}
                            Ok(_) => {
                                last_err = format!("{ns}.{name} is not the current step");
                                continue;
                            }
                            Err(e) => {
                                last_err = format!("could not read the current step: {e}");
                                continue;
                            }
                        }
                    }
                    let target = match follow_fields(rt, owner_obj, &steps) {
                        Ok(t) => t,
                        Err(e) => {
                            last_err = e;
                            continue;
                        }
                    };
                    match component_target(rt, target, wanted.as_ref(), count) {
                        Ok(t) => return Ok(t),
                        Err(e) => last_err = e,
                    }
                }
                Err(last_err)
            })
        },
        5000,
    );
    r.and_then(|x| x)
}

pub(super) unsafe fn component_target(
    rt: &mut Rt,
    target: *mut c_void,
    wanted: Option<&crate::game_ui::dialog_tree::ActionKind>,
    count: usize,
) -> Result<FieldTarget, String> {
    use crate::game_ui::dialog_tree::ActionKind;
    if !alive(target) {
        return Err("target component was destroyed".into());
    }
    let tcls = (rt.object_get_class)(target);
    let anc = rt.ancestry(tcls);
    let has = |n: &str| anc.iter().any(|a| a == n);
    if !has("UnityEngine.Component") {
        return Err(format!(
            "target is {}, not a Component",
            rt.class_full_name(tcls)
        ));
    }
    let kind = match wanted {
        Some(ActionKind::Toggle) => ActionKind::Toggle,
        Some(_) => ActionKind::Click,
        None if has("UnityEngine.UI.Toggle") => ActionKind::Toggle,
        None => ActionKind::Click,
    };
    let chain = transform_chain(rt, (rt.component_transform)(target));
    let (at, canvas) = canvas_in_chain(rt, &chain)
        .ok_or("target is not under any Controller canvas")?;
    let below = &chain[at + 1..];
    if below.iter().any(|(_, _, i)| *i < 0) {
        return Err("could not read the node position".into());
    }
    let path = chain[at..]
        .iter()
        .map(|(_, n, _)| n.as_str())
        .collect::<Vec<_>>()
        .join("/");
    Ok(FieldTarget {
        canvas,
        ip: below.iter().map(|(_, _, i)| *i as usize).collect(),
        names: below.iter().map(|(_, n, _)| n.clone()).collect(),
        kind,
        class: rt.class_full_name(tcls),
        path,
        instances: count,
    })
}

pub(super) fn region_matches(r: &Value, path: &str, suffix: &str, ip: &[usize]) -> bool {
    let Some(rp) = r["path"].as_str() else {
        return false;
    };
    if rp != path && !rp.ends_with(suffix) {
        return false;
    }
    let Some(rip) = r["ip"].as_array() else {
        return false;
    };
    rip.len() >= ip.len()
        && rip[rip.len() - ip.len()..]
            .iter()
            .zip(ip)
            .all(|(a, b)| a.as_u64() == Some(*b as u64))
}

pub(super) fn ensure_visible(t: &FieldTarget) -> Result<(), String> {
    let snap = on_main(|| unsafe { snapshot_main() }, 5000).and_then(|x| x)?;
    let suffix = format!("/{}", t.path);
    let region = snap["regions"].as_array().into_iter().flatten().find(|r| {
        matches!(r["kind"].as_str(), Some("button" | "toggle" | "selectable"))
            && region_matches(r, &t.path, &suffix, &t.ip)
    });
    match region {
        None => Err(format!(
            "{} is not visible on screen (hidden, transparent or slid out)",
            t.path
        )),
        Some(r) if r["interactable"].as_bool() == Some(false) => {
            Err(format!("{} is locked", t.path))
        }
        Some(_) => Ok(()),
    }
}

pub(crate) fn controller_find_field(
    owner: &str,
    field: &str,
    kind: Option<&str>,
    select: Option<FieldSelect>,
) -> Result<Value, String> {
    let t = match resolve_field_target(owner, field, kind, select) {
        Ok(t) => t,
        Err(e) if e.starts_with("invalid ") || e.starts_with("kind ") || e.starts_with("field chain") => {
            return Err(e)
        }
        Err(e) => return Ok(json!({ "found": false, "owner": owner, "field": field, "error": e })),
    };
    let snap = on_main(|| unsafe { snapshot_main() }, 5000).and_then(|x| x)?;
    let suffix = format!("/{}", t.path);
    let region = snap["regions"].as_array().into_iter().flatten().find(|r| {
        matches!(r["kind"].as_str(), Some("button" | "toggle" | "selectable"))
            && region_matches(r, &t.path, &suffix, &t.ip)
    });
    Ok(json!({
        "found": true,
        "owner": owner,
        "field": field,
        "class": t.class,
        "path": t.path,
        "instances": t.instances,
        "visible": region.is_some(),
        "interactable": region.map(|r| r["interactable"].as_bool() != Some(false)),
        "is_on": region.and_then(|r| r.get("is_on").cloned()),
    }))
}

pub(crate) fn controller_click_field(
    owner: &str,
    field: &str,
    kind: Option<&str>,
    select: Option<FieldSelect>,
) -> Result<Value, String> {
    let t = resolve_field_target(owner, field, kind, select)?;
    let kind_name = match t.kind {
        crate::game_ui::dialog_tree::ActionKind::Toggle => "toggle",
        _ => "click",
    };
    ensure_visible(&t)?;
    let label = controller_action(t.canvas.clone(), t.ip.clone(), t.names.clone(), t.kind)?;
    Ok(json!({
        "status": "done",
        "label": label,
        "owner": owner,
        "field": field,
        "kind": kind_name,
        "class": t.class,
        "canvas": t.canvas,
        "path": t.path,
        "instances": t.instances,
    }))
}

pub(in crate::game_ui) unsafe fn transform_chain(rt: &mut Rt, node: *mut c_void) -> Vec<(usize, String, i32)> {
    let mut chain: Vec<(usize, String, i32)> = Vec::new();
    let mut cur = node;
    while alive(cur) && chain.len() < MAX_PATH_DEPTH {
        let k = (rt.object_get_class)(cur);
        let sibling = rt.find_method(k, "GetSiblingIndex", 0);
        let index = if sibling != 0 {
            std::mem::transmute::<usize, IntFn0>(sibling)(cur)
        } else {
            -1
        };
        chain.push((cur as usize, rt.name_of(cur), index));
        let parent = rt.find_method(k, "get_parent", 0);
        if parent == 0 {
            break;
        }
        cur = std::mem::transmute::<usize, ObjFn0>(parent)(cur);
    }
    chain.reverse();
    chain
}

pub(in crate::game_ui) unsafe fn canvas_in_chain(
    rt: &mut Rt,
    chain: &[(usize, String, i32)],
) -> Option<(usize, String)> {
    let roots: Vec<(String, usize)> = canvas_roots_for_click(rt)
        .into_iter()
        .filter(|(_, obj)| alive(*obj))
        .map(|(name, obj)| (name, (rt.component_transform)(obj) as usize))
        .collect();
    chain.iter().enumerate().rev().find_map(|(i, (t, _, _))| {
        roots
            .iter()
            .find(|(_, rt_t)| rt_t == t)
            .map(|(name, _)| (i, name.clone()))
    })
}
