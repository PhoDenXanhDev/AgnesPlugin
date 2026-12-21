//! Support card formation: decks, cards and friend cards.

use std::{
    collections::HashMap,
    ffi::{c_char, c_void, CString},
    sync::{
        atomic::{AtomicI32, Ordering},
        Mutex, OnceLock,
    },
};

use serde_json::{json, Map, Value};

use super::*;
use crate::telemetry::{read_i32, read_ptr};

const SUPPORT_FORMATION_STEP: i32 = 3;
const MAX_SUPPORT_DECKS: i32 = 10;
const SUPPORT_CARD_SLOTS: usize = 5;
const MAX_LIST_LENGTH: i32 = 4096;
const SUPPORT_DECK_PAGE_INDEX_OFFSET: usize = 0x54;
const SUPPORT_DECK_CURRENT_ID_OFFSET: usize = 0x58;

static QUERY_STATE: AtomicI32 = AtomicI32::new(0);
static QUERY_ERROR: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static SNAPSHOT: OnceLock<Mutex<Option<SupportFormationSnapshot>>> = OnceLock::new();
static PENDING_ACTIONS: OnceLock<Mutex<Vec<PendingAction>>> = OnceLock::new();
static ACTION_STATE: AtomicI32 = AtomicI32::new(0);
static ACTION_ERROR: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static FRIEND_REFRESH_PENDING: AtomicI32 = AtomicI32::new(0);

type SingletonFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type GetEntryFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type GetDataFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type GetIdFn = unsafe extern "C" fn(*mut c_void) -> i32;
type GetDeckFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
type GetCardFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
type GetStringFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type GetStringApiFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GetStepUiFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
type StringLengthFn = unsafe extern "C" fn(*mut c_void) -> i32;
type StringCharsFn = unsafe extern "C" fn(*mut c_void) -> *const u16;
type GetCurrentDeckIdFn = unsafe extern "C" fn(*mut c_void) -> i32;
type CreateDeckItemDataFn =
    unsafe extern "C" fn(*mut c_void, i32, bool, *mut c_void) -> *mut c_void;
type SelectDeckFn = unsafe extern "C" fn(*mut c_void, i32, *mut c_void);
type ScrollImmediatelyFn = unsafe extern "C" fn(*mut c_void, i32);
type ObjectNewFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type ObjectInitFn = unsafe extern "C" fn(*mut c_void);
type ArrayNewFn = unsafe extern "C" fn(*mut c_void, usize) -> *mut c_void;
type GcWriteBarrierSetFieldFn = unsafe extern "C" fn(*mut c_void, *mut *mut c_void, *mut c_void);
type GetArrayLengthFn = unsafe extern "C" fn(*mut c_void) -> u32;
type ObjectGetClassFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type ClassGetElementClassFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type ClassValueSizeFn = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
type ReloadSupportCardsFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
type UpdateSelectedDeckFn = unsafe extern "C" fn(*mut c_void, i32);
type UpdateDataFn = unsafe extern "C" fn(*mut c_void);
type SelectSupportCardFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
type SelectFriendCardFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
type UpdateCharaIdsFn = unsafe extern "C" fn(*mut c_void);
type GetMainThreadFn = unsafe extern "C" fn() -> *mut c_void;
type ScheduleOnThreadFn = unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn());
type ResolveSymbolFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;

#[derive(Clone)]
pub(crate) struct SupportCardChoice {
    pub id: i32,
    pub chara_id: i32,
    pub name: String,
    pub title_name: String,
    pub support_name: String,
    pub level: i32,
    pub max_level: i32,
    pub limit_break_count: i32,
    pub label: String,
    data: Value,
}

#[derive(Clone)]
pub(crate) struct SupportDeckChoice {
    pub id: i32,
    pub name: String,
    pub slots: Vec<i32>,
}

#[derive(Clone)]
pub(crate) struct FriendCardChoice {
    pub viewer_id: i64,
    pub support_card_id: i32,
    pub chara_id: i32,
    pub user_name: String,
    pub name: String,
    pub level: i32,
    pub limit_break_count: i32,
    pub label: String,
}

#[derive(Clone, Default)]
pub(crate) struct SupportFormationSnapshot {
    pub cards: Vec<SupportCardChoice>,
    pub decks: Vec<SupportDeckChoice>,
    pub friend_cards: Vec<FriendCardChoice>,
    pub selected_friend: Option<FriendCardChoice>,
    pub selected_deck_id: i32,
    pub training_chara_id: i32,
}

#[derive(Clone, Copy)]
enum PendingAction {
    SwitchDeck(i32),
    SelectCard { slot: usize, card_id: i32 },
    SelectDeckCards([i32; SUPPORT_CARD_SLOTS]),
    SelectFriend { viewer_id: i64, card_id: i32 },
    RefreshFriends,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FriendWant {
    pub viewer_id: Option<i64>,
    pub card_id: i32,
    pub limit_break: Option<i32>,
    pub level: Option<i32>,
}

struct RuntimeContext {
    controller: *mut c_void,
    controller_class: *mut c_void,
    entry: *mut c_void,
    training_chara_id: i32,
    get_api: GetApiFn,
    image: *const c_void,
    namespace: CString,
}

pub(crate) fn is_active() -> bool {
    unsafe {
        trainees::current_career_controller()
            .and_then(|(controller, class)| {
                let get_step: GetIdFn = get_method(class, "get_CurrentStep", 0)
                    .ok_or("Career Start step getter unavailable")?;
                if get_step(controller) == SUPPORT_FORMATION_STEP {
                    Ok(())
                } else {
                    Err("Career Start is not on Support Formation")
                }
            })
            .is_ok()
    }
}

pub(crate) fn snapshot() -> Result<SupportFormationSnapshot, String> {
    match QUERY_STATE.load(Ordering::Acquire) {
        1 => Err("Loading support cards and decks on the game thread".to_owned()),
        2 => SNAPSHOT
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| "support formation cache lock failed".to_owned())?
            .clone()
            .ok_or_else(|| "support formation data has not been loaded".to_owned()),
        -1 => Err(QUERY_ERROR
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| "support formation query error lock failed".to_owned())?
            .clone()
            .unwrap_or_else(|| "support formation query failed; refresh to retry".to_owned())),
        _ => Err("support formation data has not been loaded".to_owned()),
    }
}

pub(crate) fn request_refresh() -> Result<(), String> {
    ensure_ui_and_step()?;
    if QUERY_STATE.load(Ordering::Acquire) == 1 {
        return Ok(());
    }
    QUERY_STATE.store(1, Ordering::Release);
    if let Ok(mut error) = QUERY_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *error = None;
    }
    if let Err(error) = unsafe { schedule_on_main_thread(run_query_on_main_thread) } {
        set_query_error(error.clone());
        return Err(error);
    }
    Ok(())
}

pub(crate) fn request_refresh_silent() -> Result<(), String> {
    if !is_active() {
        return Err("open Career Start Support Formation before using these controls".to_owned());
    }
    if QUERY_STATE.load(Ordering::Acquire) == 1 {
        return Ok(());
    }
    QUERY_STATE.store(1, Ordering::Release);
    if let Ok(mut error) = QUERY_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *error = None;
    }
    if let Err(error) = unsafe { schedule_on_main_thread(run_query_on_main_thread) } {
        set_query_error(error.clone());
        return Err(error);
    }
    Ok(())
}

pub(crate) fn request_deck_switch(deck_id: i32) -> Result<(), String> {
    ensure_ui_and_step()?;
    let data = snapshot()?;
    if !data.decks.iter().any(|deck| deck.id == deck_id) {
        return Err("selected deck is not available in the current deck list".to_owned());
    }
    queue_action(PendingAction::SwitchDeck(deck_id))
}

pub(crate) fn request_card_select(slot: usize, card_id: i32) -> Result<(), String> {
    ensure_ui_and_step()?;
    if slot >= SUPPORT_CARD_SLOTS {
        return Err("support card slot must be between 1 and 5".to_owned());
    }
    let data = snapshot()?;
    let candidate = data
        .cards
        .iter()
        .find(|card| card.id == card_id)
        .ok_or_else(|| "selected support card is not in the owned card list".to_owned())?;
    validate_card_choice(&data, candidate, slot)?;
    queue_action(PendingAction::SelectCard { slot, card_id })
}

pub(crate) fn request_deck_cards_select(card_ids: [i32; SUPPORT_CARD_SLOTS]) -> Result<(), String> {
    ensure_ui_and_step()?;
    let data = snapshot()?;
    validate_deck_card_choices(&data, &card_ids)?;
    queue_action(PendingAction::SelectDeckCards(card_ids))
}

fn pick_friend<'a>(cards: &'a [FriendCardChoice], want: &FriendWant) -> Option<&'a FriendCardChoice> {
    cards.iter().find(|card| {
        card.support_card_id == want.card_id
            && want.viewer_id.map_or(true, |v| card.viewer_id == v)
            && want.limit_break.map_or(true, |lb| card.limit_break_count == lb)
            && want.level.map_or(true, |lv| card.level == lv)
    })
}

pub(crate) fn request_friend_select_matching(want: &FriendWant) -> Result<(), String> {
    ensure_ui_and_step()?;
    let data = snapshot()?;
    let card = pick_friend(&data.friend_cards, want)
        .ok_or_else(|| "selected Friend support card is not in the current list".to_owned())?;
    queue_action(PendingAction::SelectFriend {
        viewer_id: card.viewer_id,
        card_id: card.support_card_id,
    })
}

pub(crate) fn request_friend_refresh() -> Result<(), String> {
    ensure_ui_and_step()?;
    queue_action(PendingAction::RefreshFriends)
}

pub(crate) fn action_status() -> (i32, Option<String>) {
    let error = ACTION_ERROR
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|error| error.clone());
    (ACTION_STATE.load(Ordering::Acquire), error)
}

fn ensure_ui_and_step() -> Result<(), String> {
    if !is_active() {
        return Err("open Career Start Support Formation before using these controls".to_owned());
    }
    Ok(())
}

fn queue_action(action: PendingAction) -> Result<(), String> {
    let get_api = *GET_API
        .get()
        .ok_or_else(|| "Hachimi API is not initialized".to_owned())?;
    let get_main_thread: GetMainThreadFn = unsafe {
        load_api(get_api, "il2cpp_get_main_thread")
            .ok_or_else(|| "main thread API unavailable".to_owned())?
    };
    let schedule: ScheduleOnThreadFn = unsafe {
        load_api(get_api, "il2cpp_schedule_on_thread")
            .ok_or_else(|| "thread scheduler unavailable".to_owned())?
    };
    let thread = unsafe { get_main_thread() };
    if thread.is_null() {
        return Err("game main thread unavailable".to_owned());
    }
    PENDING_ACTIONS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .map_err(|_| "support formation action queue lock failed".to_owned())?
        .push(action);
    ACTION_STATE.store(1, Ordering::Release);
    if let Ok(mut error) = ACTION_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *error = None;
    }
    crate::telemetry::debug_log("[screen][support] action queued on game main thread");
    unsafe { schedule(thread, run_pending_actions) };
    Ok(())
}

unsafe fn schedule_on_main_thread(callback: unsafe extern "C" fn()) -> Result<(), String> {
    let get_api = *GET_API
        .get()
        .ok_or_else(|| "Hachimi API is not initialized".to_owned())?;
    let get_main_thread: GetMainThreadFn = load_api(get_api, "il2cpp_get_main_thread")
        .ok_or_else(|| "main thread API unavailable".to_owned())?;
    let schedule: ScheduleOnThreadFn = load_api(get_api, "il2cpp_schedule_on_thread")
        .ok_or_else(|| "thread scheduler unavailable".to_owned())?;
    let thread = get_main_thread();
    if thread.is_null() {
        return Err("game main thread unavailable".to_owned());
    }
    schedule(thread, callback);
    Ok(())
}

unsafe extern "C" fn run_query_on_main_thread() {
    crate::telemetry::debug_log("[screen][support] query callback entered on game main thread");
    match query_live_snapshot() {
        Ok(snapshot) => {
            if let Ok(mut cache) = SNAPSHOT.get_or_init(|| Mutex::new(None)).lock() {
                *cache = Some(snapshot);
                QUERY_STATE.store(2, Ordering::Release);
            } else {
                set_query_error("support formation cache lock failed".to_owned());
            }
        }
        Err(error) => set_query_error(error),
    }
}

/// Reads the open support formation screen: decks, selected cards and friend cards.
unsafe fn query_live_snapshot() -> Result<SupportFormationSnapshot, String> {
    crate::telemetry::debug_log("[screen][support] snapshot: resolving current context");
    let context = current_context()?;
    crate::telemetry::debug_log("[screen][support] snapshot: current context resolved");
    let get_api = *GET_API
        .get()
        .ok_or_else(|| "Hachimi API is not initialized".to_owned())?;
    let image = trainees::get_game_image(get_api).map_err(str::to_owned)?;
    let namespace = CString::new("Gallop").unwrap();

    let work_data_class = get_class(get_api, image, &namespace, "WorkDataManager")?;
    let support_data_class = get_class(get_api, image, &namespace, "WorkSupportCardData")?;
    let support_deck_class = get_class(get_api, image, &namespace, "WorkSupportDeckData")?;
    let card_class = get_class(
        get_api,
        image,
        &namespace,
        "WorkSupportCardData/SupportCardData",
    )?;
    let deck_class = get_class(
        get_api,
        image,
        &namespace,
        "WorkSupportDeckData/SupportDeckData",
    )?;
    let friend_class = get_class(
        get_api,
        image,
        &namespace,
        "SingleModeStartViewController/EntryInfo/FriendCardInfo",
    )?;
    crate::telemetry::debug_log("[screen][support] snapshot: required game classes resolved");

    let singleton: SingletonFn = get_api_method(get_api, "il2cpp_get_singleton_like_instance")?;
    let manager = singleton(work_data_class);
    if manager.is_null() {
        return Err("WorkDataManager instance unavailable".to_owned());
    }
    let get_support_data: GetDataFn = get_method(work_data_class, "get_SupportCardData", 0)
        .ok_or_else(|| "WorkDataManager support card getter unavailable".to_owned())?;
    let get_support_decks: GetDataFn = get_method(work_data_class, "get_SupportDeckData", 0)
        .ok_or_else(|| "WorkDataManager support deck getter unavailable".to_owned())?;
    let support_data = get_support_data(manager);
    let support_decks = get_support_decks(manager);
    if support_data.is_null() || support_decks.is_null() {
        return Err("support card or deck data is not initialized".to_owned());
    }
    crate::telemetry::debug_log("[screen][support] snapshot: support data resolved");

    let get_cards: GetDataFn = get_method(support_data_class, "GetSupportCardList", 0)
        .ok_or_else(|| "owned support card list getter unavailable".to_owned())?;
    let cards_list = get_cards(support_data);
    let card_objects = read_list_items(cards_list, MAX_LIST_LENGTH)?;
    let get_card_id: GetIdFn = get_method(card_class, "GetCharaId", 0)
        .ok_or_else(|| "card character getter unavailable".to_owned())?;
    let get_title: GetStringFn = get_method(card_class, "GetTitleName", 0)
        .ok_or_else(|| "support card title getter unavailable".to_owned())?;
    let get_support_name: GetStringFn = get_method(card_class, "GetSupportName", 0)
        .ok_or_else(|| "support card name getter unavailable".to_owned())?;
    let get_chara_name: GetStringFn = get_method(card_class, "GetCharaName", 0)
        .ok_or_else(|| "support character name getter unavailable".to_owned())?;
    let mut support_card_objects = Vec::new();
    let mut choices = Vec::with_capacity(card_objects.len());
    for object in card_objects {
        if object.is_null() {
            continue;
        }
        let id = obscured_i32(object, 0x40)?;
        if id <= 0 {
            continue;
        }
        let chara_id = get_card_id(object);
        let title = managed_string(get_title(object), get_api)?;
        let support_name = managed_string(get_support_name(object), get_api)?;
        let chara_name = managed_string(get_chara_name(object), get_api)?;
        let name = nonempty_or(
            chara_name.clone(),
            support_name.clone(),
            format!("Support Card {id}"),
        );
        let level = obscured_i32(object, 0x54)?;
        let limit_break_count = obscured_i32(object, 0x68)?;
        let max_level = obscured_i32(object, 0x7c)?;
        let exp = obscured_i32(object, 0xb8)?;
        let stock = obscured_i32(object, 0xcc)?;
        support_card_objects.push(object);
        choices.push(SupportCardChoice {
            id,
            chara_id,
            name: name.clone(),
            title_name: title.clone(),
            support_name: support_name.clone(),
            level,
            max_level,
            limit_break_count,
            label: format!("{name} - {title} - Lv {level}/{max_level}, LB {limit_break_count}/4"),
            data: json!({
                "support_card_id": id,
                "chara_id": chara_id,
                "name": name,
                "title_name": title,
                "support_name": support_name,
                "chara_name": chara_name,
                "level": level,
                "max_level": max_level,
                "limit_break_count": limit_break_count,
                "exp": exp,
                "stock": stock
            }),
        });
    }
    crate::telemetry::debug_log(&format!(
        "[screen][support] snapshot: loaded {} owned cards",
        choices.len()
    ));

    let selected_deck_id = obscured_i32(support_decks, 0x20)?;
    if !(1..=MAX_SUPPORT_DECKS).contains(&selected_deck_id) {
        return Err("selected support deck ID is outside the configured deck range".to_owned());
    }

    let get_temp_deck: GetDeckFn = get_method(support_deck_class, "GetTempDeckData", 1)
        .ok_or_else(|| "temporary support deck getter unavailable".to_owned())?;
    let get_saved_deck: GetDeckFn = get_method(support_deck_class, "GetDeckData", 1)
        .ok_or_else(|| "saved support deck getter unavailable".to_owned())?;
    let get_deck_id: GetIdFn = get_method(deck_class, "get_DeckId", 0)
        .ok_or_else(|| "deck ID getter unavailable".to_owned())?;
    let get_deck_name: GetStringFn = get_method(deck_class, "get_DeckName", 0)
        .ok_or_else(|| "deck name getter unavailable".to_owned())?;
    let get_auto_type: GetIdFn = get_method(deck_class, "get_AutoDeckType", 0)
        .ok_or_else(|| "deck type getter unavailable".to_owned())?;
    let get_card_ids = support_card_id_array(get_api, deck_class)?;

    let mut deck_objects = Vec::new();
    let mut deck_choices = Vec::new();
    for deck_id in 1..=MAX_SUPPORT_DECKS {
        let deck = get_temp_deck(support_decks, deck_id);
        let saved_deck = get_saved_deck(support_decks, deck_id);
        let active_deck = if deck.is_null() { saved_deck } else { deck };
        if active_deck.is_null() {
            continue;
        }
        let name = managed_string(get_deck_name(active_deck), get_api)?;
        let slots = get_card_ids(active_deck)?;
        deck_objects.push(active_deck);
        deck_choices.push(SupportDeckChoice {
            id: get_deck_id(active_deck),
            name: if name.trim().is_empty() {
                format!("Deck {deck_id}")
            } else {
                name
            },
            slots,
        });
    }
    if deck_choices.is_empty() {
        return Err("no support card decks are loaded".to_owned());
    }
    crate::telemetry::debug_log(&format!(
        "[screen][support] snapshot: loaded {} decks",
        deck_choices.len()
    ));

    let friend_list = read_ptr(context.entry, 0x90);
    let friend_objects = if friend_list.is_null() {
        Vec::new()
    } else {
        read_list_items(friend_list, MAX_LIST_LENGTH)?
    };
    let friend_objects = friend_objects
        .into_iter()
        .filter(|object| !object.is_null() && read_i32(*object, 0x20) > 0)
        .collect::<Vec<_>>();
    let friend_choices = read_friend_choices(&friend_objects, friend_class, get_api)?;
    crate::telemetry::debug_log(&format!(
        "[screen][support] snapshot: loaded {} friend card options",
        friend_choices.len()
    ));
    let selected_friend_ptr = read_ptr(context.entry, 0x98);
    let selected_friend = friend_choices
        .iter()
        .find(|friend| {
            friend_objects.iter().any(|object| {
                !object.is_null()
                    && read_i64(*object, 0x10) == friend.viewer_id
                    && read_i32(*object, 0x20) == friend.support_card_id
                    && *object == selected_friend_ptr
            })
        })
        .cloned();

    let mut object_list = support_card_objects.clone();
    object_list.extend(deck_objects.iter().copied());
    object_list.extend(
        friend_objects
            .iter()
            .copied()
            .filter(|item| !item.is_null()),
    );
    crate::telemetry::debug_log(&format!(
        "[screen][support] snapshot: serializing {} game objects",
        object_list.len()
    ));
    let serialized = crate::telemetry::serialize_game_objects(&object_list)
        .map_err(|error| format!("support card serialization failed: {error}"))?;
    crate::telemetry::debug_log("[screen][support] snapshot: object serialization completed");

    let card_count = choices.len();
    let deck_start = card_count;
    let friend_start = deck_start + deck_objects.len();
    for (index, card) in choices.iter_mut().enumerate() {
        if let Some(serialized_card) = serialized.get(index) {
            card.data = enrich_card_value(
                serialized_card.clone(),
                card,
                obscured_i32(support_card_objects[index], 0xb8)?,
                obscured_i32(support_card_objects[index], 0xcc)?,
            );
        }
    }
    let cards_by_id: HashMap<i32, Value> = choices
        .iter()
        .map(|card| (card.id, card.data.clone()))
        .collect();

    let get_saved_card_ids = support_card_id_array(get_api, deck_class)?;
    let mut decks_json = Vec::with_capacity(deck_choices.len());
    for (index, deck_choice) in deck_choices.iter().enumerate() {
        let deck_data = serialized
            .get(deck_start + index)
            .cloned()
            .unwrap_or(Value::Null);
        let saved_deck = get_saved_deck(support_decks, deck_choice.id);
        let saved_slots = if saved_deck.is_null() {
            deck_choice.slots.clone()
        } else {
            get_saved_card_ids(saved_deck)?
        };
        let card_values = deck_choice
            .slots
            .iter()
            .map(|id| {
                if *id == 0 {
                    Value::Null
                } else {
                    cards_by_id
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| json!({ "support_card_id": id, "unavailable": true }))
                }
            })
            .collect::<Vec<_>>();
        let saved_card_values = saved_slots
            .iter()
            .map(|id| {
                if *id == 0 {
                    Value::Null
                } else {
                    cards_by_id
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| json!({ "support_card_id": id, "unavailable": true }))
                }
            })
            .collect::<Vec<_>>();
        let mut deck_value = object_map(deck_data);
        deck_value.insert("deck_id".to_owned(), json!(deck_choice.id));
        deck_value.insert("deck_name".to_owned(), json!(deck_choice.name));
        deck_value.insert(
            "auto_deck_type".to_owned(),
            json!(get_auto_type(deck_objects[index])),
        );
        deck_value.insert("support_card_ids".to_owned(), json!(deck_choice.slots));
        deck_value.insert("support_cards".to_owned(), json!(card_values));
        deck_value.insert("saved_support_card_ids".to_owned(), json!(saved_slots));
        deck_value.insert("saved_support_cards".to_owned(), json!(saved_card_values));
        decks_json.push(Value::Object(deck_value));
    }

    let friend_values = friend_choices
        .iter()
        .enumerate()
        .map(|(index, friend)| {
            let raw = serialized
                .get(friend_start + index)
                .cloned()
                .unwrap_or(Value::Null);
            enrich_friend_value(raw, friend)
        })
        .collect::<Vec<_>>();
    let selected_friend_value = selected_friend.as_ref().and_then(|selected| {
        friend_choices
            .iter()
            .position(|friend| {
                friend.viewer_id == selected.viewer_id
                    && friend.support_card_id == selected.support_card_id
            })
            .and_then(|index| friend_values.get(index).cloned())
    });

    let support_cards_json = json!({
        "support_cards": choices.iter().map(|card| card.data.clone()).collect::<Vec<_>>(),
        "count": choices.len()
    });
    let decks_json = json!({
        "selected_deck_id": selected_deck_id,
        "decks": decks_json,
        "friend_card_options": friend_values,
        "selected_friend_card": selected_friend_value
    });
    let cards_path = crate::telemetry::output_path("support_cards.json");
    let decks_path = crate::telemetry::output_path("decks.json");
    if !crate::telemetry::write_json_file(&cards_path, support_cards_json, "support_cards")
        || !crate::telemetry::write_json_file(&decks_path, decks_json, "decks")
    {
        return Err("failed to write support card exports; see AgnesPlugin.log".to_owned());
    }

    Ok(SupportFormationSnapshot {
        cards: choices,
        decks: deck_choices,
        friend_cards: friend_choices,
        selected_friend,
        selected_deck_id,
        training_chara_id: context.training_chara_id,
    })
}

pub(crate) unsafe fn query_for_final_confirmation() -> Result<SupportFormationSnapshot, String> {
    query_live_snapshot()
}

unsafe fn read_friend_choices(
    objects: &[*mut c_void],
    friend_class: *mut c_void,
    get_api: GetApiFn,
) -> Result<Vec<FriendCardChoice>, String> {
    let get_chara_id: GetIdFn = get_method(friend_class, "get_CharaId", 0)
        .ok_or_else(|| "Friend support character getter unavailable".to_owned())?;
    let get_master: GetDataFn = get_method(friend_class, "get_MasterSupportCardData", 0)
        .ok_or_else(|| "Friend support master data getter unavailable".to_owned())?;
    let get_title_class = get_class(
        get_api,
        trainees::get_game_image(get_api).map_err(str::to_owned)?,
        &CString::new("Gallop").unwrap(),
        "MasterSupportCardData/SupportCardData",
    )?;
    let get_title: GetStringFn = get_method(get_title_class, "get_Titlename", 0)
        .ok_or_else(|| "Friend support card title getter unavailable".to_owned())?;
    let mut choices = Vec::new();
    for object in objects.iter().copied().filter(|object| !object.is_null()) {
        let viewer_id = read_i64(object, 0x10);
        let support_card_id = read_i32(object, 0x20);
        if support_card_id <= 0 {
            continue;
        }
        let managed_user_name = read_ptr(object, 0x18);
        let user_name = managed_string(managed_user_name, get_api)?;
        let master = get_master(object);
        let title = if master.is_null() {
            String::new()
        } else {
            managed_string(get_title(master), get_api)?
        };
        let name = if title.trim().is_empty() {
            format!("Support Card {support_card_id}")
        } else {
            title
        };
        let level = read_i32(object, 0x24);
        let limit_break_count = read_i32(object, 0x28);
        let chara_id = get_chara_id(object);
        choices.push(FriendCardChoice {
            viewer_id,
            support_card_id,
            chara_id,
            user_name: if user_name.trim().is_empty() {
                "Friend".to_owned()
            } else {
                user_name
            },
            label: format!("{name} - Lv {level}, LB {limit_break_count}/4"),
            name,
            level,
            limit_break_count,
        });
    }
    Ok(choices)
}

unsafe fn current_context() -> Result<RuntimeContext, String> {
    let (controller, controller_class) =
        trainees::current_career_controller().map_err(str::to_owned)?;
    let get_step: GetIdFn = get_method(controller_class, "get_CurrentStep", 0)
        .ok_or_else(|| "Career Start step getter unavailable".to_owned())?;
    if get_step(controller) != SUPPORT_FORMATION_STEP {
        return Err("open Career Start Support Formation before using these controls".to_owned());
    }
    let get_entry: GetEntryFn = get_method(controller_class, "get_Entry", 0)
        .ok_or_else(|| "Career Start Entry getter unavailable".to_owned())?;
    let entry = get_entry(controller);
    if entry.is_null() {
        return Err("Career Start entry data is unavailable".to_owned());
    }
    let get_api = *GET_API
        .get()
        .ok_or_else(|| "Hachimi API is not initialized".to_owned())?;
    let image = trainees::get_game_image(get_api).map_err(str::to_owned)?;
    let namespace = CString::new("Gallop").unwrap();
    let entry_class = get_class(
        get_api,
        image,
        &namespace,
        "SingleModeStartViewController/EntryInfo",
    )?;
    let get_training_chara_id: GetIdFn = get_method(entry_class, "GetCharaId", 0)
        .ok_or_else(|| "Career trainee character getter unavailable".to_owned())?;
    Ok(RuntimeContext {
        controller,
        controller_class,
        entry,
        training_chara_id: get_training_chara_id(entry),
        get_api,
        image,
        namespace,
    })
}

unsafe fn query_live_snapshot_from_context(
    _context: &RuntimeContext,
) -> Result<SupportFormationSnapshot, String> {
    query_live_snapshot()
}

unsafe extern "C" fn run_pending_actions() {
    loop {
        let action = match PENDING_ACTIONS
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
        {
            Ok(mut pending) => {
                if pending.is_empty() {
                    None
                } else {
                    Some(pending.remove(0))
                }
            }
            Err(_) => {
                set_action_error("support formation action queue lock failed".to_owned());
                return;
            }
        };
        let Some(action) = action else {
            return;
        };
        if !is_active() {
            set_action_error(
                "support formation action cancelled because Career Start Support Formation is not active"
                    .to_owned(),
            );
            continue;
        }
        let result = match action {
            PendingAction::SwitchDeck(deck_id) => select_deck_live(deck_id),
            PendingAction::SelectCard { slot, card_id } => select_card_live(slot, card_id),
            PendingAction::SelectDeckCards(card_ids) => select_deck_cards_live(card_ids),
            PendingAction::SelectFriend { viewer_id, card_id } => {
                select_friend_live(viewer_id, card_id)
            }
            PendingAction::RefreshFriends => refresh_friends_live(),
        };
        match result {
            Ok(()) => {
                ACTION_STATE.store(2, Ordering::Release);
                crate::telemetry::debug_log("[screen][support] game action completed");
            }
            Err(error) => set_action_error(error),
        }
    }
}

unsafe fn select_deck_live(deck_id: i32) -> Result<(), String> {
    let context = current_context()?;
    let work_data_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "WorkDataManager",
    )?;
    let work_deck_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "WorkSupportDeckData",
    )?;
    let manager = get_work_manager(context.get_api, work_data_class)?;
    let get_decks: GetDataFn = get_method(work_data_class, "get_SupportDeckData", 0)
        .ok_or_else(|| "support deck data getter unavailable".to_owned())?;
    let decks = get_decks(manager);
    let update_selected: UpdateSelectedDeckFn =
        get_method(work_deck_class, "UpdateSelectedDeckId", 1)
            .ok_or_else(|| "support deck switch handler unavailable".to_owned())?;

    let (step_ui, step_class) = current_equip_step(&context)?;
    let get_support_deck: GetDataFn = get_method(step_class, "get_SupportCardDeck", 0)
        .ok_or_else(|| "Career support deck UI getter unavailable".to_owned())?;
    let parts = get_support_deck(step_ui);
    if parts.is_null() {
        return Err("Career support deck UI is unavailable".to_owned());
    }
    let parts_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "PartsSupportCardDeck",
    )?;
    let get_current_deck_id: GetCurrentDeckIdFn = get_method(parts_class, "GetCurrentDeckId", 0)
        .ok_or_else(|| "current UI deck ID getter unavailable".to_owned())?;
    let create_item_data: CreateDeckItemDataFn =
        get_method(parts_class, "CreateListItemData", 3)
            .ok_or_else(|| "support deck UI item data builder unavailable".to_owned())?;
    let on_select: SelectDeckFn = get_method(parts_class, "OnSelect", 2)
        .ok_or_else(|| "support deck UI selection handler unavailable".to_owned())?;
    let update_scroll: UpdateDataFn = get_method(parts_class, "UpdateScrollDeckList", 0)
        .ok_or_else(|| "support deck carousel update method unavailable".to_owned())?;
    let set_update: UpdateDataFn = get_method(parts_class, "SetUpdateData", 0)
        .ok_or_else(|| "support deck UI update method unavailable".to_owned())?;
    let get_deck_list: GetDataFn = get_method(parts_class, "get_DeckList", 0)
        .ok_or_else(|| "support deck carousel getter unavailable".to_owned())?;
    let deck_list_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "PartsSupportCardDeckList",
    )?;
    let scroll_immediately: ScrollImmediatelyFn =
        get_method(deck_list_class, "ScrollImmediately", 1)
            .ok_or_else(|| "support deck carousel scroll method unavailable".to_owned())?;

    let has_level_up_button = (parts as *const u8).add(0x78).read() != 0;
    let deck_list = get_deck_list(parts);
    if deck_list.is_null() {
        return Err("support deck carousel is unavailable".to_owned());
    }
    let item_data = create_item_data(parts, deck_id, has_level_up_button, std::ptr::null_mut());
    if item_data.is_null() {
        return Err("support deck UI could not create the selected deck item".to_owned());
    }
    update_selected(decks, deck_id);
    crate::telemetry::debug_log(&format!(
        "[screen][support] selecting deck through native UI: previous={}, requested={deck_id}",
        get_current_deck_id(parts)
    ));
    on_select(parts, deck_id - 1, item_data);
    write_i32(parts, SUPPORT_DECK_PAGE_INDEX_OFFSET, deck_id - 1);
    write_i32(parts, SUPPORT_DECK_CURRENT_ID_OFFSET, deck_id);
    scroll_immediately(deck_list, deck_id - 1);
    update_scroll(parts);
    set_update(parts);
    let current_deck_id = get_current_deck_id(parts);
    if current_deck_id != deck_id {
        return Err(format!(
            "support deck UI remained on deck {current_deck_id} after requesting deck {deck_id}"
        ));
    }
    crate::telemetry::debug_log(&format!(
        "[screen][support] deck carousel synchronized: deck_id={current_deck_id}, page_index={}, scrolled_to={}",
        read_i32(parts, SUPPORT_DECK_PAGE_INDEX_OFFSET),
        deck_id - 1
    ));
    crate::telemetry::debug_log(&format!(
        "[screen][support] switched active deck to {deck_id}"
    ));
    update_snapshot_after_action()
}

unsafe fn select_card_live(slot: usize, card_id: i32) -> Result<(), String> {
    let context = current_context()?;
    let fresh = query_live_snapshot_from_context(&context)?;
    let candidate = fresh
        .cards
        .iter()
        .find(|card| card.id == card_id)
        .ok_or_else(|| "support card is no longer owned or available".to_owned())?;
    validate_card_choice(&fresh, candidate, slot).map_err(|error| error.to_owned())?;

    let work_data_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "WorkDataManager",
    )?;
    let work_card_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "WorkSupportCardData",
    )?;
    let work_deck_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "WorkSupportDeckData",
    )?;
    let deck_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "WorkSupportDeckData/SupportDeckData",
    )?;
    let manager = get_work_manager(context.get_api, work_data_class)?;
    let get_card_data: GetDataFn = get_method(work_data_class, "get_SupportCardData", 0)
        .ok_or_else(|| "support card data getter unavailable".to_owned())?;
    let get_deck_data: GetDataFn = get_method(work_data_class, "get_SupportDeckData", 0)
        .ok_or_else(|| "support deck data getter unavailable".to_owned())?;
    let card_data = get_card_data(manager);
    let deck_data = get_deck_data(manager);
    let get_card: GetCardFn = get_method(work_card_class, "GetSupportCardData", 1)
        .ok_or_else(|| "support card lookup method unavailable".to_owned())?;
    let selected_card = get_card(card_data, card_id);
    if selected_card.is_null() {
        return Err("owned support card lookup returned no result".to_owned());
    }
    let selected_deck_id = obscured_i32(deck_data, 0x20)?;
    let get_temp_deck: GetDeckFn = get_method(work_deck_class, "GetTempDeckData", 1)
        .ok_or_else(|| "temporary deck getter unavailable".to_owned())?;
    let deck = get_temp_deck(deck_data, selected_deck_id);
    if deck.is_null() {
        return Err("current temporary support deck is unavailable".to_owned());
    }
    let ids = support_card_id_array(context.get_api, deck_class)?(deck)?;
    if ids.len() != SUPPORT_CARD_SLOTS {
        return Err("current deck does not contain exactly five player slots".to_owned());
    }
    let mut replacement_ids: Vec<i32> = ids;
    replacement_ids[slot] = card_id;
    let deck_name = get_deck_name(deck, deck_class, context.get_api)?;
    select_player_cards_live(&context, deck_name, &replacement_ids)
}

unsafe fn select_deck_cards_live(card_ids: [i32; SUPPORT_CARD_SLOTS]) -> Result<(), String> {
    let context = current_context()?;
    let fresh = query_live_snapshot_from_context(&context)?;
    validate_deck_card_choices(&fresh, &card_ids).map_err(str::to_owned)?;

    let work_data_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "WorkDataManager",
    )?;
    let work_deck_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "WorkSupportDeckData",
    )?;
    let deck_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "WorkSupportDeckData/SupportDeckData",
    )?;
    let manager = get_work_manager(context.get_api, work_data_class)?;
    let get_deck_data: GetDataFn = get_method(work_data_class, "get_SupportDeckData", 0)
        .ok_or_else(|| "support deck data getter unavailable".to_owned())?;
    let deck_data = get_deck_data(manager);
    let selected_deck_id = obscured_i32(deck_data, 0x20)?;
    let get_temp_deck: GetDeckFn = get_method(work_deck_class, "GetTempDeckData", 1)
        .ok_or_else(|| "temporary deck getter unavailable".to_owned())?;
    let deck = get_temp_deck(deck_data, selected_deck_id);
    if deck.is_null() {
        return Err("current temporary support deck is unavailable".to_owned());
    }
    let deck_name = get_deck_name(deck, deck_class, context.get_api)?;
    select_player_cards_live(&context, deck_name, &card_ids)
}

unsafe fn select_player_cards_live(
    context: &RuntimeContext,
    deck_name: String,
    card_ids: &[i32],
) -> Result<(), String> {
    if card_ids.len() != SUPPORT_CARD_SLOTS {
        return Err("exactly five player support cards are required".to_owned());
    }
    let info_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "DialogSupportDeckCardSelect/EquipmentInfo",
    )?;
    let info = create_equipment_info(
        context.get_api,
        info_class,
        context.training_chara_id,
        deck_name,
        card_ids,
    )?;

    let (step_ui, _) = current_equip_step(&context)?;
    let get_support_deck: GetDataFn = get_method(
        step_ui_class(context.get_api, context.image, &context.namespace)?,
        "get_SupportCardDeck",
        0,
    )
    .ok_or_else(|| "Career support deck UI getter unavailable".to_owned())?;
    let parts = get_support_deck(step_ui);
    if parts.is_null() {
        return Err("Career support deck UI is unavailable".to_owned());
    }
    let parts_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "PartsSupportCardDeck",
    )?;
    let get_current_item: GetDataFn = get_method(parts_class, "GetCurrentItem", 0)
        .ok_or_else(|| "current support deck item getter unavailable".to_owned())?;
    let current_item = get_current_item(parts);
    if current_item.is_null() {
        return Err("current support deck item is unavailable".to_owned());
    }
    let item_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "PartsSupportCardDeckListItem",
    )?;
    let on_select: SelectSupportCardFn = get_method(item_class, "OnSelectSupportCard", 1)
        .ok_or_else(|| "game support card selection handler unavailable".to_owned())?;
    crate::telemetry::debug_log(&format!(
        "[screen][support] invoking game card handler for card IDs: {card_ids:?}"
    ));
    on_select(current_item, info);
    let set_update: UpdateDataFn = get_method(item_class, "SetUpdateData", 0)
        .ok_or_else(|| "support card display update method unavailable".to_owned())?;
    set_update(current_item);
    update_snapshot_after_action()
}

unsafe fn select_friend_live(viewer_id: i64, card_id: i32) -> Result<(), String> {
    let context = current_context()?;
    let (step_ui, _) = current_equip_step(&context)?;
    let get_support_deck: GetDataFn = get_method(
        step_ui_class(context.get_api, context.image, &context.namespace)?,
        "get_SupportCardDeck",
        0,
    )
    .ok_or_else(|| "Career support deck UI getter unavailable".to_owned())?;
    let parts = get_support_deck(step_ui);
    if parts.is_null() {
        return Err("Career support deck UI is unavailable".to_owned());
    }
    let parts_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "PartsSupportCardDeck",
    )?;
    let get_current_item: GetDataFn = get_method(parts_class, "GetCurrentItem", 0)
        .ok_or_else(|| "current support deck item getter unavailable".to_owned())?;
    let current_item = get_current_item(parts);
    if current_item.is_null() {
        return Err("current support deck item is unavailable".to_owned());
    }
    let friend_list = read_ptr(context.entry, 0x90);
    let friends = read_list_items(friend_list, MAX_LIST_LENGTH)?;
    let selected = friends
        .into_iter()
        .find(|friend| {
            !friend.is_null()
                && read_i64(*friend, 0x10) == viewer_id
                && read_i32(*friend, 0x20) == card_id
        })
        .ok_or_else(|| "selected Friend card is no longer in the current list".to_owned())?;
    let item_class = get_class(
        context.get_api,
        context.image,
        &context.namespace,
        "PartsSupportCardDeckListItem",
    )?;
    let on_select: SelectFriendCardFn = get_method(item_class, "OnSelectFriendCard", 1)
        .ok_or_else(|| "game Friend card selection handler unavailable".to_owned())?;
    crate::telemetry::debug_log(&format!(
        "[screen][support] invoking Friend selection handler: viewer_id={viewer_id}, card_id={card_id}"
    ));
    on_select(current_item, selected);
    let set_update: UpdateDataFn = get_method(item_class, "SetUpdateData", 0)
        .ok_or_else(|| "support card display update method unavailable".to_owned())?;
    set_update(current_item);
    update_snapshot_after_action()
}

unsafe fn refresh_friends_live() -> Result<(), String> {
    let context = current_context()?;
    let controller_class = context.controller_class;
    let reload: ReloadSupportCardsFn = get_method(controller_class, "ReloadSupportCard", 2)
        .ok_or_else(|| "Career Friend support reload method unavailable".to_owned())?;
    crate::telemetry::debug_log("[screen][support] invoking Career friend support reload");
    reload(context.entry, std::ptr::null_mut());
    FRIEND_REFRESH_PENDING.store(1, Ordering::Release);
    schedule_delayed_friend_refresh(context.get_api)?;
    ACTION_STATE.store(2, Ordering::Release);
    Ok(())
}

unsafe fn schedule_delayed_friend_refresh(get_api: GetApiFn) -> Result<(), String> {
    let get_main_thread: GetMainThreadFn = load_api(get_api, "il2cpp_get_main_thread")
        .ok_or_else(|| "main thread API unavailable".to_owned())?;
    let schedule: ScheduleOnThreadFn = load_api(get_api, "il2cpp_schedule_on_thread")
        .ok_or_else(|| "thread scheduler unavailable".to_owned())?;
    let thread = get_main_thread();
    if thread.is_null() {
        return Err("game main thread unavailable".to_owned());
    }
    let thread = thread as usize;
    std::thread::Builder::new()
        .name("agnes-support-friend-refresh".to_owned())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            unsafe { schedule(thread as *mut c_void, run_friend_refresh_query) };
        })
        .map_err(|error| format!("could not schedule Friend list refresh: {error}"))?;
    Ok(())
}

unsafe extern "C" fn run_friend_refresh_query() {
    if FRIEND_REFRESH_PENDING.swap(0, Ordering::AcqRel) == 0 {
        return;
    }
    if !is_active() {
        crate::telemetry::debug_log(
            "[screen][support] skipped delayed Friend refresh because Career Start Support Formation is inactive",
        );
        return;
    }
    match query_live_snapshot() {
        Ok(snapshot) => {
            if let Ok(mut cache) = SNAPSHOT.get_or_init(|| Mutex::new(None)).lock() {
                *cache = Some(snapshot);
                QUERY_STATE.store(2, Ordering::Release);
                ACTION_STATE.store(2, Ordering::Release);
            } else {
                set_action_error("support formation cache lock failed".to_owned());
            }
        }
        Err(error) => set_action_error(error),
    }
}

unsafe fn create_equipment_info(
    get_api: GetApiFn,
    info_class: *mut c_void,
    training_chara_id: i32,
    deck_name: String,
    card_ids: &[i32],
) -> Result<*mut c_void, String> {
    let object_new: ObjectNewFn = load_api(get_api, "il2cpp_object_new")
        .ok_or_else(|| "IL2CPP object API unavailable".to_owned())?;
    let object_init: ObjectInitFn = load_api(get_api, "il2cpp_runtime_object_init")
        .ok_or_else(|| "IL2CPP object initializer unavailable".to_owned())?;
    let info = object_new(info_class);
    if info.is_null() {
        return Err("could not allocate support card selection data".to_owned());
    }
    object_init(info);

    let int_image = get_assembly_image(get_api, "mscorlib")
        .or_else(|_| get_assembly_image(get_api, "System.Private.CoreLib"))?;
    let int_class = get_class(
        get_api,
        int_image,
        &CString::new("System").unwrap(),
        "Int32",
    )?;
    let array_new: ArrayNewFn = load_api_with_symbol(get_api, "il2cpp_array_new")
        .ok_or_else(|| "IL2CPP array API unavailable".to_owned())?;
    let id_array = array_new(int_class, card_ids.len());
    if id_array.is_null() {
        return Err("could not allocate support card selection slots".to_owned());
    }
    for (index, id) in card_ids.iter().copied().enumerate() {
        ((id_array as *mut u8).add(0x20 + index * std::mem::size_of::<i32>()) as *mut i32)
            .write_unaligned(id);
    }
    let string_new: GetStringApiFn = load_api(get_api, "il2cpp_string_new")
        .ok_or_else(|| "IL2CPP string API unavailable".to_owned())?;
    let deck_name = CString::new(deck_name)
        .map_err(|_| "current deck name contains an invalid null byte".to_owned())?;
    let managed_deck_name = string_new(deck_name.as_ptr());
    if managed_deck_name.is_null() {
        return Err("could not allocate support deck name".to_owned());
    }

    write_i32(info, 0x10, training_chara_id);
    write_ref_field(get_api, info, 0x18, managed_deck_name)?;
    write_ref_field(get_api, info, 0x20, id_array)?;
    let update_chara_ids: UpdateCharaIdsFn = get_method(info_class, "UpdateCharaIdArray", 0)
        .ok_or_else(|| "support card character validation data builder unavailable".to_owned())?;
    update_chara_ids(info);
    Ok(info)
}

unsafe fn get_deck_name(
    deck: *mut c_void,
    deck_class: *mut c_void,
    get_api: GetApiFn,
) -> Result<String, String> {
    let get_name: GetStringFn = get_method(deck_class, "get_DeckName", 0)
        .ok_or_else(|| "deck name getter unavailable".to_owned())?;
    managed_string(get_name(deck), get_api)
}

unsafe fn current_equip_step(
    context: &RuntimeContext,
) -> Result<(*mut c_void, *mut c_void), String> {
    let get_step_ui: GetStepUiFn = get_method(context.controller_class, "GetStepUI", 1)
        .ok_or_else(|| "Career setup step UI getter unavailable".to_owned())?;
    let step = get_step_ui(context.controller, SUPPORT_FORMATION_STEP);
    if step.is_null() {
        return Err("Career Support Formation UI is not initialized".to_owned());
    }
    let class = step_ui_class(context.get_api, context.image, &context.namespace)?;
    Ok((step, class))
}

unsafe fn step_ui_class(
    get_api: GetApiFn,
    image: *const c_void,
    namespace: &CString,
) -> Result<*mut c_void, String> {
    get_class(get_api, image, namespace, "SingleModeStartStepEquipSelect")
}

unsafe fn get_work_manager(
    get_api: GetApiFn,
    work_data_class: *mut c_void,
) -> Result<*mut c_void, String> {
    let singleton: SingletonFn = get_api_method(get_api, "il2cpp_get_singleton_like_instance")?;
    let manager = singleton(work_data_class);
    if manager.is_null() {
        Err("WorkDataManager instance unavailable".to_owned())
    } else {
        Ok(manager)
    }
}

unsafe fn update_snapshot_after_action() -> Result<(), String> {
    let snapshot = query_live_snapshot()?;
    let mut cache = SNAPSHOT
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| "support formation cache lock failed".to_owned())?;
    *cache = Some(snapshot);
    QUERY_STATE.store(2, Ordering::Release);
    Ok(())
}

fn validate_card_choice(
    snapshot: &SupportFormationSnapshot,
    candidate: &SupportCardChoice,
    slot: usize,
) -> Result<(), &'static str> {
    if candidate.chara_id == snapshot.training_chara_id {
        return Err("this support card matches the selected trainee character");
    }
    let deck = snapshot
        .decks
        .iter()
        .find(|deck| deck.id == snapshot.selected_deck_id)
        .ok_or("current support deck is unavailable")?;
    for (index, id) in deck.slots.iter().copied().enumerate() {
        if index == slot || id == 0 {
            continue;
        }
        if let Some(existing) = snapshot.cards.iter().find(|card| card.id == id) {
            if existing.chara_id == candidate.chara_id {
                return Err("this character already has a support card in another deck slot");
            }
        }
    }
    Ok(())
}

fn validate_deck_card_choices(
    snapshot: &SupportFormationSnapshot,
    card_ids: &[i32; SUPPORT_CARD_SLOTS],
) -> Result<(), &'static str> {
    let mut selected_chara_ids = Vec::with_capacity(SUPPORT_CARD_SLOTS);
    for card_id in card_ids {
        let candidate = snapshot
            .cards
            .iter()
            .find(|card| card.id == *card_id)
            .ok_or("choose a player support card for each of the five slots")?;
        if candidate.chara_id == snapshot.training_chara_id {
            return Err("a selected support card matches the trainee character");
        }
        if selected_chara_ids.contains(&candidate.chara_id) {
            return Err("a character cannot occupy more than one support card slot");
        }
        selected_chara_ids.push(candidate.chara_id);
    }
    Ok(())
}

fn enrich_card_value(value: Value, card: &SupportCardChoice, exp: i32, stock: i32) -> Value {
    let mut map = object_map(value);
    map.insert("support_card_id".to_owned(), json!(card.id));
    map.insert("chara_id".to_owned(), json!(card.chara_id));
    map.insert("name".to_owned(), json!(card.name));
    map.insert("chara_name".to_owned(), json!(card.name));
    map.insert("title_name".to_owned(), json!(card.title_name));
    map.insert("support_name".to_owned(), json!(card.support_name));
    map.insert("level".to_owned(), json!(card.level));
    map.insert("max_level".to_owned(), json!(card.max_level));
    map.insert(
        "limit_break_count".to_owned(),
        json!(card.limit_break_count),
    );
    map.insert("exp".to_owned(), json!(exp));
    map.insert("stock".to_owned(), json!(stock));
    Value::Object(map)
}

fn enrich_friend_value(value: Value, card: &FriendCardChoice) -> Value {
    let mut map = object_map(value);
    map.insert("support_card_id".to_owned(), json!(card.support_card_id));
    map.insert("chara_id".to_owned(), json!(card.chara_id));
    map.insert("name".to_owned(), json!(card.name));
    map.insert("user_name".to_owned(), json!(card.user_name));
    map.insert("level".to_owned(), json!(card.level));
    map.insert(
        "limit_break_count".to_owned(),
        json!(card.limit_break_count),
    );
    Value::Object(map)
}

fn object_map(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

fn nonempty_or(first: String, second: String, fallback: String) -> String {
    if !first.trim().is_empty() {
        first
    } else if !second.trim().is_empty() {
        second
    } else {
        fallback
    }
}

unsafe fn managed_string(value: *mut c_void, get_api: GetApiFn) -> Result<String, String> {
    if value.is_null() {
        return Ok(String::new());
    }
    let length: StringLengthFn = load_api(get_api, "il2cpp_string_length")
        .ok_or_else(|| "IL2CPP string length API unavailable".to_owned())?;
    let chars: StringCharsFn = load_api(get_api, "il2cpp_string_chars")
        .ok_or_else(|| "IL2CPP string chars API unavailable".to_owned())?;
    let length = length(value).clamp(0, 4096) as usize;
    if length == 0 {
        return Ok(String::new());
    }
    let buffer = chars(value);
    if buffer.is_null() {
        return Err("IL2CPP string buffer unavailable".to_owned());
    }
    Ok(String::from_utf16_lossy(std::slice::from_raw_parts(
        buffer, length,
    )))
}

unsafe fn read_list_items(list: *mut c_void, max_length: i32) -> Result<Vec<*mut c_void>, String> {
    if list.is_null() {
        return Ok(Vec::new());
    }
    let count = read_i32(list, 0x18);
    if count < 0 || count > max_length {
        return Err("game list has an invalid size".to_owned());
    }
    let items = read_ptr(list, 0x10);
    if count > 0 && items.is_null() {
        return Err("game list storage is unavailable".to_owned());
    }
    Ok((0..count)
        .map(|index| read_ptr(items, 0x20 + index as usize * std::mem::size_of::<usize>()))
        .collect())
}

pub(super) unsafe fn support_card_id_array(
    get_api: GetApiFn,
    deck_class: *mut c_void,
) -> Result<impl Fn(*mut c_void) -> Result<Vec<i32>, String>, String> {
    let get_array: GetDataFn = get_method(deck_class, "get_SupportCardIdArray", 0)
        .ok_or_else(|| "support card slot array getter unavailable".to_owned())?;
    let length: GetArrayLengthFn = load_api_with_symbol(get_api, "il2cpp_array_length")
        .ok_or_else(|| "IL2CPP array length API unavailable".to_owned())?;
    let object_get_class: ObjectGetClassFn =
        load_api_with_symbol(get_api, "il2cpp_object_get_class")
            .ok_or_else(|| "IL2CPP object class API unavailable".to_owned())?;
    let get_element_class: ClassGetElementClassFn =
        load_api_with_symbol(get_api, "il2cpp_class_get_element_class")
            .ok_or_else(|| "IL2CPP array element API unavailable".to_owned())?;
    let value_size: ClassValueSizeFn = load_api_with_symbol(get_api, "il2cpp_class_value_size")
        .ok_or_else(|| "IL2CPP value size API unavailable".to_owned())?;
    Ok(move |deck| {
        let array = get_array(deck);
        if array.is_null() {
            return Err("support card slot array is unavailable".to_owned());
        }
        let count = length(array) as usize;
        if count > SUPPORT_CARD_SLOTS {
            return Err("support deck has more than five player card slots".to_owned());
        }
        let array_class = object_get_class(array);
        if array_class.is_null() {
            return Err("support card slot array class is unavailable".to_owned());
        }
        let element_class = get_element_class(array_class);
        if element_class.is_null() {
            return Err("support card slot element class is unavailable".to_owned());
        }
        let mut alignment = 0;
        let stride = value_size(element_class, &mut alignment);
        if stride <= 0 {
            return Err("support card slot element size is invalid".to_owned());
        }
        let mut ids = Vec::with_capacity(SUPPORT_CARD_SLOTS);
        for index in 0..SUPPORT_CARD_SLOTS {
            ids.push(if index < count {
                let element = (array as *mut u8)
                    .add(0x20 + index * stride as usize)
                    .cast::<c_void>();
                unsafe { obscured_i32(element, 0)? }
            } else {
                0
            });
        }
        Ok(ids)
    })
}

unsafe fn get_class(
    get_api: GetApiFn,
    image: *const c_void,
    namespace: &CString,
    name: &str,
) -> Result<*mut c_void, String> {
    let class_name = CString::new(name).map_err(|_| "invalid game class name".to_owned())?;
    trainees::get_class_by_name(get_api, image, namespace, &class_name)
        .map_err(|_| format!("required game class is unavailable: {name}"))
}

unsafe fn get_assembly_image(get_api: GetApiFn, name: &str) -> Result<*const c_void, String> {
    let get_image: GetImageFn = load_api(get_api, "il2cpp_get_assembly_image")
        .ok_or_else(|| "assembly image API unavailable".to_owned())?;
    let name = CString::new(name).map_err(|_| "invalid assembly image name".to_owned())?;
    let image = get_image(name.as_ptr());
    if image.is_null() {
        Err("system assembly image unavailable".to_owned())
    } else {
        Ok(image)
    }
}

unsafe fn get_api_method<T: Copy>(get_api: GetApiFn, name: &str) -> Result<T, String> {
    load_api(get_api, name).ok_or_else(|| format!("Hachimi API '{name}' is unavailable"))
}

pub(super) unsafe fn load_api_with_symbol<T: Copy>(get_api: GetApiFn, name: &str) -> Option<T> {
    let api_name = CString::new(name).ok()?;
    let mut pointer = get_api(api_name.as_ptr());
    if pointer.is_null() {
        let resolver: ResolveSymbolFn = load_api(get_api, "il2cpp_resolve_symbol")?;
        pointer = resolver(api_name.as_ptr());
    }
    (!pointer.is_null()).then(|| std::mem::transmute_copy(&pointer))
}

unsafe fn obscured_i32(value: *mut c_void, offset: usize) -> Result<i32, String> {
    if crate::telemetry::GET_DECRYPTED.load(Ordering::Acquire) == 0 {
        return Err("ObscuredInt decoder is unavailable".to_owned());
    }
    Ok(crate::telemetry::read_obscured_i32(value, offset))
}

unsafe fn read_i64(value: *mut c_void, offset: usize) -> i64 {
    if value.is_null() {
        return 0;
    }
    (value as *const u8)
        .add(offset)
        .cast::<i64>()
        .read_unaligned()
}

unsafe fn write_i32(value: *mut c_void, offset: usize, data: i32) {
    (value as *mut u8)
        .add(offset)
        .cast::<i32>()
        .write_unaligned(data);
}

unsafe fn write_ref_field(
    get_api: GetApiFn,
    value: *mut c_void,
    offset: usize,
    data: *mut c_void,
) -> Result<(), String> {
    let set_field: GcWriteBarrierSetFieldFn =
        load_api_with_symbol(get_api, "il2cpp_gc_wbarrier_set_field")
            .ok_or_else(|| "IL2CPP GC write barrier unavailable".to_owned())?;
    set_field(value, (value as *mut u8).add(offset).cast::<*mut c_void>(), data);
    Ok(())
}

fn set_query_error(error: String) {
    if let Ok(mut stored) = QUERY_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *stored = Some(error.clone());
    }
    QUERY_STATE.store(-1, Ordering::Release);
    crate::telemetry::debug_log(&format!("[screen][support] query failed: {error}"));
}

fn set_action_error(error: String) {
    ACTION_STATE.store(-1, Ordering::Release);
    if let Ok(mut stored) = ACTION_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *stored = Some(error.clone());
    }
    crate::telemetry::debug_log(&format!("[screen][support] action failed: {error}"));
}

#[cfg(test)]
mod tests;
