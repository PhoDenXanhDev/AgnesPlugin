//! TP recovery through the game's `DialogTpRpItemUse` dialog.

use std::ffi::c_void;

use serde_json::{json, Value};

use super::dialog_tree::{alive, object_readable, with_rt, Rt};
use crate::runtime::run_on_main as on_main;
use crate::telemetry::{resolve_class, API};

const DIALOG_CLASS: &str = "DialogTpRpItemUse";

const MODE_TP_RECOVERY: i32 = 0;

const ITEM_USE_COUNT: i32 = 1;

const CARAT_USE_COUNT: i32 = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TpSource {
    Item(i32),
    Carat,
}

#[derive(Debug, Default)]
struct TpDialog {
    dialog_common: usize,
    mode: i32,

    source: &'static str,
    item_id: Option<i32>,
    item_name: String,
    item_count: Option<i32>,
    before_point: i32,
    item_before_num: i32,
    selecting: i32,
    max_usable: i32,
    unit: i32,
    shortage: bool,
    complete: bool,
    can_recover: Option<bool>,
    point_after: Option<i32>,
    item_after_text: String,
}

impl TpDialog {
    fn cost(&self) -> Option<i64> {
        let by_count = self.selecting as i64;
        let by_text = parse_count(&self.item_after_text).map(|after| self.item_before_num as i64 - after);
        match (by_count > 0, by_text) {
            (true, Some(t)) => Some(by_count.max(t)),
            (true, None) => Some(by_count),
            (false, Some(t)) if t > 0 => Some(t),
            _ => None,
        }
    }

    fn to_json(&self, dialog: Option<&(u64, bool, String)>) -> Value {
        json!({
            "open": true,
            "mode": self.mode,
            "tp_recovery": self.mode == MODE_TP_RECOVERY,
            "source": self.source,
            "item_id": self.item_id,
            "item_name": self.item_name,
            "item_count": self.item_count,
            "tp_before": self.before_point,
            "tp_after": self.point_after,
            "item_before": self.item_before_num,
            "item_after_text": self.item_after_text,
            "selecting": self.selecting,
            "max_usable": self.max_usable,
            "unit": self.unit,
            "cost": self.cost(),
            "shortage": self.shortage,
            "complete": self.complete,
            "can_recover": self.can_recover,
            "dialog_id": dialog.map(|d| d.0),
            "top": dialog.map(|d| d.1),
            "right_button": dialog.map(|d| d.2.clone()),
        })
    }
}

fn parse_count(text: &str) -> Option<i64> {
    let mut plain = String::new();
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => plain.push(c),
            _ => {}
        }
    }
    let digits: String = plain.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() || digits.len() > 12 {
        return None;
    }
    digits.parse().ok()
}

unsafe fn field_offset(rt: &mut Rt, obj: *mut c_void, name: &str) -> Result<usize, String> {
    let class = (rt.object_get_class)(obj);
    rt.field_offset_named(class, name)
        .ok_or_else(|| format!("{DIALOG_CLASS} has no field {name}"))
}

unsafe fn field_i32(rt: &mut Rt, obj: *mut c_void, name: &str) -> Result<i32, String> {
    let off = field_offset(rt, obj, name)?;
    Ok(std::ptr::read_unaligned((obj as *const u8).add(off) as *const i32))
}

unsafe fn field_bool(rt: &mut Rt, obj: *mut c_void, name: &str) -> Result<bool, String> {
    let off = field_offset(rt, obj, name)?;
    Ok(std::ptr::read_unaligned((obj as *const u8).add(off)) != 0)
}

unsafe fn field_ptr(rt: &mut Rt, obj: *mut c_void, name: &str) -> Result<*mut c_void, String> {
    let off = field_offset(rt, obj, name)?;
    Ok(std::ptr::read_unaligned((obj as *const u8).add(off) as *const *mut c_void))
}

unsafe fn call_i32(rt: &mut Rt, obj: *mut c_void, name: &str) -> Option<i32> {
    let boxed = rt.call0(std::ptr::null_mut(), obj, name).ok()?;
    (!boxed.is_null()).then(|| std::ptr::read_unaligned((boxed as *const u8).add(0x10) as *const i32))
}

unsafe fn call_string(rt: &mut Rt, obj: *mut c_void, name: &str) -> String {
    match rt.call0(std::ptr::null_mut(), obj, name) {
        Ok(s) if !s.is_null() => super::dialogs::read_dialog_string(s as *const u8),
        _ => String::new(),
    }
}

unsafe fn read_dialog_main() -> Result<Option<TpDialog>, String> {
    let api = API.ok_or("API not ready")?;
    let cls = ["umamusume", "umamusume.dll"]
        .iter()
        .find_map(|img| resolve_class(&api, img, "Gallop", DIALOG_CLASS))
        .ok_or_else(|| format!("class Gallop.{DIALOG_CLASS} not found"))?;
    let found = super::controller::find_objects(&api, cls as usize, 4);
    let live: Vec<*mut c_void> = found.into_iter().filter(|o| alive(*o)).collect();
    let obj = match live.as_slice() {
        [] => return Ok(None),
        [one] => *one,
        many => return Err(format!("{} {DIALOG_CLASS} dialogs are open, cannot tell which one to use", many.len())),
    };
    with_rt(|rt| {
        let parts = field_ptr(rt, obj, "_parts")?;
        let item_parts = field_ptr(rt, obj, "_itemParts")?;
        let jewel_parts = field_ptr(rt, obj, "_jewelTpParts")?;
        let source = if !parts.is_null() && parts == item_parts {
            "item"
        } else if !parts.is_null() && parts == jewel_parts {
            "carat"
        } else {
            "unknown"
        };
        let item = field_ptr(rt, obj, "_itemData")?;

        let (item_id, item_count, item_name) = if !item.is_null() && object_readable(item) {
            (
                call_i32(rt, item, "get_ItemId"),
                call_i32(rt, item, "get_ItemNum"),
                call_string(rt, item, "get_Name"),
            )
        } else {
            (None, None, String::new())
        };
        Ok(Some(TpDialog {
            dialog_common: field_ptr(rt, obj, "_dialog")? as usize,
            mode: field_i32(rt, obj, "_mode")?,
            source,
            item_id,
            item_name,
            item_count,
            before_point: field_i32(rt, obj, "_beforePoint")?,
            item_before_num: field_i32(rt, obj, "_itemBeforeNum")?,
            selecting: field_i32(rt, obj, "_itemSelectingNum")?,
            max_usable: field_i32(rt, obj, "_maxUsableItemNum")?,
            unit: field_i32(rt, obj, "_itemUseUnitNum")?,
            shortage: field_bool(rt, obj, "_isShortageItem")?,
            complete: field_bool(rt, obj, "_isComplete")?,
            can_recover: rt.call0_bool(std::ptr::null_mut(), obj, "CanRecoverPoint"),
            point_after: call_i32(rt, obj, "GetPointAfterItemUse"),
            item_after_text: call_string(rt, obj, "GetItemAfterNumText"),
        }))
    })
}

fn read_dialog() -> Result<Option<TpDialog>, String> {
    on_main(|| unsafe { read_dialog_main() }, 5000).and_then(|x| x)
}

pub(crate) fn tp_dialog_json() -> Result<Value, String> {
    Ok(match read_dialog()? {
        None => json!({ "open": false }),
        Some(d) => {
            let dialog = super::dialogs::dialog_for_ptr(d.dialog_common);
            d.to_json(dialog.as_ref())
        }
    })
}

/// Why the Use button must not be pressed, or None when every condition holds. Pure for tests.
fn refusal(d: &TpDialog, want: TpSource, max_cost: Option<i64>) -> Option<String> {
    if d.mode != MODE_TP_RECOVERY {
        return Some(format!("the dialog is not in TP recovery mode (mode {})", d.mode));
    }
    if d.complete {
        return Some("the dialog is used up".into());
    }
    if d.shortage {
        return Some("missing item/carats: the right button would open the shop, not pressing".into());
    }
    let want_count = match want {
        TpSource::Item(_) => ITEM_USE_COUNT,
        TpSource::Carat => CARAT_USE_COUNT,
    };
    if d.selecting != want_count {
        return Some(format!("use count is {}, only {want_count} is accepted", d.selecting));
    }
    if d.can_recover == Some(false) {
        return Some("the game says no more TP can be recovered".into());
    }
    match want {
        TpSource::Item(id) => {
            if d.source != "item" {
                return Some(format!("the dialog is using {}, not an item", d.source));
            }
            if d.item_id != Some(id) {
                return Some(format!("the dialog is using item {:?}, not {id}", d.item_id));
            }
            if d.item_count.is_some_and(|n| n < 1) {
                return Some(format!("item {id} is used up"));
            }
        }
        TpSource::Carat => {
            if d.source != "carat" {
                return Some(format!("the dialog is using {}, not carats", d.source));
            }
            let Some(max) = max_cost else {
                return Some("carats need max_cost".into());
            };
            match d.cost() {
                None => return Some("could not read the carat cost on the dialog".into()),
                Some(c) if c <= 0 => return Some(format!("invalid carat cost ({c})")),
                Some(c) if c > max => {
                    return Some(format!("cost {c} carats exceeds max_cost {max}"));
                }
                Some(_) => {}
            }
        }
    }
    None
}

pub(crate) fn recover_tp_confirm(want: TpSource, max_cost: Option<i64>) -> Result<Value, String> {
    let d = read_dialog()?.ok_or("no TP recovery item dialog is open")?;
    if let Some(why) = refusal(&d, want, max_cost) {
        return Err(why);
    }
    let (id, top, right) = super::dialogs::dialog_for_ptr(d.dialog_common)
        .ok_or("dialog frame not found for the item dialog in the dialog list")?;
    if !top {
        return Err("the item dialog is not the top dialog".into());
    }
    let pressed = super::controller::controller_click_dialog(id, "right")?;
    let mut out = d.to_json(Some(&(id, top, right)));
    out["status"] = json!("done");
    out["pressed"] = pressed;
    Ok(out)
}

#[cfg(test)]
mod tests;
