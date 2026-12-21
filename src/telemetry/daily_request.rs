//! Daily mission requests sent through `agnes_request`.

use std::sync::Mutex;

use serde_json::{json, Map, Value};

use super::agnes_request::{msgpack_slice, send, Seg, Sent, BODY_VARS};

pub(crate) const DAILY_ENDPOINTS: &[&str] = &[
    "mission/index",
    "daily_race/index",
    "daily_race_skip/race_skip",
    "team_stadium/index",
    "team_stadium/opponent_list",
    "team_stadium/decide_frame_order",
    "team_stadium/start",
    "team_stadium/replay_check",
    "team_stadium/all_race_end",
    "daily_legend_race/index",
    "daily_legend_race/race_entry",
    "daily_legend_race/reflect_item_effect",
    "daily_legend_race/race_start",
    "daily_legend_race/replay_check",
];

pub(crate) const DAILY_RACE_IDS: std::ops::RangeInclusive<i64> = 1..=8;
const TICKET_ITEM_ID: i64 = 96;

const TEAM_TRIAL_ROUNDS: i64 = 5;
const MISSION_TYPE_DAILY: i64 = 1;
const NET_RETRY_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
const NET_RETRIES: usize = 6;
const ITEM_CATEGORY_PIECE: i64 = 102;
const ITEM_CATEGORY_CARAT: i64 = 90;
const CARAT_ITEM_ID: i64 = 43;

static BUSY: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RaceSkip {
    pub daily_race_id: i64,
    pub trained_chara_id: i64,
    pub count: i64,
    pub running_style: i64,
}

impl RaceSkip {
    pub(crate) fn from_json(v: &Value) -> Result<Self, String> {
        let int = |k: &str| {
            v.get(k)
                .and_then(Value::as_i64)
                .ok_or_else(|| format!("{k} (integer) is required"))
        };
        let p = Self {
            daily_race_id: int("daily_race_id")?,
            trained_chara_id: int("trained_chara_id")?,
            count: int("count")?,
            running_style: int("running_style")?,
        };
        if !DAILY_RACE_IDS.contains(&p.daily_race_id) {
            return Err("daily_race_id must be 1-8".to_owned());
        }
        if p.trained_chara_id <= 0 {
            return Err("trained_chara_id must be positive".to_owned());
        }
        if !(1..=99).contains(&p.count) {
            return Err("count must be 1-99".to_owned());
        }
        if !(1..=4).contains(&p.running_style) {
            return Err("running_style must be 1-4".to_owned());
        }
        Ok(p)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LegendRace {
    pub daily_legend_race_id: i64,
    pub trained_chara_id: i64,
    pub running_style: i64,
}

impl LegendRace {
    pub(crate) fn from_json(v: &Value) -> Result<Self, String> {
        let int = |k: &str| {
            v.get(k)
                .and_then(Value::as_i64)
                .ok_or_else(|| format!("{k} (integer) is required"))
        };
        let p = Self {
            daily_legend_race_id: int("daily_legend_race_id")?,
            trained_chara_id: int("trained_chara_id")?,
            running_style: int("running_style")?,
        };
        if p.daily_legend_race_id <= 0 {
            return Err("daily_legend_race_id must be positive".to_owned());
        }
        if p.trained_chara_id <= 0 {
            return Err("trained_chara_id must be positive".to_owned());
        }
        if !(1..=4).contains(&p.running_style) {
            return Err("running_style must be 1-4".to_owned());
        }
        Ok(p)
    }
}

fn body_with(fields: Value) -> Value {
    let mut map = match fields {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    for name in BODY_VARS {
        map.entry(*name)
            .or_insert_with(|| Value::String(format!("<{name}>")));
    }
    Value::Object(map)
}

fn code_of(response: &Value) -> Option<i64> {
    response.get("response_code").and_then(Value::as_i64)
}

fn call(endpoint: &str, fields: Value, raws: &[(&str, &[u8])]) -> Result<Sent, String> {
    if !DAILY_ENDPOINTS.contains(&endpoint) {
        return Err(format!("{endpoint}: not a Daily mission endpoint"));
    }
    let sent = send(endpoint, &body_with(fields), raws, None, true)
        .map_err(|e| format!("{endpoint}: {}", e.message))?;
    if sent.status != 200 {
        return Err(format!("{endpoint}: HTTP {}", sent.status));
    }
    match code_of(&sent.response) {
        Some(1) => Ok(sent),
        code => Err(format!(
            "{endpoint}: response_code {}",
            code.map_or("missing".to_owned(), |c| c.to_string())
        )),
    }
}

fn lock() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    BUSY.try_lock()
        .map_err(|_| "another Daily request chain is running".to_owned())
}

fn data(sent: &Sent) -> &Value {
    sent.response.get("data").unwrap_or(&Value::Null)
}

fn missions_of(sent: &Sent) -> Value {
    sent.response
        .pointer("/data_headers/notifications/mission")
        .cloned()
        .unwrap_or(Value::Null)
}

fn status() -> Result<Value, String> {
    crate::runtime::run_on_main(
        || unsafe { crate::screen::daily_status_json() },
        3000,
    )?
}

fn records_of(index: &Value) -> Vec<Value> {
    index
        .get("daily_race_record_array")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn race_skippable(records: &[Value], daily_race_id: i64) -> bool {
    records.iter().any(|r| {
        r.get("daily_race_id").and_then(Value::as_i64) == Some(daily_race_id)
            && r.get("is_cleared").and_then(Value::as_i64) == Some(1)
            && r.get("is_played").and_then(Value::as_i64) == Some(1)
    })
}

fn race_index_inner() -> Result<Value, String> {
    let sent = call("daily_race/index", json!({}), &[])?;
    let d = data(&sent);
    Ok(json!({
        "records": records_of(d),
        "purchase_num": d.get("purchase_num").cloned().unwrap_or(Value::Null),
    }))
}

pub(crate) fn race_index() -> Result<Value, String> {
    let _busy = lock()?;
    race_index_inner()
}

fn ticket_count(item_info: &Value) -> Option<i64> {
    item_info.as_array()?.iter().find_map(|i| {
        (i.get("item_id").and_then(Value::as_i64) == Some(TICKET_ITEM_ID))
            .then(|| i.get("number").and_then(Value::as_i64))
            .flatten()
    })
}

pub(crate) fn race_skip(p: RaceSkip) -> Result<Value, String> {
    let _busy = lock()?;

    let current = crate::runtime::run_on_main(
        || unsafe { crate::screen::current_viewer_id() },
        3000,
    )?;
    if let Some(c) = current {
        super::adopt_veteran_owner(c);
    }
    runner_check(
        super::veteran_owner(),
        current,
        super::veteran_json().as_ref(),
        p.trained_chara_id,
    )?;
    let index = race_index_inner()?;
    if !race_skippable(
        index["records"].as_array().map_or(&[][..], |v| v),
        p.daily_race_id,
    ) {
        return Err(format!(
            "daily race {} has not been won yet (is_cleared / is_played = 0): win it once in the game first",
            p.daily_race_id
        ));
    }
    let have = status()?
        .pointer("/daily_race_tickets/have")
        .and_then(Value::as_i64)
        .ok_or("Daily Race tickets unavailable")?;
    if have < p.count {
        return Err(format!(
            "not enough Daily Race tickets: have {have}, need {}",
            p.count
        ));
    }
    let sent = call(
        "daily_race_skip/race_skip",
        json!({
            "daily_race_id": p.daily_race_id,
            "trained_chara_id": p.trained_chara_id,
            "race_skip_count": p.count,
            "client_own_num": have,
            "running_style": p.running_style,
        }),
        &[],
    )?;
    let d = data(&sent);
    let ranks: Vec<Value> = d
        .get("race_reward_array")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|r| r.get("rank").cloned().unwrap_or(Value::Null))
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({
        "daily_race_id": p.daily_race_id,
        "count": p.count,
        "tickets_before": have,
        "tickets_left": d.get("item_info_array").and_then(ticket_count),
        "ranks": ranks,
        "missions": missions_of(&sent),
    }))
}

pub(crate) fn runner_check(
    owner: Option<i64>,
    current: Option<i64>,
    veterans: Option<&Value>,
    trained_chara_id: i64,
) -> Result<(), String> {
    let current = current.ok_or("the game is not signed in")?;
    match owner {
        Some(o) if o != current => {
            return Err(format!(
                "runner {trained_chara_id} is not a veteran of the signed-in trainer: the saved veterans belong to another trainer"
            ))
        }
        None => return Err("runner cannot be checked: veterans not captured yet for this trainer".to_owned()),
        _ => {}
    }
    let owned = veterans.and_then(Value::as_array).is_some_and(|list| {
        list.iter().any(|v| {
            v.get("trained_chara_id").and_then(Value::as_i64) == Some(trained_chara_id)
                && super::is_own_veteran(v)
        })
    });
    if owned {
        Ok(())
    } else {
        Err(format!(
            "runner {trained_chara_id} is not a veteran of the signed-in trainer: pick the runner again"
        ))
    }
}

pub(crate) fn opponent_index(list: &Value, strength: i64) -> Option<usize> {
    list.as_array()?
        .iter()
        .position(|o| o.get("strength").and_then(Value::as_i64) == Some(strength))
}

pub(crate) fn fans_gained(end: &Value) -> i64 {
    end.get("add_fan_info_array")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|f| f.get("add_fan").and_then(Value::as_i64))
                .sum()
        })
        .unwrap_or(0)
}

pub(crate) fn team_trial(strength: i64) -> Result<Value, String> {
    if !(1..=3).contains(&strength) {
        return Err("strength must be 1, 2 or 3".to_owned());
    }
    let _busy = lock()?;
    let rp = status()?
        .pointer("/rp/current")
        .and_then(Value::as_i64)
        .ok_or("RP unavailable")?;
    if rp < 1 {
        return Err("no RP left (0): Team Trial skipped".to_owned());
    }
    let mut done: Vec<&str> = Vec::new();
    let stopped = |done: &[&str], e: String| {
        if done.is_empty() {
            e
        } else {
            format!("{e} (after {})", done.join(", "))
        }
    };

    let index = call("team_stadium/index", json!({}), &[]).map_err(|e| stopped(&done, e))?;
    done.push("index");
    let race_status = data(&index)
        .get("race_status")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if race_status != 0 {
        return Err(stopped(
            &done,
            format!("a Team Trial is already in progress (race_status {race_status}): finish it in the game"),
        ));
    }

    let list = call("team_stadium/opponent_list", json!({}), &[]).map_err(|e| stopped(&done, e))?;
    done.push("opponent_list");
    let opponents = data(&list)
        .get("opponent_info_array")
        .cloned()
        .unwrap_or(Value::Null);
    let i = opponent_index(&opponents, strength)
        .ok_or_else(|| stopped(&done, format!("no opponent with strength {strength}")))?;
    let raw = msgpack_slice(
        &list.raw,
        &[
            Seg::Key("data"),
            Seg::Key("opponent_info_array"),
            Seg::Index(i),
        ],
    )
    .ok_or_else(|| {
        stopped(
            &done,
            "opponent_info not found in the raw response".to_owned(),
        )
    })?;
    let evaluation = opponents[i]
        .get("evaluation_point")
        .cloned()
        .unwrap_or(Value::Null);

    call(
        "team_stadium/decide_frame_order",
        json!({ "opponent_info": "<raw:opponent_info>" }),
        &[("opponent_info", raw)],
    )
    .map_err(|e| stopped(&done, e))?;
    done.push("decide_frame_order");

    let start = call("team_stadium/start", json!({ "item_id_array": [] }), &[])
        .map_err(|e| stopped(&done, e))?;
    done.push("start");
    let rp_after = data(&start)
        .pointer("/rp_info/current_rp")
        .cloned()
        .unwrap_or(Value::Null);

    call(
        "team_stadium/replay_check",
        json!({ "round": TEAM_TRIAL_ROUNDS }),
        &[],
    )
    .map_err(|e| stopped(&done, e))?;
    done.push("replay_check");

    let end = call("team_stadium/all_race_end", json!({}), &[]).map_err(|e| stopped(&done, e))?;
    let d = data(&end);
    Ok(json!({
        "strength": strength,
        "opponent_evaluation_point": evaluation,
        "rp_before": rp,
        "rp_after": rp_after,
        "fans": fans_gained(d),
        "final_win_type": d.get("final_win_type").cloned().unwrap_or(Value::Null),
        "total_score": d.pointer("/total_score_info/final_total_score").cloned().unwrap_or(Value::Null),
        "missions": missions_of(&end),
    }))
}

fn state_name(state: i64) -> &'static str {
    match state {
        0 => "not_clear",
        1 => "clear",
        2 => "got_reward",
        _ => "unknown",
    }
}

pub(crate) fn daily_from_index(list: &[Value], master: &[Value]) -> Value {
    let int = |v: &Value, i: usize| v.get(i).and_then(Value::as_i64).unwrap_or(0);
    let by_id: std::collections::HashMap<i64, &Value> =
        master.iter().map(|row| (int(row, 0), row)).collect();
    let mut unknown = 0;
    let mut missions: Vec<Value> = Vec::new();
    for m in list {
        let field = |k: &str| m.get(k).and_then(Value::as_i64);
        if field("mission_type") != Some(MISSION_TYPE_DAILY) {
            continue;
        }
        let Some(id) = field("mission_id") else {
            continue;
        };
        let Some(row) = by_id.get(&id) else {
            unknown += 1;
            continue;
        };
        let state = field("mission_status").unwrap_or(-1);
        missions.push(json!({
            "id": id,
            "name": row.get(7).and_then(Value::as_str).unwrap_or(""),
            "type": MISSION_TYPE_DAILY,
            "state": state,
            "state_name": state_name(state),
            "progress": [field("exec_count").unwrap_or(0), int(row, 2)],
            "reward": {
                "category": int(row, 4),
                "id": int(row, 5),
                "num": int(row, 6),
                "name": row.get(8).cloned().unwrap_or(Value::Null),
            },
            "transition_type": int(row, 1),
            "order": int(row, 3),
        }));
    }
    missions.sort_by_key(|m| {
        (
            m["order"].as_i64().unwrap_or(0),
            m["id"].as_i64().unwrap_or(0),
        )
    });
    let count = |s: i64| missions.iter().filter(|m| m["state"] == json!(s)).count();
    json!({
        "source": "mission/index",
        "summary": { "not_clear": count(0), "clear": count(1), "got_reward": count(2) },
        "unknown": unknown,
        "missions": missions,
    })
}

pub(crate) fn mission_index() -> Result<Value, String> {
    let _busy = lock()?;
    let sent = call("mission/index", json!({}), &[])?;
    let list = data(&sent)
        .get("mission_list")
        .and_then(Value::as_array)
        .cloned()
        .ok_or("mission/index: no data.mission_list")?;
    let master = crate::runtime::run_on_main(
        || unsafe { crate::screen::daily_master_missions() },
        5000,
    )??;
    if master.is_empty() {
        return Err("master mission_data has no Daily missions".to_owned());
    }
    Ok(daily_from_index(&list, &master))
}

pub(crate) fn is_network_error(message: &str, status: Option<u16>) -> bool {
    match status {
        Some(s) => s == 0 || s >= 500,
        None => message.contains("network error") || message.contains("no result within"),
    }
}

fn call_retrying(endpoint: &str, fields: Value) -> Result<Sent, String> {
    if !DAILY_ENDPOINTS.contains(&endpoint) {
        return Err(format!("{endpoint}: not a Daily mission endpoint"));
    }
    let mut attempt = 0;
    loop {
        let (error, network) = match send(endpoint, &body_with(fields.clone()), &[], None, true) {
            Ok(sent) if sent.status == 200 => {
                return match code_of(&sent.response) {
                    Some(1) => Ok(sent),
                    code => Err(format!(
                        "{endpoint}: response_code {}",
                        code.map_or("missing".to_owned(), |c| c.to_string())
                    )),
                };
            }
            Ok(sent) => (format!("{endpoint}: HTTP {}", sent.status), is_network_error("", Some(sent.status))),
            Err(e) => {
                let network = !e.bad && is_network_error(&e.message, None);
                (format!("{endpoint}: {}", e.message), network)
            }
        };
        if !network || attempt >= NET_RETRIES {
            return Err(if network { format!("{error} (gave up after {attempt} retries)") } else { error });
        }
        attempt += 1;
        crate::telemetry::debug_log(&format!(
            "[daily-legend] {error}: retry {attempt}/{NET_RETRIES} in {} s",
            NET_RETRY_WAIT.as_secs()
        ));
        std::thread::sleep(NET_RETRY_WAIT);
    }
}

fn ground_name(g: i64) -> &'static str {
    match g {
        1 => "turf",
        2 => "dirt",
        _ => "unknown",
    }
}

fn turn_name(t: i64) -> &'static str {
    match t {
        1 => "right",
        2 => "left",
        3 => "straight_right",
        4 => "straight",
        _ => "unknown",
    }
}

fn course_name(c: i64) -> Option<&'static str> {
    match c {
        2 => Some("inner"),
        3 => Some("outer"),
        4 => Some("outer_to_inner"),
        _ => None,
    }
}

pub(crate) fn legend_races(master: &[Value], records: &[Value], now: i64) -> Vec<Value> {
    let int = |row: &Value, i: usize| row.get(i).and_then(Value::as_i64).unwrap_or(0);
    let text = |row: &Value, i: usize| row.get(i).and_then(Value::as_str).unwrap_or("").to_owned();
    master
        .iter()
        .filter(|row| int(row, 1) <= now)
        .map(|row| {
            let id = int(row, 0);
            let record = records
                .iter()
                .find(|r| r.get("daily_legend_race_id").and_then(Value::as_i64) == Some(id));
            let flag = |k: &str| record.and_then(|r| r.get(k)).and_then(Value::as_i64) == Some(1);

            let rewards = [(int(row, 4), int(row, 5), int(row, 6)), (int(row, 7), int(row, 8), int(row, 9))];
            let pieces = rewards.iter().find(|r| r.0 == ITEM_CATEGORY_PIECE);
            let carats = rewards
                .iter()
                .find(|r| r.0 == ITEM_CATEGORY_CARAT && r.1 == CARAT_ITEM_ID)
                .map_or(0, |r| r.2);
            json!({
                "daily_legend_race_id": id,
                "trainee": {
                    "chara_id": int(row, 3),
                    "name": text(row, 16),
                    "card_id": pieces.map(|p| p.1),
                },
                "star_pieces": pieces.map_or(0, |p| p.2),
                "first_clear_carats": carats,
                "played": flag("is_played"),
                "cleared": flag("is_cleared"),
                "race_instance_id": int(row, 10),
                "race_name": text(row, 17),
                "track": text(row, 18),
                "track_id": int(row, 11),
                "distance": int(row, 12),
                "ground": ground_name(int(row, 13)),
                "turn": turn_name(int(row, 14)),
                "course": course_name(int(row, 15)),
                "cost": int(row, 2),
            })
        })
        .collect()
}

fn legend_master() -> Result<Vec<Value>, String> {
    let master = crate::runtime::run_on_main(|| unsafe { crate::screen::daily_legend_master() }, 5000)??;
    if master.is_empty() {
        return Err("master daily_legend_race is empty".to_owned());
    }
    Ok(master)
}

fn server_time(sent: &Sent) -> i64 {
    sent.response
        .pointer("/data_headers/servertime")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64)
        })
}

fn legend_index_inner() -> Result<(Vec<Value>, i64), String> {
    let sent = call_retrying("daily_legend_race/index", json!({}))?;
    let records = data(&sent)
        .get("daily_legend_race_record_array")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let races = legend_races(&legend_master()?, &records, server_time(&sent));
    Ok((races, server_time(&sent)))
}

fn legend_tickets() -> Result<i64, String> {
    status()?
        .pointer("/legend_race_tickets/have")
        .and_then(Value::as_i64)
        .ok_or_else(|| "Daily Legend Race tickets unavailable".to_owned())
}

pub(crate) fn legend_index() -> Result<Value, String> {
    let _busy = lock()?;
    let (races, _) = legend_index_inner()?;
    Ok(json!({ "races": races, "tickets": legend_tickets().ok() }))
}

pub(crate) fn legend_rewards(replay: &Value) -> (i64, i64) {
    let pieces = replay
        .pointer("/reward_summary_info/add_piece_list")
        .and_then(Value::as_array)
        .map_or(0, |a| a.iter().filter_map(|p| p.get("piece_num").and_then(Value::as_i64)).sum());
    let carats = ["first_clear_reward_array", "drop_reward_array", "victory_reward_array"]
        .iter()
        .filter_map(|k| replay.get(*k).and_then(Value::as_array))
        .flatten()
        .filter(|r| {
            r.get("item_type").and_then(Value::as_i64) == Some(ITEM_CATEGORY_CARAT)
                && r.get("item_id").and_then(Value::as_i64) == Some(CARAT_ITEM_ID)
        })
        .filter_map(|r| r.get("item_num").and_then(Value::as_i64))
        .sum();
    (pieces, carats)
}

pub(crate) fn legend_race(p: LegendRace) -> Result<Value, String> {
    let _busy = lock()?;
    let current = crate::runtime::run_on_main(|| unsafe { crate::screen::current_viewer_id() }, 3000)?;
    if let Some(c) = current {
        super::adopt_veteran_owner(c);
    }
    runner_check(super::veteran_owner(), current, super::veteran_json().as_ref(), p.trained_chara_id)?;
    let (races, _) = legend_index_inner()?;
    let race = races
        .iter()
        .find(|r| r["daily_legend_race_id"] == json!(p.daily_legend_race_id))
        .ok_or_else(|| format!("daily legend race {} is not open", p.daily_legend_race_id))?;
    let cost = race["cost"].as_i64().unwrap_or(1).max(1);
    let have = legend_tickets()?;
    if have < cost {
        return Err(format!("not enough Daily Legend Race tickets: have {have}, need {cost}"));
    }
    let first_time = race["cleared"] != json!(true);
    call_retrying(
        "daily_legend_race/race_entry",
        json!({ "daily_legend_race_id": p.daily_legend_race_id, "trained_chara_id": p.trained_chara_id }),
    )?;
    let effect = call_retrying("daily_legend_race/reflect_item_effect", json!({ "item_id_array": [] }))?;
    let tickets_left = data(&effect)
        .get("item_info_array")
        .and_then(Value::as_array)
        .and_then(|a| {
            a.iter().find_map(|i| {
                (i.get("item_id").and_then(Value::as_i64) == Some(crate::screen::LEGEND_RACE_TICKET_ITEM as i64))
                    .then(|| i.get("number").and_then(Value::as_i64))
                    .flatten()
            })
        });
    call_retrying(
        "daily_legend_race/race_start",
        json!({ "running_style": p.running_style, "is_short": 1 }),
    )?;
    let replay = call_retrying("daily_legend_race/replay_check", json!({}))?;
    let d = data(&replay);
    let (pieces, carats) = legend_rewards(d);
    Ok(json!({
        "daily_legend_race_id": p.daily_legend_race_id,
        "rank": d.get("rank").cloned().unwrap_or(Value::Null),
        "first_clear": first_time && d.get("rank").and_then(Value::as_i64) == Some(1),
        "star_pieces": pieces,
        "carats": carats,
        "tickets_before": have,
        "tickets_left": tickets_left,
        "missions": missions_of(&replay),
    }))
}

#[cfg(test)]
mod tests;
