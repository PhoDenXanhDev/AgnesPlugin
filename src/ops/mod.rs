use std::thread;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::screen;

pub(crate) mod models;

pub(crate) const QUERY_PATHS: &[&str] = &[
    "health",
    "screen",
    "veterans/data",
    "trainer/profile",
    "career",
    "race",
    "support/decks",
    "support/cards",
    "support/friends",
    "final/info",
    "veterans",
    "scenarios",
    "trainees",
    "campaigns",
    "setup/status",
    "resources",
    "account",
    "career/state",
    "career/fans",

    "missions/daily",
    "daily/status",
    "catalog/scenarios",
    "catalog/trainees",
    "catalog/veterans",
    "catalog/support/cards",
    "catalog/support/decks",
    "catalog/agendas",
    "catalog/skills",

    "mouse/classes",
    "mouse/trace",
    "mouse/scan",
    "mouse/graph",
    "mouse/slots",
    "mouse/atlas",

    "ui/find-field",

    "account/tp-dialog",
];

const PAGE_DEFAULT: usize = 50;
const PAGE_MAX: usize = 500;
const SKILL_LIMIT_DEFAULT: usize = 20;
const SKILL_LIMIT_MAX: usize = 100;

pub(crate) const SETUP_OPS: &[&str] = &[
    "screen/force-homehub",
    "screen/goto-career-start",
    "screen/test-home-career-click",
    "career/select-trainee",
    "scenarios/switch",
    "veterans/select",
    "support/deck/switch",
    "support/card/select",
    "support/deck/cards",
    "support/friend/select",
    "support/friend/refresh",
    "support/refresh",
    "support/refresh-silent",
    "final/strategy",
    "final/focus",
    "final/agenda/load",
    "final/agenda/set",
    "final/skill/add",
    "final/skill/picker",
    "trainees/refresh",
    "scenarios/refresh",
    "veterans/refresh",
    "ui/click-field",
    "ui/click-dialog",
    "account/recover-tp",

    "daily/relogin",
    "daily/mission-index",
    "daily/race-index",
    "daily/race-skip",
    "daily/legend-race-index",
    "daily/legend-race",
    "daily/team-trial",
];

pub(crate) type OpResult = Result<Value, OpError>;

#[cfg(test)]
mod catalog_tests {
    use super::*;

    #[test]
    fn title_screen_allows_only_dialogs_and_the_start_button() {
        assert!(title_setup_allowed(
            "ui/click-dialog",
            &json!({ "id": 2, "button": "center" })
        ));
        let start = json!({ "owner": "TitleView", "field": "StartButton", "kind": "click" });
        assert!(title_setup_allowed("ui/click-field", &start));
        assert!(title_setup_allowed(
            "ui/click-field",
            &json!({ "owner": "Gallop.TitleView", "field": "StartButton" })
        ));
        assert!(!title_setup_allowed(
            "ui/click-field",
            &json!({ "owner": "TitleView", "field": "MenuButton" })
        ));
        assert!(!title_setup_allowed(
            "ui/click-field",
            &json!({ "owner": "PartsMissionButton", "field": "_button" })
        ));
        assert!(!title_setup_allowed("daily/relogin", &Value::Null));
        assert!(!title_setup_allowed("screen/force-homehub", &Value::Null));
    }

    #[test]
    fn params_accept_numbers_and_strings() {
        let p = json!({ "a": 5, "b": " 7 ", "c": "x", "d": true });
        assert_eq!(param_i64(&p, "a"), Some(5));
        assert_eq!(param_i64(&p, "b"), Some(7));
        assert_eq!(param_i64(&p, "c"), None);
        assert_eq!(param_i64(&p, "d"), None);
        assert_eq!(param_i64(&Value::Null, "a"), None);
    }

    #[test]
    fn paginate_slices_and_reports_next() {
        let items: Vec<Value> = (0..120).map(|i| json!(i)).collect();
        let page = paginate(items.clone(), &Value::Null);
        assert_eq!(page["total"], 120);
        assert_eq!(page["limit"], PAGE_DEFAULT);
        assert_eq!(page["items"].as_array().unwrap().len(), PAGE_DEFAULT);
        assert_eq!(page["next_offset"], PAGE_DEFAULT);

        let last = paginate(items.clone(), &json!({ "offset": "100", "limit": "50" }));
        assert_eq!(last["items"].as_array().unwrap().len(), 20);
        assert_eq!(last["items"][0], 100);
        assert!(last["next_offset"].is_null());

        let capped = paginate(items.clone(), &json!({ "limit": 100000 }));
        assert_eq!(capped["limit"], PAGE_MAX);
        let past = paginate(items, &json!({ "offset": 999, "limit": 0 }));
        assert_eq!(past["limit"], 1);
        assert!(past["items"].as_array().unwrap().is_empty());
    }

    #[test]
    fn catalog_paths_are_listed() {
        for p in [
            "catalog/scenarios",
            "catalog/trainees",
            "catalog/veterans",
            "catalog/support/cards",
            "catalog/support/decks",
            "catalog/agendas",
            "catalog/skills",
        ] {
            assert!(QUERY_PATHS.contains(&p), "{p}");
        }
    }

    #[test]
    fn veterans_reject_unknown_source() {
        let err = catalog_veterans(&json!({ "source": "x" })).unwrap_err();
        assert_eq!(err.status, 400);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OpError {
    pub status: u16,
    pub message: String,
}

impl OpError {
    fn new(status: u16, message: impl ToString) -> Self {
        Self {
            status,
            message: message.to_string(),
        }
    }
}

fn param_i64(params: &Value, key: &str) -> Option<i64> {
    match params.get(key)? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn param_str<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params.get(key).and_then(Value::as_str)
}

fn paginate(items: Vec<Value>, params: &Value) -> Value {
    let total = items.len();
    let offset = param_i64(params, "offset").unwrap_or(0).max(0) as usize;
    let limit = param_i64(params, "limit")
        .map(|l| (l.max(1) as usize).min(PAGE_MAX))
        .unwrap_or(PAGE_DEFAULT);
    let page: Vec<Value> = items.into_iter().skip(offset).take(limit).collect();
    let end = offset.saturating_add(page.len());
    json!({
        "total": total,
        "offset": offset,
        "limit": limit,
        "next_offset": if end < total { json!(end) } else { Value::Null },
        "items": page,
    })
}

fn file_mtime_seconds(path: &std::path::Path) -> Option<u64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    modified
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

fn catalog_veterans(params: &Value) -> OpResult {
    let source = param_str(params, "source").unwrap_or("trainer");
    let (file, live) = match source {
        "trainer" => ("veterans.json", crate::telemetry::veteran_json()),
        "friend" => ("guest_veteran.json", None),
        _ => return Err(OpError::new(400, "source must be trainer or friend")),
    };
    let path = crate::telemetry::output_path(file);
    let fetched_at = file_mtime_seconds(&path);
    let value = match live {
        Some(v) => v,
        None => {
            let text = std::fs::read_to_string(&path).map_err(|_| {
                OpError::new(404, format!("{source} veterans not captured yet: open Career Start > Legacy select once"))
            })?;
            serde_json::from_str(&text)
                .map_err(|e| OpError::new(500, format!("{file} is invalid: {e}")))?
        }
    };

    let owner = if source == "trainer" {
        trainer_veterans_owner()?
    } else {
        friend_veterans_owner()?
    };

    let value = if source == "trainer" { crate::telemetry::own_veterans(value) } else { value };
    let items = match value {
        Value::Array(items) => items,
        other => vec![other],
    };
    let mut page = paginate(items, params);
    page["viewer_id"] = json!(owner);

    if !screen::card_looks_loaded() {
        if let Err(e) = on_main(|| unsafe { screen::load_card_looks() }) {
            crate::telemetry::debug_log(&format!(
                "[catalog] card looks unavailable: {}",
                e.message
            ));
        }
    }
    if let Some(items) = page.get_mut("items").and_then(Value::as_array_mut) {
        screen::add_card_looks(items);
    }
    page["source"] = json!(source);
    page["fetched_at"] = json!(fetched_at);
    Ok(page)
}

fn trainer_veterans_owner() -> Result<Option<i64>, OpError> {
    let current = on_main(|| Ok(unsafe { screen::current_viewer_id() }))
        .ok()
        .flatten();
    if let Some(current) = current {
        crate::telemetry::adopt_veteran_owner(current);
    }
    let owner = crate::telemetry::veteran_owner();
    veterans_owner_check(owner, current)?;
    Ok(owner.or(current))
}

#[cfg(test)]
#[test]
fn veterans_of_another_trainer_are_refused() {
    assert!(veterans_owner_check(Some(1), Some(2)).is_err());
    assert!(veterans_owner_check(Some(1), Some(1)).is_ok());
    assert!(veterans_owner_check(None, Some(1)).is_ok());
    assert!(veterans_owner_check(Some(1), None).is_ok());
}

fn friend_veterans_owner() -> Result<Option<i64>, OpError> {
    let current = on_main(|| Ok(unsafe { screen::current_viewer_id() }))
        .ok()
        .flatten();
    let owner = crate::telemetry::guest_veteran_owner();
    friend_veterans_owner_check(owner, current)?;
    Ok(owner)
}

fn friend_veterans_owner_check(owner: Option<i64>, current: Option<i64>) -> Result<(), OpError> {
    match (owner, current) {
        (Some(o), Some(c)) if o != c => Err(OpError::new(
            409,
            "the saved friend veterans belong to another trainer: open Career Start > Legacy select once with this trainer",
        )),
        (None, _) => Err(OpError::new(
            409,
            "the saved friend veterans are not tied to a trainer: open Career Start > Legacy select once",
        )),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[test]
fn friend_veterans_of_another_or_unknown_trainer_are_refused() {
    assert!(friend_veterans_owner_check(Some(1), Some(2)).is_err());
    assert!(friend_veterans_owner_check(None, Some(1)).is_err());
    assert!(friend_veterans_owner_check(None, None).is_err());
    assert!(friend_veterans_owner_check(Some(1), Some(1)).is_ok());
    assert!(friend_veterans_owner_check(Some(1), None).is_ok());
}

fn veterans_owner_check(owner: Option<i64>, current: Option<i64>) -> Result<(), OpError> {
    match (owner, current) {
        (Some(o), Some(c)) if o != c => Err(OpError::new(
            409,
            format!("the saved veterans belong to trainer {o}, not the signed-in trainer {c}: open the Veteran List in the game once"),
        )),
        _ => Ok(()),
    }
}

fn setup_status() -> Value {
    let key = |k: Option<screen::VeteranChoiceKey>| {
        k.map(|k| json!({ "trained_chara_id": k.trained_chara_id, "viewer_id": k.viewer_id }))
    };
    let (support_status, support_error) = screen::support_action_status();
    let (final_status, final_error) = screen::final_confirmation_action_status();
    json!({
        "career_start_open": screen::career_start_is_open(),
        "step": screen::career_start_step(),
        "trainee": {
            "status": screen::trainee_selection_status(),
            "error": screen::trainee_selection_error(),
            "selected_card_id": screen::selected_trainee_card_id(),
        },
        "veteran": {
            "status": screen::veteran_selection_status(),
            "error": screen::veteran_selection_error(),
            "trainer": key(screen::selected_trainer_veteran()),
            "friend": key(screen::selected_friend_veteran()),
        },
        "support": { "status": support_status, "error": support_error },
        "final": { "status": final_status, "error": final_error },
    })
}

fn recover_tp_args(body: &Value) -> Result<(crate::game_ui::TpSource, Option<i64>), OpError> {
    use crate::game_ui::TpSource;
    let source = match body.get("item_id") {
        Some(Value::String(s)) if s == "carat" => TpSource::Carat,
        Some(Value::Number(n)) => match n.as_i64() {
            Some(id) if id > 0 && id <= i32::MAX as i64 => TpSource::Item(id as i32),
            _ => {
                return Err(OpError::new(
                    400,
                    "item_id must be a positive item id or \"carat\"",
                ))
            }
        },
        _ => {
            return Err(OpError::new(
                400,
                "item_id (item id or \"carat\") is required",
            ))
        }
    };
    let max_cost = match body.get("max_cost") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_i64()
                .ok_or_else(|| OpError::new(400, "max_cost must be an integer"))?,
        ),
    };
    if source == TpSource::Carat && max_cost.is_none() {
        return Err(OpError::new(400, "max_cost is required for carat"));
    }
    Ok((source, max_cost))
}

pub(crate) fn wait_for_loaded<F: FnMut() -> bool>(mut check: F) -> bool {
    for _ in 0..1000 {
        if check() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

pub(crate) fn ensure_loaded<T, E: ToString>(
    force: bool,
    check: impl Fn() -> Result<T, E>,
    refresh: impl Fn() -> Result<(), E>,
) -> Result<T, String> {
    if !force {
        if let Ok(t) = check() {
            return Ok(t);
        }
    }
    refresh().map_err(|e| e.to_string())?;
    if !wait_for_loaded(|| check().is_ok()) {
        return Err("data refresh timed out".to_string());
    }
    check().map_err(|e| e.to_string())
}

fn title_guard(allowed: bool) -> Result<(), OpError> {
    if allowed {
        return Ok(());
    }
    if on_main(|| Ok(screen::is_title_screen()))? {
        return Err(OpError::new(
            503,
            "unavailable on the Title Screen; only `screen`, `ui/click-dialog` and the Title Start button work",
        ));
    }
    Ok(())
}

fn title_setup_allowed(op: &str, body: &Value) -> bool {
    match op {
        "ui/click-dialog" => true,
        "ui/click-field" => {
            let text = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("");
            let owner = text("owner");
            matches!(owner.strip_prefix("Gallop.").unwrap_or(owner), "TitleView")
                && text("field") == "StartButton"
                && body.get("where").map_or(true, Value::is_null)
        }
        _ => false,
    }
}

fn read_json_file(path: std::path::PathBuf, missing: &str) -> OpResult {
    let content = std::fs::read_to_string(path).map_err(|_| OpError::new(404, missing))?;
    Ok(serde_json::from_str(&content).unwrap_or(json!({})))
}

fn on_main<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, OpError> {
    crate::runtime::run_on_main(f, 3000)
        .map_err(|e| OpError::new(503, e))?
        .map_err(|e| OpError::new(404, e))
}

fn main_read(f: impl FnOnce() -> Result<Value, String> + Send + 'static) -> OpResult {
    on_main(f)
}

/// Answers a read path. `force` refreshes the data from the game screen before it is returned.
pub(crate) fn query_with(path: &str, force: bool, params: &Value) -> OpResult {
    title_guard(path == "screen")?;
    let nf = |e: String| OpError::new(404, e);
    match path {
        "health" => Ok(json!({
            "status": "ok",
            "version": env!("CARGO_PKG_VERSION"),
            "build": crate::BUILD_KIND,
        })),
        "screen" => main_read(|| Ok(json!({ "lines": screen::current_screen_lines() }))),
        "setup/status" => main_read(|| Ok(setup_status())),
        "veterans/data" => crate::telemetry::veteran_json()
            .ok_or_else(|| OpError::new(404, "veteran data has not been captured yet")),
        "trainer/profile" => {
            let profile = ensure_loaded(
                force,
                screen::trainer_profile_snapshot,
                screen::request_trainer_profile_refresh,
            )
            .map_err(nf)?;
            Ok(json!({
                "trainer_id": profile.trainer_id,
                "trainer_name": profile.trainer_name,
                "club": profile.club.map(|club| json!({ "id": club.id, "name": club.name })),
                "archive_level": profile.archive_level,
                "total_fan": profile.total_fan,
                "comment": profile.comment,
                "representative_character": profile.representative_character.map(|chara| json!({
                    "chara_id": chara.chara_id, "dress_id": chara.dress_id, "name": chara.name
                })),
                "star_umamusume": profile.star_umamusume.map(|chara| json!({
                    "trained_chara_id": chara.trained_chara_id,
                    "chara_id": chara.chara_id,
                    "card_id": chara.card_id,
                    "dress_id": chara.dress_id,
                    "name": chara.name,
                    "fans": chara.fans,
                    "rank_id": chara.rank_id,
                    "rank": chara.rank,
                    "rank_score": chara.rank_score
                })),
                "career_support": profile.career_support.map(|support| json!({
                    "support_card_id": support.support_card_id,
                    "name": support.name,
                    "type": support.support_type,
                    "support_type_id": support.support_type_id,
                    "command_id": support.command_id,
                    "level": support.level,
                    "max_level": support.max_level,
                    "limit_break_count": support.limit_break_count
                })),
                "title": profile.title.map(|title| json!({
                    "honor_id": title.honor_id, "step": title.step, "name": title.name
                })),
                "team_rank": {
                    "rank_id": profile.team_rank.rank_id,
                    "rank": profile.team_rank.rank,
                    "point": profile.team_rank.point
                }
            }))
        }
        "career/fans" => Ok(crate::telemetry::career_fans_json()),
        "career" => read_json_file(
            crate::telemetry::training_path(),
            "career data not available",
        ),
        "race" => read_json_file(
            crate::telemetry::output_path("race.json"),
            "race data not available",
        ),
        "support/decks" => {
            let snap = ensure_loaded(
                force,
                screen::support_formation_snapshot,
                screen::request_support_formation_refresh_silent,
            )
            .map_err(nf)?;
            let decks: Vec<Value> = snap
                .decks
                .iter()
                .map(|d| json!({ "id": d.id, "name": d.name, "slots": d.slots }))
                .collect();
            Ok(json!({ "selected_deck_id": snap.selected_deck_id, "decks": decks }))
        }
        "support/cards" => {
            let snap = ensure_loaded(
                force,
                screen::support_formation_snapshot,
                screen::request_support_formation_refresh_silent,
            )
            .map_err(nf)?;
            let cards: Vec<Value> = snap
                .cards
                .iter()
                .map(|c| {
                    json!({
                        "id": c.id,
                        "name": c.name,
                        "chara_id": c.chara_id,
                        "title_name": c.title_name,
                        "support_name": c.support_name,
                        "level": c.level,
                        "max_level": c.max_level,
                        "limit_break_count": c.limit_break_count,
                        "label": c.label,
                    })
                })
                .collect();
            Ok(json!({ "count": cards.len(), "support_cards": cards }))
        }
        "support/friends" => {
            let snap = screen::support_formation_snapshot().map_err(nf)?;
            let friends: Vec<Value> = snap
                .friend_cards
                .iter()
                .map(|c| {
                    json!({
                        "card_id": c.support_card_id,
                        "viewer_id": c.viewer_id,
                        "user_name": c.user_name,
                        "name": c.name,
                        "chara_id": c.chara_id,
                        "level": c.level,
                        "limit_break_count": c.limit_break_count,
                        "label": c.label,
                    })
                })
                .collect();
            Ok(json!({ "count": friends.len(), "friend_cards": friends }))
        }
        "final/info" => {
            let snap = ensure_loaded(
                force,
                screen::final_confirmation_snapshot,
                screen::request_final_confirmation_refresh_silent,
            )
            .map_err(nf)?;
            Ok(json!({
                "trainee_card_id": snap.trainee_card_id,
                "trainee_chara_id": snap.trainee_chara_id,
                "scenario_id": snap.scenario_id,
                "running_style": snap.running_style,
                "independent_available": snap.independent_available,
                "training_focus": snap.training_focus,
                "selected_agenda_deck_num": snap.selected_agenda_deck_num,
                "active_races": snap.active_races.iter().map(|(year, program_id)| json!({
                    "year": year,
                    "program_id": program_id,
                })).collect::<Vec<_>>(),
                "agendas": snap.agendas.iter().map(|a| json!({
                    "deck_num": a.deck_num,
                    "name": a.name,
                    "race_count": a.race_count,
                })).collect::<Vec<_>>(),
                "prioritized_skills": snap.prioritized_skills.iter().map(|s| json!({
                    "skill_id": s.skill_id,
                    "priority": s.priority,
                    "name": s.name,
                })).collect::<Vec<_>>(),
                "support_cards": snap.support_cards,
            }))
        }
        "veterans" => {
            let lists = ensure_loaded(
                force,
                screen::active_veteran_lists,
                screen::request_veteran_refresh,
            )
            .map_err(nf)?;
            let row = |v: &screen::VeteranChoice| {
                json!({
                    "trained_chara_id": v.key.trained_chara_id,
                    "viewer_id": v.key.viewer_id,
                    "is_event_rental": v.key.is_event_rental,
                    "label": v.label,
                })
            };
            Ok(json!({
                "trainer": lists.trainer.iter().map(row).collect::<Vec<_>>(),
                "friend": lists.friend.iter().map(row).collect::<Vec<_>>(),

                "rental": lists.rental.map(|r| json!({
                    "scenario_id": r.scenario_id,
                    "remain": r.remain,
                    "max": r.max,
                })),
                "rental_error": lists.rental_error,
            }))
        }
        "scenarios" => {
            let list = ensure_loaded(
                force,
                screen::active_scenarios,
                screen::request_scenario_refresh,
            )
            .map_err(nf)?;
            Ok(json!({
                "scenarios": list.iter().map(|s| json!({ "id": s.id, "sort_id": s.sort_id, "name": s.name })).collect::<Vec<_>>(),
            }))
        }
        "trainees" => {
            let list = ensure_loaded(
                force,
                screen::active_trainees,
                screen::request_trainee_refresh,
            )
            .map_err(nf)?;
            Ok(json!({
                "trainees": list.iter().map(|t| json!({ "card_id": t.card_id, "name": t.name })).collect::<Vec<_>>(),
            }))
        }
        "campaigns" => Ok(json!({ "campaigns": crate::telemetry::campaigns_json() })),

        "resources" => Ok(crate::telemetry::resources_json()),

        "account" => main_read(|| unsafe { screen::account_json() }),
        "career/state" => main_read(|| unsafe { screen::career_state_json() }),
        "missions/daily" => {
            let all = params
                .get("all")
                .is_some_and(|v| v == &json!(true) || v == "1" || v == "true");
            main_read(move || unsafe { screen::missions_daily_json(all) })
        }
        "daily/status" => main_read(|| unsafe { screen::daily_status_json() }),

        "catalog/scenarios" => Ok(paginate(
            on_main(|| unsafe { screen::catalog_scenarios_json() })?,
            params,
        )),
        "catalog/trainees" => Ok(paginate(
            on_main(|| unsafe { screen::catalog_trainees_json() })?,
            params,
        )),
        "catalog/support/cards" => Ok(paginate(
            on_main(|| unsafe { screen::catalog_support_cards_json() })?,
            params,
        )),
        "catalog/support/decks" => main_read(|| unsafe { screen::catalog_support_decks_json() }),
        "catalog/veterans" => catalog_veterans(params),
        #[cfg(feature = "debug-api")]
        "mouse/classes" => {
            let limit = param_i64(params, "limit")
                .map(|l| l.clamp(1, 500) as usize)
                .unwrap_or(100);
            crate::game_ui::mouse_classes(param_str(params, "q").unwrap_or(""), limit)
                .map_err(|e| OpError::new(503, e))
        }
        #[cfg(feature = "debug-api")]
        "mouse/trace" => {
            let class =
                param_str(params, "class").ok_or_else(|| OpError::new(400, "class is required"))?;
            crate::game_ui::mouse_trace(class, param_str(params, "method"))
                .map_err(|e| OpError::new(503, e))
        }
        #[cfg(feature = "debug-api")]
        "mouse/scan" => crate::game_ui::mouse_scan_to_file().map_err(|e| OpError::new(503, e)),
        "account/tp-dialog" => crate::game_ui::tp_dialog_json().map_err(|e| OpError::new(503, e)),
        "ui/find-field" => {
            let owner =
                param_str(params, "owner").ok_or_else(|| OpError::new(400, "owner is required"))?;
            let field =
                param_str(params, "field").ok_or_else(|| OpError::new(400, "field is required"))?;
            let select = crate::game_ui::parse_field_select(params.get("where"))
                .map_err(|e| OpError::new(400, e))?;
            crate::game_ui::controller_find_field(owner, field, param_str(params, "kind"), select)
                .map_err(|e| OpError::new(409, e))
        }
        #[cfg(feature = "debug-api")]
        "mouse/graph" => {
            let start =
                param_str(params, "start").ok_or_else(|| OpError::new(400, "start is required"))?;
            let max = param_i64(params, "max")
                .map(|m| m.clamp(1, 200) as usize)
                .unwrap_or(30);
            let depth = param_i64(params, "depth")
                .map(|d| d.clamp(0, 20) as usize)
                .unwrap_or(6);
            crate::game_ui::mouse_graph(start, max, depth).map_err(|e| OpError::new(503, e))
        }
        #[cfg(feature = "debug-api")]
        "mouse/atlas" => {
            let action = param_str(params, "action").unwrap_or("status");
            let node_ms = param_i64(params, "node_ms")
                .map(|m| m.clamp(200, 10_000) as u64)
                .unwrap_or(1_200);
            let parts = param_i64(params, "parts").is_some_and(|v| v != 0);
            let trees = param_i64(params, "trees").is_some_and(|v| v != 0);
            crate::game_ui::mouse_atlas(action, node_ms, parts, trees)
                .map_err(|e| OpError::new(503, e))
        }
        #[cfg(feature = "debug-api")]
        "mouse/slots" => {
            let list =
                param_str(params, "rva").ok_or_else(|| OpError::new(400, "rva is required"))?;
            let rvas: Vec<usize> = list
                .split(',')
                .filter_map(|t| {
                    let t = t.trim();
                    match t.strip_prefix("0x") {
                        Some(h) => usize::from_str_radix(h, 16).ok(),
                        None => t.parse().ok(),
                    }
                })
                .take(1000)
                .collect();
            if rvas.is_empty() {
                return Err(OpError::new(400, "rva: comma-separated list"));
            }
            crate::game_ui::mouse_slots(rvas).map_err(|e| OpError::new(503, e))
        }
        "catalog/agendas" => {
            let scenario_id = param_i64(params, "scenario_id").map(|v| v as i32);
            match crate::telemetry::agendas_json(scenario_id) {
                Value::Null => Err(OpError::new(
                    404,
                    "agendas not captured yet: open Final Confirmation > Independent for this scenario once",
                )),
                v => Ok(v),
            }
        }
        "catalog/skills" => {
            if !screen::skills_loaded() {
                on_main(|| unsafe { screen::load_skills() })?;
            }
            let q = param_str(params, "q").unwrap_or("");
            let limit = param_i64(params, "limit")
                .map(|l| (l.max(1) as usize).min(SKILL_LIMIT_MAX))
                .unwrap_or(SKILL_LIMIT_DEFAULT);
            Ok(json!({ "q": q, "items": screen::search_skills(q, limit) }))
        }
        _ => Err(OpError::new(405, "method not allowed")),
    }
}

fn args<T: DeserializeOwned>(body: &Value) -> Result<T, OpError> {
    serde_json::from_value(body.clone())
        .map_err(|e| OpError::new(400, format!("invalid body: {e}")))
}

fn refreshed_then<C, E1, E2: ToString, E3: ToString>(
    force: bool,
    check: impl Fn() -> Result<C, E1>,
    refresh: impl Fn() -> Result<(), E2>,
    action: impl FnOnce() -> Result<(), E3>,
    ok: Value,
) -> OpResult {
    if force || check().is_err() {
        refresh().map_err(|e| OpError::new(400, e.to_string()))?;
        if !wait_for_loaded(|| check().is_ok()) {
            return Err(OpError::new(400, "data refresh timed out"));
        }
    }
    action().map_err(|e| OpError::new(400, e))?;
    Ok(ok)
}

fn queued<E: ToString>(result: Result<(), E>) -> OpResult {
    result
        .map(|()| json!({ "status": "queued" }))
        .map_err(|e| OpError::new(400, e))
}

/// Runs an operation that changes something in the game. Most need data of the open screen, which is
/// refreshed first when it is missing or `force` is set.
pub(crate) fn setup(op: &str, body: &Value, force: bool) -> OpResult {
    use crate::ops::models::*;
    title_guard(title_setup_allowed(op, body))?;
    let support = (
        screen::support_formation_snapshot,
        screen::request_support_formation_refresh_silent,
    );
    let fin = (
        screen::final_confirmation_snapshot,
        screen::request_final_confirmation_refresh_silent,
    );
    match op {
        "screen/force-homehub" => queued(screen::request_force_home_hub()),
        "screen/goto-career-start" => queued(screen::goto_career_start()),
        "screen/test-home-career-click" => queued(screen::request_home_career_button_click()),
        "career/select-trainee" => {
            let p: SelectTraineeRequest = args(body)?;
            refreshed_then(
                force,
                || screen::active_trainees().map(|_| ()),
                screen::request_trainee_refresh,
                || screen::request_trainee_select(p.card_id),
                json!({ "status": "queued", "card_id": p.card_id }),
            )
        }
        "scenarios/switch" => {
            let p: SwitchScenarioRequest = args(body)?;
            refreshed_then(
                force,
                || screen::active_scenarios().map(|_| ()),
                screen::request_scenario_refresh,
                || screen::request_scenario_switch(p.id),
                json!({ "status": "queued", "id": p.id }),
            )
        }
        "veterans/select" => {
            let p: SelectVeteranRequest = args(body)?;
            let source = match p.source.as_str() {
                "trainer" => screen::VeteranSource::Trainer,
                "friend" => screen::VeteranSource::Friend,
                _ => return Err(OpError::new(400, "source must be 'trainer' or 'friend'")),
            };
            if p.slot >= 2 {
                return Err(OpError::new(400, "slot must be 0 or 1"));
            }
            let key = screen::VeteranChoiceKey {
                trained_chara_id: p.trained_chara_id,
                viewer_id: p.viewer_id,
                is_event_rental: false,
            };
            refreshed_then(
                force,
                || screen::active_veteran_lists().map(|_| ()),
                screen::request_veteran_refresh,
                || screen::request_veteran_select(source, key, p.slot),
                json!({ "status": "queued" }),
            )
        }
        "support/deck/switch" => {
            let p: SwitchDeckRequest = args(body)?;
            refreshed_then(
                force,
                || (support.0)().map(|_| ()),
                support.1,
                || screen::request_support_deck_switch(p.deck_id),
                json!({ "status": "queued", "deck_id": p.deck_id }),
            )
        }
        "support/card/select" => {
            let p: SelectCardRequest = args(body)?;
            if p.slot >= 5 {
                return Err(OpError::new(400, "slot must be 0-4"));
            }
            refreshed_then(
                force,
                || (support.0)().map(|_| ()),
                support.1,
                || screen::request_support_card_select(p.slot, p.card_id),
                json!({ "status": "queued", "slot": p.slot, "card_id": p.card_id }),
            )
        }
        "support/deck/cards" => {
            let p: SelectDeckCardsRequest = args(body)?;
            let ok = json!({ "status": "queued", "card_ids": p.card_ids });
            refreshed_then(
                force,
                || (support.0)().map(|_| ()),
                support.1,
                || screen::request_support_deck_cards_select(p.card_ids),
                ok,
            )
        }
        "support/friend/select" => {
            let p: SelectFriendRequest = args(body)?;
            refreshed_then(
                force,
                || (support.0)().map(|_| ()),
                support.1,
                || {
                    screen::request_friend_select_matching(&screen::FriendWant {
                        viewer_id: p.viewer_id,
                        card_id: p.card_id,
                        limit_break: p.limit_break,
                        level: p.level,
                    })
                },
                json!({ "status": "queued" }),
            )
        }
        "support/friend/refresh" => queued(screen::request_friend_card_refresh()),
        "support/refresh" => queued(screen::request_support_formation_refresh()),
        "support/refresh-silent" => queued(screen::request_support_formation_refresh_silent()),
        "final/strategy" => {
            let p: FinalStrategyRequest = args(body)?;
            refreshed_then(
                force,
                || (fin.0)().map(|_| ()),
                fin.1,
                || screen::request_final_strategy_change(p.style),
                json!({ "status": "queued", "style": p.style }),
            )
        }
        "ui/click-field" => {
            let text = |k: &str| body.get(k).and_then(Value::as_str);
            let owner =
                text("owner").ok_or_else(|| OpError::new(400, "owner (string) is required"))?;
            let field =
                text("field").ok_or_else(|| OpError::new(400, "field (string) is required"))?;
            let kind = match body.get("kind") {
                None | Some(Value::Null) => None,
                Some(Value::String(k)) => Some(k.as_str()),
                Some(_) => return Err(OpError::new(400, "kind must be \"click\" or \"toggle\"")),
            };

            let select = crate::game_ui::parse_field_select(body.get("where"))
                .map_err(|e| OpError::new(400, e))?;
            crate::game_ui::controller_click_field(owner, field, kind, select)
                .map_err(|e| OpError::new(409, e))
        }
        "ui/click-dialog" => {
            let id = body
                .get("id")
                .and_then(Value::as_u64)
                .ok_or_else(|| OpError::new(400, "id (dialog id) is required"))?;
            let button = body
                .get("button")
                .and_then(Value::as_str)
                .ok_or_else(|| OpError::new(400, "button (left|center|right) is required"))?;
            crate::game_ui::controller_click_dialog(id, button).map_err(|e| OpError::new(409, e))
        }
        "account/recover-tp" => {
            let (source, max_cost) = recover_tp_args(body)?;
            crate::game_ui::recover_tp_confirm(source, max_cost).map_err(|e| OpError::new(409, e))
        }
        "final/focus" => {
            let p: FinalFocusRequest = args(body)?;
            refreshed_then(
                force,
                || (fin.0)().map(|_| ()),
                fin.1,
                || screen::request_final_focus_change(p.focus),
                json!({ "status": "queued", "focus": p.focus }),
            )
        }
        "final/agenda/load" => {
            let p: FinalAgendaLoadRequest = args(body)?;
            refreshed_then(
                force,
                || (fin.0)().map(|_| ()),
                fin.1,
                || screen::request_final_agenda_load(p.deck_num),
                json!({ "status": "queued", "deck_num": p.deck_num }),
            )
        }
        "final/agenda/set" => {
            let p: FinalAgendaSetRequest = args(body)?;
            let races: Vec<(i32, i32)> = p.races.iter().map(|r| (r.year, r.program_id)).collect();
            let count = races.len();
            refreshed_then(
                force,
                || (fin.0)().map(|_| ()),
                fin.1,
                move || screen::request_final_agenda_races(races),
                json!({ "status": "queued", "race_count": count }),
            )
        }
        "final/skill/add" => {
            let p: FinalSkillAddRequest = args(body)?;
            crate::telemetry::debug_log(&format!(
                "[setup][final][skill] add requested: skill_id={}",
                p.skill_id
            ));
            refreshed_then(
                force,
                || (fin.0)().map(|_| ()),
                fin.1,
                || screen::request_final_skill_add(p.skill_id),
                json!({ "status": "queued", "skill_id": p.skill_id }),
            )
        }
        "final/skill/picker" => refreshed_then(
            force,
            || (fin.0)().map(|_| ()),
            fin.1,
            screen::request_final_skill_picker,
            json!({ "status": "queued" }),
        ),
        "daily/relogin" => on_main(|| unsafe { screen::day_change_relogin() })
            .map_err(|e| OpError::new(409, e.message)),
        "daily/mission-index" => {
            crate::telemetry::daily_mission_index().map_err(|e| OpError::new(409, e))
        }
        "daily/race-index" => {
            crate::telemetry::daily_race_index().map_err(|e| OpError::new(409, e))
        }
        "daily/race-skip" => {
            let p = crate::telemetry::DailyRaceSkip::from_json(body)
                .map_err(|e| OpError::new(400, e))?;
            crate::telemetry::daily_race_skip(p).map_err(|e| OpError::new(409, e))
        }
        "daily/legend-race-index" => {
            crate::telemetry::daily_legend_index().map_err(|e| OpError::new(409, e))
        }
        "daily/legend-race" => {
            let p = crate::telemetry::DailyLegendRace::from_json(body)
                .map_err(|e| OpError::new(400, e))?;
            crate::telemetry::daily_legend_race(p).map_err(|e| OpError::new(409, e))
        }
        "daily/team-trial" => {
            let strength = body
                .get("strength")
                .and_then(Value::as_i64)
                .ok_or_else(|| OpError::new(400, "strength (1, 2 or 3) is required"))?;
            crate::telemetry::daily_team_trial(strength).map_err(|e| OpError::new(409, e))
        }
        "trainees/refresh" => queued(screen::request_trainee_refresh()),
        "scenarios/refresh" => queued(screen::request_scenario_refresh()),
        "veterans/refresh" => queued(screen::request_veteran_refresh()),
        _ => Err(OpError::new(404, "not found")),
    }
}
