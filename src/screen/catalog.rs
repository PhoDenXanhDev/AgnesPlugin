//! `catalog/*` queries for the Career Setup wizard, readable on any screen.

use std::ffi::c_void;
use std::sync::Mutex;

use serde_json::{json, Value};

use super::account::{list_items, Rt};
use super::*;
use crate::telemetry::{read_i32, read_obscured_i32, read_ptr};

const MAX_ITEMS: i32 = 8192;
const MAX_SUPPORT_DECKS: i32 = 10;

const CARD_ID: usize = 0x28;
const CARD_TALENT_LEVEL: usize = 0x3c;
const CARD_RARITY: usize = 0x50;
const CARD_MASTER: usize = 0x10;

const MASTER_CARD_CHARA_ID: usize = 0x14;
const MASTER_CARD_TALENT: usize = 0x24;

const SUPPORT_ID: usize = 0x40;
const SUPPORT_LEVEL: usize = 0x54;
const SUPPORT_LIMIT_BREAK: usize = 0x68;
const SUPPORT_MAX_LEVEL: usize = 0x7c;
const DECKS_SELECTED: usize = 0x20;

static CARD_GROWTH: Mutex<Option<std::collections::HashMap<i32, [i32; 5]>>> = Mutex::new(None);
static CARD_LOOKS: Mutex<Option<CardLooks>> = Mutex::new(None);

static SUPPORT_LEVELS: Mutex<Vec<(i32, i32, i64)>> = Mutex::new(Vec::new());
static SKILLS: Mutex<Option<Vec<SkillRow>>> = Mutex::new(None);

type IntFn = unsafe extern "C" fn(*mut c_void) -> i32;
type IntArgFn = unsafe extern "C" fn(*mut c_void, i32) -> i32;
type BoolArgIntFn = unsafe extern "C" fn(*mut c_void, bool) -> i32;
type ObjFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type ObjArgFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;

#[derive(Clone)]
pub(crate) struct SkillRow {
    pub id: i32,
    pub name: String,
    pub rarity: Option<i32>,
    pub icon_id: Option<i32>,
}

pub(crate) struct CardLooks {
    chara: std::collections::HashMap<i32, i32>,
    dress: std::collections::HashMap<(i32, i32), i32>,
}

pub(crate) fn grade_letter(grade: i32) -> &'static str {
    match grade {
        1 => "G",
        2 => "F",
        3 => "E",
        4 => "D",
        5 => "C",
        6 => "B",
        7 => "A",
        8 => "S",
        _ => "-",
    }
}

pub(crate) fn support_type(command_id: i32) -> &'static str {
    match command_id {
        101 => "speed",
        105 => "stamina",
        102 => "power",
        103 => "guts",
        106 => "wit",
        0 => "friend",
        _ => "other",
    }
}

unsafe fn resolve<T: Copy>(class: *mut c_void, name: &str, args: i32) -> Result<T, String> {
    get_method(class, name, args).ok_or_else(|| format!("{name} unavailable"))
}

unsafe fn managed(rt: &Rt, value: *mut c_void) -> String {
    trainer_profile::unity_string(rt.get_api, value).unwrap_or_default()
}

fn obscured_ready() -> Result<(), String> {
    if crate::telemetry::GET_DECRYPTED.load(std::sync::atomic::Ordering::Acquire) == 0 {
        Err("ObscuredInt decoder is unavailable (game still loading?)".to_owned())
    } else {
        Ok(())
    }
}

pub(crate) unsafe fn trainees_json() -> Result<Vec<Value>, String> {
    obscured_ready()?;
    let rt = Rt::new()?;
    let manager = rt.work_manager()?;
    let cards = rt.ptr(manager, "get_CardData")?;
    if cards.is_null() {
        return Err("WorkCardData unavailable".to_owned());
    }
    let list = rt.ptr(cards, "GetCardList")?;
    let items = list_items(list, MAX_ITEMS);
    let Some(first) = items.first() else {
        return Ok(Vec::new());
    };
    let class = (rt.object_get_class)(*first);
    let title: ObjFn = resolve(class, "GetTitleName", 0)?;
    let chara_name: ObjFn = resolve(class, "GetCharaName", 0)?;
    let param: IntArgFn = resolve(class, "GetParamFromType", 1)?;
    let race_dress: BoolArgIntFn = resolve(class, "GetRaceDressId", 1)?;

    let master_getter: Option<ObjFn> = [
        "GetMasterCardData",
        "get_MasterCardData",
        "get_MasterData",
        "GetMasterData",
    ]
    .iter()
    .find_map(|n| resolve::<ObjFn>(class, n, 0).ok());
    let proper = |name: &str| resolve::<IntFn>(class, name, 0);
    let apt = [
        ("turf", proper("GetProperGroundTurf")?),
        ("dirt", proper("GetProperGroundDirt")?),
        ("short", proper("GetProperDistanceShort")?),
        ("mile", proper("GetProperDistanceMile")?),
        ("medium", proper("GetProperDistanceMiddle")?),
        ("long", proper("GetProperDistanceLong")?),
        ("front", proper("GetProperRunningStyleNige")?),
        ("pace", proper("GetProperRunningStyleSenko")?),
        ("late", proper("GetProperRunningStyleSashi")?),
        ("end", proper("GetProperRunningStyleOikomi")?),
    ];

    let mut out = Vec::with_capacity(items.len());
    for card in items {
        let card_id = read_obscured_i32(card, CARD_ID);
        if card_id <= 0 {
            continue;
        }
        let master = match master_getter {
            Some(get) => get(card),
            None => read_ptr(card, CARD_MASTER),
        };
        let chara_id = if master.is_null() {
            card_id / 100
        } else {
            read_i32(master, MASTER_CARD_CHARA_ID)
        };
        let db_growth = card_growth(card_id);
        let growth = |i: usize| match db_growth {
            Some(g) => Some(g[i]),
            None => (!master.is_null()).then(|| read_i32(master, MASTER_CARD_TALENT + i * 4)),
        };
        let g = |i: usize| grade_letter((apt[i].1)(card));
        out.push(json!({
            "card_id": card_id,
            "chara_id": chara_id,
            "dress_id": race_dress(card, false),
            "name": managed(&rt, chara_name(card)),
            "title": managed(&rt, title(card)),
            "stars": read_obscured_i32(card, CARD_RARITY),
            "potential": read_obscured_i32(card, CARD_TALENT_LEVEL),
            "stats": {
                "speed": param(card, 0), "stamina": param(card, 1), "power": param(card, 2),
                "guts": param(card, 3), "wit": param(card, 4),
            },
            "growth": {
                "speed": growth(0), "stamina": growth(1), "power": growth(2),
                "guts": growth(3), "wit": growth(4),
            },
            "aptitude": {
                "track": { "turf": g(0), "dirt": g(1) },
                "distance": { "short": g(2), "mile": g(3), "medium": g(4), "long": g(5) },
                "style": { "front": g(6), "pace": g(7), "late": g(8), "end": g(9) },
            },
        }));
    }
    out.sort_by_key(|v| v["card_id"].as_i64());
    Ok(out)
}

pub(crate) unsafe fn support_cards_json() -> Result<Vec<Value>, String> {
    obscured_ready()?;
    let rt = Rt::new()?;
    let manager = rt.work_manager()?;
    let data = rt.ptr(manager, "get_SupportCardData")?;
    if data.is_null() {
        return Err("WorkSupportCardData unavailable".to_owned());
    }
    let list = rt.ptr(data, "GetSupportCardList")?;
    let items = list_items(list, MAX_ITEMS);
    let Some(first) = items.first() else {
        return Ok(Vec::new());
    };
    let class = (rt.object_get_class)(*first);
    let title: ObjFn = resolve(class, "GetTitleName", 0)?;
    let chara_name: ObjFn = resolve(class, "GetCharaName", 0)?;
    let chara_id: IntFn = resolve(class, "GetCharaId", 0)?;
    let rarity: IntFn = resolve(class, "GetRarity", 0)?;
    let command_id: IntFn = resolve(class, "GetCommandId", 0)?;
    let command_type: Option<IntFn> = get_method(class, "GetCommandType", 0);

    let mut out = Vec::with_capacity(items.len());
    for card in items {
        let id = read_obscured_i32(card, SUPPORT_ID);
        if id <= 0 {
            continue;
        }
        let command = command_id(card);
        out.push(json!({
            "card_id": id,
            "chara_id": chara_id(card),
            "name": managed(&rt, chara_name(card)),
            "title": managed(&rt, title(card)),
            "rarity": rarity(card),
            "command_id": command,
            "card_type": command_type.map(|f| f(card)),
            "type": support_type(command),
            "level": read_obscured_i32(card, SUPPORT_LEVEL),
            "max_level": read_obscured_i32(card, SUPPORT_MAX_LEVEL),
            "limit_break": read_obscured_i32(card, SUPPORT_LIMIT_BREAK),
        }));
    }
    out.sort_by_key(|v| v["card_id"].as_i64());
    Ok(out)
}

pub(crate) unsafe fn support_decks_json() -> Result<Value, String> {
    obscured_ready()?;
    let rt = Rt::new()?;
    let manager = rt.work_manager()?;
    let decks = rt.ptr(manager, "get_SupportDeckData")?;
    if decks.is_null() {
        return Err("WorkSupportDeckData unavailable".to_owned());
    }
    let get_deck: ObjArgFn = rt.method(decks, "GetDeckData", 1)?;
    let mut out = Vec::new();
    for deck_id in 1..=MAX_SUPPORT_DECKS {
        let deck = get_deck(decks, deck_id);
        if deck.is_null() {
            continue;
        }
        let class = (rt.object_get_class)(deck);
        let card_ids = support_formation::support_card_id_array(rt.get_api, class)?;
        let name = rt.string(deck, "get_DeckName").unwrap_or_default();
        let id = rt.int(deck, "get_DeckId").unwrap_or(deck_id);
        out.push(json!({
            "deck_id": id,
            "name": if name.trim().is_empty() { format!("Deck {deck_id}") } else { name },
            "card_ids": card_ids(deck)?,
        }));
    }
    Ok(json!({
        "selected_deck_id": read_obscured_i32(decks, DECKS_SELECTED),
        "decks": out,
    }))
}

pub(crate) unsafe fn scenarios_json() -> Result<Vec<Value>, String> {
    let list = scenarios::query_active_scenarios().map_err(str::to_owned)?;
    Ok(list
        .into_iter()
        .map(|s| json!({ "id": s.id, "sort_id": s.sort_id, "name": s.name, "image_key": s.id }))
        .collect())
}

unsafe fn card_growth(card_id: i32) -> Option<[i32; 5]> {
    let mut guard = CARD_GROWTH.lock().ok()?;
    if guard.is_none() {
        use crate::telemetry::{master_rows, Col};
        let api = crate::telemetry::API?;
        let rows = master_rows(
            &api,
            "SELECT id, talent_speed, talent_stamina, talent_pow, talent_guts, talent_wiz FROM card_data",
            &[Col::Int; 6],
        );
        let map = match rows {
            Ok(rows) => rows
                .into_iter()
                .map(|r| {
                    let v = |i: usize| r[i].as_i64().unwrap_or(0) as i32;
                    (v(0), [v(1), v(2), v(3), v(4), v(5)])
                })
                .collect(),
            Err(_) => {
                crate::telemetry::debug_log("[catalog] card_data growth query failed");
                return None;
            }
        };
        *guard = Some(map);
    }
    guard.as_ref()?.get(&card_id).copied()
}

fn support_level(table: &[(i32, i32, i64)], rarity: i32, exp: i64) -> Option<i32> {
    table
        .iter()
        .filter(|(r, _, total)| *r == rarity && *total <= exp)
        .map(|(_, l, _)| *l)
        .max()
}

pub(crate) fn card_looks_loaded() -> bool {
    CARD_LOOKS.lock().map(|g| g.is_some()).unwrap_or(false)
}

pub(crate) unsafe fn load_card_looks() -> Result<(), String> {
    if card_looks_loaded() {
        return Ok(());
    }
    use crate::telemetry::{master_rows, Col, MasterError};
    let api = crate::telemetry::API.ok_or("telemetry API is not initialized")?;
    let err = |e: MasterError| match e {
        MasterError::NotReady => "master.mdb reader is not ready".to_owned(),
        MasterError::Failed(m) => m,
    };
    let int = |v: &Value| v.as_i64().map(|v| v as i32);
    let chara = master_rows(&api, "SELECT id, chara_id FROM card_data", &[Col::Int; 2])
        .map_err(err)?
        .into_iter()
        .filter_map(|r| Some((int(&r[0])?, int(&r[1])?)))
        .collect();
    let dress = master_rows(
        &api,
        "SELECT card_id, rarity, race_dress_id FROM card_rarity_data",
        &[Col::Int; 3],
    )
    .map_err(err)?
    .into_iter()
    .filter_map(|r| Some(((int(&r[0])?, int(&r[1])?), int(&r[2])?)))
    .collect();

    match master_rows(
        &api,
        "SELECT rarity, level, total_exp FROM support_card_level",
        &[Col::Int; 3],
    ) {
        Ok(rows) => {
            let table: Vec<(i32, i32, i64)> = rows
                .into_iter()
                .filter_map(|r| Some((int(&r[0])?, int(&r[1])?, r[2].as_i64()?)))
                .collect();
            if let Ok(mut g) = SUPPORT_LEVELS.lock() {
                *g = table;
            }
        }
        Err(e) => crate::telemetry::debug_log(&format!(
            "[catalog] support_card_level unavailable ({}); veteran decks without level",
            err(e)
        )),
    }
    if let Ok(mut guard) = CARD_LOOKS.lock() {
        *guard = Some(CardLooks { chara, dress });
    }
    Ok(())
}

pub(crate) fn add_card_looks(items: &mut [Value]) {
    let guard = CARD_LOOKS.lock().ok();
    let looks = guard.as_ref().and_then(|g| g.as_ref());
    let levels = SUPPORT_LEVELS.lock().map(|g| g.clone()).unwrap_or_default();
    for item in items {
        apply_card_looks(item, looks);
        apply_support_levels(item, &levels);
    }
}

fn apply_support_levels(item: &mut Value, table: &[(i32, i32, i64)]) {
    if table.is_empty() {
        return;
    }
    let Some(list) = item
        .get_mut("support_card_list")
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    for card in list {
        let int = |k: &str| card.get(k).and_then(Value::as_i64);
        let (Some(id), Some(exp)) = (int("support_card_id"), int("exp")) else {
            continue;
        };
        let rarity = (id / 10_000) as i32;
        if !(1..=3).contains(&rarity) {
            continue;
        }
        if let (Some(level), Some(obj)) = (support_level(table, rarity, exp), card.as_object_mut())
        {
            obj.insert("level".to_owned(), json!(level));
        }
    }
}

fn apply_card_looks(item: &mut Value, looks: Option<&CardLooks>) {
    let int = |k: &str| item.get(k).and_then(Value::as_i64).map(|v| v as i32);
    let Some(card_id) = int("card_id").filter(|id| *id > 0) else {
        return;
    };
    let rarity = int("rarity");
    let chara = looks
        .and_then(|l| l.chara.get(&card_id).copied())
        .unwrap_or(card_id / 100);
    let dress = looks
        .zip(rarity)
        .and_then(|(l, r)| l.dress.get(&(card_id, r)).copied())
        .filter(|d| *d > 0);
    if let Some(obj) = item.as_object_mut() {
        obj.insert("chara_id".to_owned(), json!(chara));
        obj.insert("dress_id".to_owned(), json!(dress));
    }
}

pub(crate) unsafe fn load_skills() -> Result<(), String> {
    if SKILLS.lock().map(|g| g.is_some()).unwrap_or(false) {
        return Ok(());
    }
    let api = crate::telemetry::API.ok_or("telemetry API is not initialized")?;
    use crate::telemetry::{master_rows, Col, MasterError};
    let err = |e: MasterError| match e {
        MasterError::NotReady => "master.mdb reader is not ready".to_owned(),
        MasterError::Failed(m) => m,
    };
    let full = master_rows(
        &api,
        "SELECT s.id, s.rarity, s.icon_id, t.text FROM skill_data s \
         JOIN text_data t ON t.id = 47 AND t.\"index\" = s.id",
        &[Col::Int, Col::Int, Col::Int, Col::Text],
    );
    let rows: Vec<SkillRow> = match full {
        Ok(rows) => rows
            .into_iter()
            .map(|r| SkillRow {
                id: r[0].as_i64().unwrap_or(0) as i32,
                rarity: r[1].as_i64().map(|v| v as i32),
                icon_id: r[2].as_i64().map(|v| v as i32),
                name: r[3].as_str().unwrap_or("").to_owned(),
            })
            .collect(),
        Err(e) => {
            crate::telemetry::debug_log(&format!(
                "[catalog] skill_data query failed ({}); names only",
                err(e)
            ));
            master_rows(
                &api,
                "SELECT \"index\", text FROM text_data WHERE id = 47",
                &[Col::Int, Col::Text],
            )
            .map_err(err)?
            .into_iter()
            .map(|r| SkillRow {
                id: r[0].as_i64().unwrap_or(0) as i32,
                name: r[1].as_str().unwrap_or("").to_owned(),
                rarity: None,
                icon_id: None,
            })
            .collect()
        }
    };
    let rows: Vec<SkillRow> = rows
        .into_iter()
        .filter(|r| r.id > 0 && !r.name.trim().is_empty())
        .collect();
    if rows.is_empty() {
        return Err("master.mdb returned no skills".to_owned());
    }
    if let Ok(mut guard) = SKILLS.lock() {
        *guard = Some(rows);
    }
    Ok(())
}

pub(crate) fn skills_loaded() -> bool {
    SKILLS.lock().map(|g| g.is_some()).unwrap_or(false)
}

pub(crate) fn search_skills(q: &str, limit: usize) -> Vec<Value> {
    let guard = match SKILLS.lock() {
        Ok(g) => g,
        Err(_) => return Vec::new(),
    };
    let Some(rows) = guard.as_ref() else {
        return Vec::new();
    };
    rank_skills(rows, q, limit)
        .into_iter()
        .map(|r| json!({ "skill_id": r.id, "name": r.name, "rarity": r.rarity, "icon_id": r.icon_id }))
        .collect()
}

pub(crate) fn rank_skills<'a>(rows: &'a [SkillRow], q: &str, limit: usize) -> Vec<&'a SkillRow> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    if let Ok(id) = q.parse::<i32>() {
        return rows.iter().filter(|r| r.id == id).take(limit).collect();
    }
    let mut hits: Vec<(u8, &SkillRow)> = rows
        .iter()
        .filter_map(|r| {
            let name = r.name.to_lowercase();
            if name.starts_with(&q) {
                Some((0, r))
            } else if name.contains(&q) {
                Some((1, r))
            } else {
                None
            }
        })
        .collect();
    hits.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.name.len().cmp(&b.1.name.len()))
            .then(a.1.id.cmp(&b.1.id))
    });
    hits.into_iter().take(limit).map(|(_, r)| r).collect()
}

#[cfg(test)]
mod tests;
