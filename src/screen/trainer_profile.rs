//! Trainer profile data.

use std::{
    ffi::{c_char, c_void, CString},
    sync::{
        atomic::{AtomicI32, Ordering},
        Mutex, OnceLock,
    },
};

use super::*;
use crate::telemetry::{read_ptr, GetApiFn};

static QUERY_STATE: AtomicI32 = AtomicI32::new(0);
static QUERY_ERROR: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static SNAPSHOT: OnceLock<Mutex<Option<TrainerProfileSnapshot>>> = OnceLock::new();

type PtrGetterFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type IntGetterFn = unsafe extern "C" fn(*mut c_void) -> i32;
type GetByIdFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
type GetNameFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
type StringLengthFn = unsafe extern "C" fn(*mut c_void) -> i32;
type StringCharsFn = unsafe extern "C" fn(*mut c_void) -> *const u16;
type ObscuredStringFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type ObscuredIntFn = unsafe extern "C" fn(*mut c_void) -> i32;
type ObscuredLongFn = unsafe extern "C" fn(*mut c_void) -> i64;
type ObscuredULongFn = unsafe extern "C" fn(*mut c_void) -> u64;
type TeamRankFn = unsafe extern "C" fn(i32) -> i32;
type GetMainThreadFn = unsafe extern "C" fn() -> *mut c_void;
type ScheduleOnThreadFn = unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn());

#[derive(Clone, Default)]
pub(crate) struct TrainerProfileSnapshot {
    pub trainer_id: i64,
    pub trainer_name: String,
    pub club: Option<ClubProfile>,
    pub archive_level: i32,
    pub total_fan: u64,
    pub comment: String,
    pub representative_character: Option<CharacterProfile>,
    pub star_umamusume: Option<StarUmamusumeProfile>,
    pub career_support: Option<CareerSupportProfile>,
    pub title: Option<TitleProfile>,
    pub team_rank: TeamRankProfile,
}

#[derive(Clone, Default)]
pub(crate) struct ClubProfile {
    pub id: i32,
    pub name: String,
}
#[derive(Clone, Default)]
pub(crate) struct CharacterProfile {
    pub chara_id: i32,
    pub dress_id: i32,
    pub name: String,
}
#[derive(Clone, Default)]
pub(crate) struct StarUmamusumeProfile {
    pub trained_chara_id: i32,
    pub chara_id: i32,

    pub card_id: i32,

    pub dress_id: i32,
    pub name: String,
    pub fans: i32,
    pub rank_id: i32,
    pub rank: String,
    pub rank_score: i32,
}
#[derive(Clone, Default)]
pub(crate) struct CareerSupportProfile {
    pub support_card_id: i32,
    pub name: String,
    pub support_type: String,
    pub support_type_id: i32,
    pub command_id: i32,
    pub level: i32,
    pub max_level: i32,
    pub limit_break_count: i32,
}
#[derive(Clone, Default)]
pub(crate) struct TitleProfile {
    pub honor_id: i32,
    pub step: i32,
    pub name: String,
}
#[derive(Clone, Default)]
pub(crate) struct TeamRankProfile {
    pub rank_id: i32,
    pub rank: String,
    pub point: i32,
}

pub(crate) fn snapshot() -> Result<TrainerProfileSnapshot, String> {
    match QUERY_STATE.load(Ordering::Acquire) {
        1 => Err("Loading Trainer Profile on the game thread".to_owned()),
        2 => SNAPSHOT
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| "trainer profile cache lock failed".to_owned())?
            .clone()
            .ok_or_else(|| "trainer profile has not been loaded".to_owned()),
        -1 => Err(QUERY_ERROR
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| "trainer profile error lock failed".to_owned())?
            .clone()
            .unwrap_or_else(|| "trainer profile query failed; refresh to retry".to_owned())),
        _ => Err("trainer profile has not been loaded".to_owned()),
    }
}

pub(crate) fn request_refresh_silent() -> Result<(), String> {
    if QUERY_STATE.load(Ordering::Acquire) == 1 {
        return Ok(());
    }
    QUERY_STATE.store(1, Ordering::Release);
    if let Ok(mut error) = QUERY_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *error = None;
    }
    unsafe { schedule_query() }.map_err(|error| {
        set_error(error.clone());
        error
    })
}

unsafe fn schedule_query() -> Result<(), String> {
    let get_api = *GET_API
        .get()
        .ok_or_else(|| "Hachimi API is not initialized".to_owned())?;
    let get_main: GetMainThreadFn = load_api(get_api, "il2cpp_get_main_thread")
        .ok_or_else(|| "main thread API unavailable".to_owned())?;
    let schedule: ScheduleOnThreadFn = load_api(get_api, "il2cpp_schedule_on_thread")
        .ok_or_else(|| "thread scheduler unavailable".to_owned())?;
    let thread = get_main();
    if thread.is_null() {
        return Err("game main thread unavailable".to_owned());
    }
    crate::telemetry::debug_log(
        "[screen][trainer-profile] scheduling profile snapshot on game main thread",
    );
    schedule(thread, run_query);
    Ok(())
}

unsafe extern "C" fn run_query() {
    crate::telemetry::debug_log("[screen][trainer-profile] query entered on game main thread");
    match query() {
        Ok(value) => {
            crate::telemetry::debug_log("[screen][trainer-profile] profile snapshot resolved");
            if let Ok(mut cache) = SNAPSHOT.get_or_init(|| Mutex::new(None)).lock() {
                *cache = Some(value);
                QUERY_STATE.store(2, Ordering::Release);
            } else {
                set_error("trainer profile cache lock failed".to_owned());
            }
        }
        Err(error) => {
            crate::telemetry::debug_log(&format!(
                "[screen][trainer-profile] query failed: {error}"
            ));
            set_error(error);
        }
    }
}

fn set_error(error: String) {
    if let Ok(mut slot) = QUERY_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *slot = Some(error);
    }
    QUERY_STATE.store(-1, Ordering::Release);
}

unsafe fn query() -> Result<TrainerProfileSnapshot, String> {
    crate::telemetry::debug_log(
        "[screen][trainer-profile] resolving WorkDataManager and profile data",
    );
    let get_api = *GET_API
        .get()
        .ok_or_else(|| "Hachimi API is not initialized".to_owned())?;
    let image = trainees::get_game_image(get_api).map_err(str::to_owned)?;
    let gallop = CString::new("Gallop").unwrap();
    let work_manager_class = class(get_api, image, &gallop, "WorkDataManager")?;
    let singleton: unsafe extern "C" fn(*mut c_void) -> *mut c_void =
        load_api(get_api, "il2cpp_get_singleton_like_instance")
            .ok_or_else(|| "WorkDataManager singleton accessor unavailable".to_owned())?;
    let manager = singleton(work_manager_class);
    if manager.is_null() {
        return Err("WorkDataManager instance unavailable".to_owned());
    }
    let user = call_ptr(manager, work_manager_class, "get_UserData")?;
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] get_UserData returned {:p}",
        user
    ));
    let circle =
        call_ptr(manager, work_manager_class, "get_CircleData").unwrap_or(std::ptr::null_mut());
    let support_cards = call_ptr(manager, work_manager_class, "get_SupportCardData")
        .unwrap_or(std::ptr::null_mut());
    let trained = call_ptr(manager, work_manager_class, "get_TrainedCharaData")
        .unwrap_or(std::ptr::null_mut());
    if user.is_null() {
        return Err("WorkUserData unavailable".to_owned());
    }
    crate::telemetry::debug_log(
        "[screen][trainer-profile] user data resolved; reading Profile Top fields",
    );

    let trainer_id = decode_long(user, 0x10, "ObscuredLong")?;
    let trainer_name = decode_string(user, 0x38)?;
    let archive_level = decode_int(user, 0x138)?;
    let total_fan = decode_ulong(user, 0xe8)?;
    let comment = decode_string(user, 0x128)?;
    let leader_chara_id = decode_int(user, 0x98)?;
    let leader_dress_id = decode_int(user, 0xac)?;
    let partner_id = decode_int(user, 0xc0)?;
    let support_card_id = decode_int(user, 0xd4)?;
    let best_team_point = decode_int(user, 0x180)?;
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] scalar fields decoded: trainer_id={trainer_id}, archive_level={archive_level}, total_fan={total_fan}, leader_chara_id={leader_chara_id}, partner_trained_chara_id={partner_id}, support_card_id={support_card_id}, team_point={best_team_point}"
    ));

    let master = master_manager(get_api, image)?;
    crate::telemetry::debug_log("[screen][trainer-profile] MasterDataManager resolved");
    let representative_character = if leader_chara_id > 0 {
        chara_name(get_api, image, master, leader_chara_id).map(|name| CharacterProfile {
            chara_id: leader_chara_id,
            dress_id: leader_dress_id,
            name,
        })
    } else {
        None
    };
    let career_support = support_profile(get_api, image, master, support_cards, support_card_id);
    let title = title_profile(get_api, image, master, user);
    crate::telemetry::debug_log("[screen][trainer-profile] title/profile names resolved");
    let club = circle_profile(get_api, image, circle);
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] resolving Star Umamusume: partner_trained_chara_id={partner_id}, veteran_store={trained:p}"
    ));
    let star_umamusume = star_profile(get_api, image, master, trained, partner_id);
    crate::telemetry::debug_log("[screen][trainer-profile] club and Star Umamusume resolved");
    let team_rank_id = team_rank_id(get_api, image, best_team_point).unwrap_or(0);
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] TeamStadiumUtil.GetTeamRank returned {team_rank_id}"
    ));
    let team_rank = TeamRankProfile {
        rank_id: team_rank_id,
        rank: team_rank_name(get_api, image, team_rank_id).unwrap_or_else(|| "Unknown".to_owned()),
        point: best_team_point,
    };
    Ok(TrainerProfileSnapshot {
        trainer_id,
        trainer_name,
        club,
        archive_level,
        total_fan,
        comment,
        representative_character,
        star_umamusume,
        career_support,
        title,
        team_rank,
    })
}

unsafe fn class(
    get_api: GetApiFn,
    image: *const c_void,
    ns: &CString,
    name: &str,
) -> Result<*mut c_void, String> {
    let name = CString::new(name).map_err(|e| e.to_string())?;
    trainees::get_class_by_name(get_api, image, ns, &name).map_err(|e| e.to_owned())
}
unsafe fn call_ptr(
    object: *mut c_void,
    klass: *mut c_void,
    name: &str,
) -> Result<*mut c_void, String> {
    let method: PtrGetterFn =
        get_method(klass, name, 0).ok_or_else(|| format!("{name} unavailable"))?;
    Ok(method(object))
}
unsafe fn master_manager(get_api: GetApiFn, image: *const c_void) -> Result<*mut c_void, String> {
    let ns = CString::new("Gallop").unwrap();
    let cls = class(get_api, image, &ns, "MasterDataManager")?;
    let singleton: unsafe extern "C" fn(*mut c_void) -> *mut c_void =
        load_api(get_api, "il2cpp_get_singleton_like_instance")
            .ok_or_else(|| "MasterDataManager singleton accessor unavailable".to_owned())?;
    let instance = singleton(cls);
    if instance.is_null() {
        Err("MasterDataManager instance unavailable".to_owned())
    } else {
        Ok(instance)
    }
}
unsafe fn table(
    get_api: GetApiFn,
    image: *const c_void,
    master: *mut c_void,
    getter: &str,
) -> Option<*mut c_void> {
    let ns = CString::new("Gallop").unwrap();
    let cls = class(get_api, image, &ns, "MasterDataManager").ok()?;
    let method: PtrGetterFn = get_method(cls, getter, 0)?;
    let result = method(master);
    (!result.is_null()).then_some(result)
}
unsafe fn chara_name(
    get_api: GetApiFn,
    image: *const c_void,
    master: *mut c_void,
    id: i32,
) -> Option<String> {
    let tbl = table(get_api, image, master, "get_masterCharaData")?;
    let ns = CString::new("Gallop").unwrap();
    let cls = class(get_api, image, &ns, "MasterCharaData").ok()?;
    let get: GetByIdFn = get_method(cls, "Get", 1)?;
    let data = get(tbl, id);
    if data.is_null() {
        return None;
    }
    let dc = class(get_api, image, &ns, "MasterCharaData/CharaData").ok()?;
    let name: PtrGetterFn = get_method(dc, "get_Name", 0)?;
    unity_string(get_api, name(data))
}

fn card_rarity_row_id(card_id: i32, rarity: i32) -> Option<i32> {
    card_id.checked_mul(100)?.checked_add(rarity)
}

unsafe fn race_dress_id(
    get_api: GetApiFn,
    image: *const c_void,
    master: *mut c_void,
    card_id: i32,
    rarity: Option<i32>,
) -> Option<i32> {
    let tbl = table(get_api, image, master, "get_masterCardRarityData")?;
    let ns = CString::new("Gallop").unwrap();
    let cls = class(get_api, image, &ns, "MasterCardRarityData").ok()?;
    let get: GetByIdFn = get_method(cls, "Get", 1)?;
    let row_class = class(get_api, image, &ns, "MasterCardRarityData/CardRarityData").ok();
    let getter = row_class.and_then(|c| get_method::<IntGetterFn>(c, "get_RaceDressId", 0));
    let rarities: Vec<i32> = match rarity {
        Some(r) if (1..=5).contains(&r) => vec![r],
        _ => vec![5, 4, 3, 2, 1],
    };
    for r in rarities {
        let row = get(tbl, card_rarity_row_id(card_id, r)?);
        if row.is_null() {
            continue;
        }

        let dress = match getter {
            Some(f) => f(row),
            None => crate::telemetry::read_i32(row, 0x1c),
        };
        crate::telemetry::debug_log(&format!(
            "[screen][trainer-profile] card rarity resolved: card_id={card_id}, rarity={r}, race_dress_id={dress}"
        ));
        if dress > 0 {
            return Some(dress);
        }
    }
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] no race dress for card_id={card_id}, rarity={rarity:?}"
    ));
    None
}
unsafe fn support_name(
    get_api: GetApiFn,
    image: *const c_void,
    master: *mut c_void,
    id: i32,
) -> Option<String> {
    let tbl = table(get_api, image, master, "get_masterSupportCardData")?;
    let ns = CString::new("Gallop").unwrap();
    let cls = class(get_api, image, &ns, "MasterSupportCardData").ok()?;
    let get: GetNameFn = get_method(cls, "GetName", 1)?;
    unity_string(get_api, get(tbl, id))
}
unsafe fn circle_profile(
    get_api: GetApiFn,
    image: *const c_void,
    circle: *mut c_void,
) -> Option<ClubProfile> {
    if circle.is_null() {
        return None;
    }
    let ns = CString::new("Gallop").unwrap();
    let cls = class(get_api, image, &ns, "WorkCircleData").ok()?;
    let id = decode_int(circle, 0x10).ok()?;
    let name: PtrGetterFn = get_method(cls, "get_CircleName", 0)?;
    Some(ClubProfile {
        id,
        name: unity_string(get_api, name(circle)).unwrap_or_default(),
    })
}
unsafe fn star_profile(
    get_api: GetApiFn,
    image: *const c_void,
    master: *mut c_void,
    trained: *mut c_void,
    id: i32,
) -> Option<StarUmamusumeProfile> {
    if trained.is_null() {
        crate::telemetry::debug_log(
            "[screen][trainer-profile] cannot resolve Star Umamusume: veteran store is null",
        );
        return None;
    }
    if id <= 0 {
        crate::telemetry::debug_log(&format!(
            "[screen][trainer-profile] cannot resolve Star Umamusume: partner veteran id is {id}"
        ));
        return None;
    }
    let ns = CString::new("Gallop").unwrap();
    let cls = class(get_api, image, &ns, "WorkTrainedCharaData").ok()?;
    let get_id: IntGetterFn = get_method(
        class(get_api, image, &ns, "WorkTrainedCharaData/TrainedCharaData").ok()?,
        "get_Id",
        0,
    )?;
    let get_list: PtrGetterFn = get_method(cls, "get_List", 0)?;
    let list = get_list(trained);
    let records = veteran_list_items(list);
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] scanning veteran list: partner_id={id}, records={}",
        records.len()
    ));
    let from_list = records
        .into_iter()
        .find(|record| !record.is_null() && get_id(*record) == id);
    let get: unsafe extern "C" fn(*mut c_void, i32, bool) -> *mut c_void =
        get_method(cls, "Get", 2)?;

    let data = from_list.unwrap_or_else(|| get(trained, id, true));
    if data.is_null() {
        crate::telemetry::debug_log(&format!(
            "[screen][trainer-profile] WorkTrainedCharaData.Get(id={id}, all=true) returned null"
        ));
        return None;
    }
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] veteran record found: trained_chara_id={id}, data={data:p}"
    ));

    let dc = class(get_api, image, &ns, "WorkTrainedCharaData/TrainedCharaData").ok()?;
    crate::telemetry::debug_log("[screen][trainer-profile] veteran record class resolved");
    let fans: IntGetterFn = get_method(dc, "get_Fans", 0)?;
    let rank: IntGetterFn = get_method(dc, "get_Rank", 0)?;
    let rank_score: IntGetterFn = get_method(dc, "get_RankScore", 0)?;
    let get_card_id: IntGetterFn = get_method(dc, "get_CardId", 0)?;
    let card_id = get_card_id(data);
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] veteran card id resolved: trained_chara_id={id}, card_id={card_id}"
    ));
    if card_id <= 0 {
        crate::telemetry::debug_log(&format!(
            "[screen][trainer-profile] veteran has invalid card id: trained_chara_id={id}, card_id={card_id}"
        ));
        return None;
    }
    let card_table = table(get_api, image, master, "get_masterCardData")?;
    crate::telemetry::debug_log("[screen][trainer-profile] master card table resolved");
    let ns = CString::new("Gallop").unwrap();
    let card_table_class = class(get_api, image, &ns, "MasterCardData").ok()?;
    let get_card: GetByIdFn = get_method(card_table_class, "Get", 1)?;
    let card = get_card(card_table, card_id);
    if card.is_null() {
        crate::telemetry::debug_log(&format!(
            "[screen][trainer-profile] master card not found for veteran: trained_chara_id={id}, card_id={card_id}"
        ));
        return None;
    }

    let cid = crate::telemetry::read_i32(card, 0x14);
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] veteran master card resolved: card_id={card_id}, chara_id={cid}"
    ));
    if cid <= 0 {
        crate::telemetry::debug_log(&format!(
            "[screen][trainer-profile] veteran card has invalid chara id: trained_chara_id={id}, card_id={card_id}, chara_id={cid}"
        ));
        return None;
    }
    let name = chara_name(get_api, image, master, cid).unwrap_or_default();

    // SAFETY: ObscuredInt getters return through a hidden buffer in RCX with `this` in RDX; calling
    // them as `fn(this) -> i32` corrupts the object header and crashes later.
    type ObscuredIntGetterFn =
        unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void) -> *mut c_void;
    let rarity = match get_method::<ObscuredIntGetterFn>(dc, "get_Rarity", 0) {
        Some(f) => {
            let mut buf = [0u64; 4];
            let out = buf.as_mut_ptr() as *mut c_void;
            f(out, data, std::ptr::null());
            decode_int(out, 0).ok()
        }
        None => None,
    };
    let dress_id = race_dress_id(get_api, image, master, card_id, rarity).unwrap_or(0);
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] veteran resolved: trained_chara_id={id}, card_id={card_id}, rarity={rarity:?}, dress_id={dress_id}, chara_id={cid}, name={name:?}"
    ));
    Some(StarUmamusumeProfile {
        trained_chara_id: id,
        chara_id: cid,
        card_id,
        dress_id,
        name,
        fans: fans(data),
        rank_id: rank(data),
        rank: training_rank_name(rank(data)),
        rank_score: rank_score(data),
    })
}

fn training_rank_name(rank_id: i32) -> String {
    const BASE_RANKS: [&str; 19] = [
        "None", "G", "G+", "F", "F+", "E", "E+", "D", "D+", "C", "C+", "B", "B+", "A", "A+", "S",
        "S+", "SS", "SS+",
    ];
    if (0..=18).contains(&rank_id) {
        return BASE_RANKS[rank_id as usize].to_owned();
    }
    if (18..=98).contains(&rank_id) {
        let group = (rank_id - 19) / 10;
        let suffix = (rank_id - 19) % 10;
        let prefix = ["UG", "UF", "UE", "UD", "UC", "UB", "UA", "US"][group as usize];
        return if suffix == 0 {
            prefix.to_owned()
        } else {
            format!("{prefix}{suffix}")
        };
    }
    "Unknown".to_owned()
}

unsafe fn support_profile(
    get_api: GetApiFn,
    image: *const c_void,
    master: *mut c_void,
    support_cards: *mut c_void,
    support_card_id: i32,
) -> Option<CareerSupportProfile> {
    if support_card_id <= 0 || support_cards.is_null() {
        return None;
    }
    let ns = CString::new("Gallop").unwrap();
    let work_class = class(get_api, image, &ns, "WorkSupportCardData").ok()?;
    let get: unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void =
        get_method(work_class, "GetSupportCardData", 1)?;
    let data = get(support_cards, support_card_id);
    if data.is_null() {
        crate::telemetry::debug_log(&format!(
            "[screen][trainer-profile] support card data missing: support_card_id={support_card_id}"
        ));
        return None;
    }

    let level = decode_int(data, 0x54).ok()?;
    let limit_break_count = decode_int(data, 0x68).ok()?;
    let max_level = decode_int(data, 0x7c).ok()?;
    let name = support_name(get_api, image, master, support_card_id).unwrap_or_default();
    let support_table = table(get_api, image, master, "get_masterSupportCardData")?;
    let master_support_class = class(get_api, image, &ns, "MasterSupportCardData").ok()?;
    let get_master: GetByIdFn = get_method(master_support_class, "Get", 1)?;
    let master_data = get_master(support_table, support_card_id);
    if master_data.is_null() {
        return None;
    }
    let command_id = crate::telemetry::read_i32(master_data, 0x2c);
    let support_type_id = crate::telemetry::read_i32(master_data, 0x30);
    let support_type = match support_type_id {
        2 => "friend",
        3 => "group",
        _ => match command_id {
            101 => "speed",
            102 => "power",
            103 => "guts",
            105 => "stamina",
            106 => "wit",
            _ => "unknown",
        },
    }
    .to_owned();
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] career support resolved: support_card_id={support_card_id}, type={support_type}, support_type_id={support_type_id}, command_id={command_id}, level={level}, max_level={max_level}, limit_break_count={limit_break_count}"
    ));
    Some(CareerSupportProfile {
        support_card_id,
        name,
        support_type,
        support_type_id,
        command_id,
        level,
        max_level,
        limit_break_count,
    })
}
unsafe fn veteran_list_items(list: *mut c_void) -> Vec<*mut c_void> {
    const MAX_VETERANS: i32 = 4096;
    if list.is_null() {
        return Vec::new();
    }

    let count = crate::telemetry::read_i32(list, 0x18);
    if !(0..=MAX_VETERANS).contains(&count) {
        return Vec::new();
    }
    let items = read_ptr(list, 0x10);
    if count > 0 && items.is_null() {
        return Vec::new();
    }
    (0..count)
        .map(|index| read_ptr(items, 0x20 + index as usize * std::mem::size_of::<usize>()))
        .collect()
}
unsafe fn title_profile(
    get_api: GetApiFn,
    image: *const c_void,
    master: *mut c_void,
    user: *mut c_void,
) -> Option<TitleProfile> {
    let model_ptr = read_ptr(user, 0x40);
    if model_ptr.is_null() {
        return None;
    }
    let ns = CString::new("Gallop").unwrap();
    let model_cls = class(get_api, image, &ns, "HonorModel").ok()?;
    let honor_id_fn: IntGetterFn = get_method(model_cls, "get_HonorId", 0)?;
    let step_fn: IntGetterFn = get_method(model_cls, "get_Step", 0)?;
    let honor_id = honor_id_fn(model_ptr);
    let step = step_fn(model_ptr);
    let table = table(get_api, image, master, "get_masterHonorData")?;
    let ns = CString::new("Gallop").unwrap();
    let cls = class(get_api, image, &ns, "MasterHonorData").ok()?;
    let get: GetNameFn = get_method(cls, "GetName", 1)?;
    Some(TitleProfile {
        honor_id,
        step,
        name: unity_string(get_api, get(table, honor_id)).unwrap_or_default(),
    })
}
unsafe fn team_rank_id(get_api: GetApiFn, image: *const c_void, point: i32) -> Option<i32> {
    let ns = CString::new("Gallop").unwrap();
    let cls = class(get_api, image, &ns, "TeamStadiumUtil").ok()?;
    let rank: TeamRankFn = get_method(cls, "GetTeamRank", 1)?;
    Some(rank(point))
}
unsafe fn team_rank_name(get_api: GetApiFn, image: *const c_void, rank_id: i32) -> Option<String> {
    let ns = CString::new("Gallop").unwrap();
    let cls = class(get_api, image, &ns, "TeamStadiumUtil").ok()?;
    let get_name: unsafe extern "C" fn(i32) -> *mut c_void = get_method(cls, "GetRankText", 1)?;
    unity_string(get_api, get_name(rank_id))
}
pub(super) unsafe fn decode_int(user: *mut c_void, offset: usize) -> Result<i32, String> {
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] decoding ObscuredInt at offset {offset:#x}"
    ));
    let method = obscured_method("ObscuredInt", 0)?;
    let field = (user as *mut u8).add(offset) as *mut c_void;
    let f: ObscuredIntFn = std::mem::transmute(method);
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] invoking ObscuredInt decoder={method:#x} field={field:p}"
    ));
    let value = f(field);
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] ObscuredInt at {offset:#x} decoded"
    ));
    Ok(value)
}
pub(super) unsafe fn decode_long(
    user: *mut c_void,
    offset: usize,
    kind: &str,
) -> Result<i64, String> {
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] decoding {kind} at offset {offset:#x}"
    ));
    let method = obscured_method(kind, 0)?;
    let field = (user as *mut u8).add(offset) as *mut c_void;
    let f: ObscuredLongFn = std::mem::transmute(method);
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] invoking {kind} decoder={method:#x} field={field:p}"
    ));
    let value = f(field);
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] {kind} at {offset:#x} decoded"
    ));
    Ok(value)
}
unsafe fn decode_ulong(user: *mut c_void, offset: usize) -> Result<u64, String> {
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] decoding ObscuredULong at offset {offset:#x}"
    ));
    let method = obscured_method("ObscuredULong", 0)?;
    let field = (user as *mut u8).add(offset) as *mut c_void;
    let f: ObscuredULongFn = std::mem::transmute(method);
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] invoking ObscuredULong decoder={method:#x} field={field:p}"
    ));
    let value = f(field);
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] ObscuredULong at {offset:#x} decoded"
    ));
    Ok(value)
}
pub(super) unsafe fn decode_string(user: *mut c_void, offset: usize) -> Result<String, String> {
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] decoding ObscuredString at offset {offset:#x}"
    ));
    let method = obscured_method("ObscuredString", 0)?;

    let value = read_ptr(user, offset);
    if value.is_null() {
        crate::telemetry::debug_log(&format!(
            "[screen][trainer-profile] ObscuredString field at {offset:#x} is null"
        ));
        return Ok(String::new());
    }
    let f: ObscuredStringFn = std::mem::transmute(method);
    crate::telemetry::debug_log(&format!(
        "[screen][trainer-profile] invoking ObscuredString decoder={method:#x} object={value:p}"
    ));
    unity_string(
        *GET_API
            .get()
            .ok_or_else(|| "Hachimi API is not initialized".to_owned())?,
        f(value),
    )
    .ok_or_else(|| "decoded profile string was null".to_owned())
}
unsafe fn obscured_method(kind: &str, args: i32) -> Result<usize, String> {
    let get_api = *GET_API
        .get()
        .ok_or_else(|| "Hachimi API is not initialized".to_owned())?;
    let get_image: unsafe extern "C" fn(*const c_char) -> *const c_void =
        load_api(get_api, "il2cpp_get_assembly_image")
            .ok_or_else(|| "assembly API unavailable".to_owned())?;
    let get_class: unsafe extern "C" fn(
        *const c_void,
        *const c_char,
        *const c_char,
    ) -> *mut c_void =
        load_api(get_api, "il2cpp_get_class").ok_or_else(|| "class API unavailable".to_owned())?;
    let plugins = CString::new("Plugins").unwrap();
    let ns = CString::new("CodeStage.AntiCheat.ObscuredTypes").unwrap();
    let name = CString::new(kind).unwrap();
    let image = get_image(plugins.as_ptr());
    if image.is_null() {
        return Err("Plugins assembly unavailable for profile decoder".to_owned());
    }
    let cls = get_class(image, ns.as_ptr(), name.as_ptr());
    if cls.is_null() {
        return Err(format!("{kind} class unavailable"));
    }
    let method: ObscuredStringFn = get_method(cls, "GetDecrypted", args)
        .ok_or_else(|| format!("{kind}.GetDecrypted unavailable"))?;
    Ok(method as usize)
}
pub(super) unsafe fn unity_string(get_api: GetApiFn, string: *mut c_void) -> Option<String> {
    if string.is_null() {
        return None;
    }
    let length_fn: StringLengthFn = load_api(get_api, "il2cpp_string_length")?;
    let chars_fn: StringCharsFn = load_api(get_api, "il2cpp_string_chars")?;
    let len = length_fn(string);
    if len < 0 || len > 1_000_000 {
        return None;
    }
    let chars = chars_fn(string);
    if chars.is_null() {
        return None;
    }
    Some(String::from_utf16_lossy(std::slice::from_raw_parts(
        chars,
        len as usize,
    )))
}

#[cfg(test)]
mod tests;
