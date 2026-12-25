use super::*;

pub(super) const RESERVED_DEFAULT_DECK_OFFSET: usize = 0x10;

pub(super) const RESERVED_NEEDS_DEFAULT_CONFIRM_OFFSET: usize = 0x14;

pub(super) const RESERVED_DECK_ARRAY_OFFSET: usize = 0x18;

pub(super) const DECK_NUM_OFFSET: usize = 0x10;

pub(super) const DECK_NAME_OFFSET: usize = 0x18;

pub(super) const DECK_RACE_ARRAY_OFFSET: usize = 0x20;

pub(super) const START_RACE_ARRAY_OFFSET: usize = 0x20;

pub(super) const RACE_YEAR_OFFSET: usize = 0x10;

pub(super) const RACE_PROGRAM_OFFSET: usize = 0x14;

pub(super) const MAX_CONTROL_AGENDA_RACES: usize = 72;

pub(super) static PENDING_AGENDA_RACES: OnceLock<Mutex<Vec<(i32, i32)>>> = OnceLock::new();

#[derive(Clone, Debug, Serialize)]
pub(crate) struct AgendaChoice {
    pub deck_num: i32,
    pub name: String,
    pub race_count: usize,
}

pub(crate) fn request_agenda_load(deck_num: i32) -> Result<(), String> {
    ensure_ui_and_step()?;
    if deck_num <= 0 {
        return Err("agenda deck number must be positive".to_owned());
    }
    let data = snapshot()?;
    if !data
        .agendas
        .iter()
        .any(|agenda| agenda.deck_num == deck_num)
    {
        return Err("selected agenda is not present in the current agenda list".to_owned());
    }
    queue_action(PendingAction::LoadAgenda(deck_num))
}

pub(crate) fn request_agenda_races(races: Vec<(i32, i32)>) -> Result<(), String> {
    ensure_ui_and_step()?;
    if races.is_empty() || races.len() > MAX_CONTROL_AGENDA_RACES {
        return Err(format!(
            "agenda needs 1-{MAX_CONTROL_AGENDA_RACES} races, got {}",
            races.len()
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for &(year, program_id) in &races {
        if !(1..=3).contains(&year) || program_id <= 0 {
            return Err(format!(
                "invalid agenda race: year {year}, program {program_id}"
            ));
        }
        if !seen.insert((year, program_id)) {
            return Err(format!(
                "agenda race listed twice: year {year}, program {program_id}"
            ));
        }
    }
    if !snapshot()?.independent_available {
        return Err("Independent Training data is not initialized; open its mode in Final Confirmation first".to_owned());
    }
    *PENDING_AGENDA_RACES
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .map_err(|_| "agenda race queue lock failed".to_owned())? = races;
    queue_action(PendingAction::SetAgendaRaces)
}

pub(super) unsafe fn serialize_agendas(
    reserved_info: *mut c_void,
    get_api: GetApiFn,
) -> Result<(Vec<AgendaChoice>, i32, Value), String> {
    if reserved_info.is_null() {
        return Ok((
            Vec::new(),
            0,
            json!({
                "available": false,
                "source": "TempData.SingleModeData.IdleSingleModeReservedRaceInfoEditing",
                "reason": "The game's agenda reservation data is not initialized."
            }),
        ));
    }
    let selected_deck = read_i32(reserved_info, RESERVED_DEFAULT_DECK_OFFSET);
    let deck_array = read_ptr(reserved_info, RESERVED_DECK_ARRAY_OFFSET);
    let deck_objects = read_object_array(deck_array)?;
    let mut agendas = Vec::with_capacity(deck_objects.len());
    let mut details = Vec::with_capacity(deck_objects.len());
    for deck in deck_objects {
        if deck.is_null() {
            continue;
        }
        let deck_num = read_i32(deck, DECK_NUM_OFFSET);
        let name = managed_string(read_ptr(deck, DECK_NAME_OFFSET), get_api)?;
        let races = read_ptr(deck, DECK_RACE_ARRAY_OFFSET);
        let race_count = read_object_array(races)?.len();
        let raw = first_serialized(
            crate::telemetry::serialize_game_objects(&[deck])?,
            "agenda deck",
        )?;
        agendas.push(AgendaChoice {
            deck_num,
            name: if name.trim().is_empty() {
                format!("Agenda {deck_num}")
            } else {
                name.clone()
            },
            race_count,
        });
        details.push(json!({
            "deck_num": deck_num,
            "deck_name": name,
            "race_count": race_count,
            "data": raw
        }));
    }
    let file = json!({
        "available": true,
        "source": "TempData.SingleModeData.IdleSingleModeReservedRaceInfoEditing",
        "selected_deck_num": selected_deck,
        "agendas": details
    });
    Ok((agendas, selected_deck, file))
}

/// Loads a saved agenda into the open confirmation dialog. Goes through the game's own update and
/// change handlers, in their order, so that the dialog and the temporary career data agree.
pub(super) unsafe fn load_agenda_live(deck_num: i32) -> Result<(), String> {
    let context = current_context()?;
    if context.reserved_race_info.is_null() {
        return Err("Independent Training agenda data is not initialized".to_owned());
    }
    let (dialog, view_model) = active_select_mode_dialog(&context)?.ok_or_else(|| {
        "open the game's Independent Training confirmation dialog before loading an agenda"
            .to_owned()
    })?;
    let idle_tab = read_ptr(dialog, IDLE_TAB_OFFSET);
    if idle_tab.is_null() {
        return Err("Independent Training confirmation tab is unavailable".to_owned());
    }
    crate::telemetry::debug_log(&format!(
        "[screen][final][agenda] begin load: deck_num={deck_num}, dialog={:#x}, view_model={:#x}, reserved_info={:#x}",
        dialog as usize, view_model as usize, context.reserved_race_info as usize
    ));
    let decks = read_object_array(read_ptr(
        context.reserved_race_info,
        RESERVED_DECK_ARRAY_OFFSET,
    ))?;
    crate::telemetry::debug_log(&format!(
        "[screen][final][agenda] found {} saved agenda decks",
        decks.len()
    ));
    let selected = decks
        .into_iter()
        .find(|deck| !deck.is_null() && read_i32(*deck, DECK_NUM_OFFSET) == deck_num)
        .ok_or_else(|| format!("agenda {deck_num} was not found"))?;
    let agenda_races = read_ptr(selected, DECK_RACE_ARRAY_OFFSET);
    let race_list = read_object_array(agenda_races)?;
    let race_count = race_list.len();
    if race_count == 0 {
        crate::telemetry::debug_log(&format!(
            "[screen][final][agenda] selected agenda deck_num={deck_num} has no races"
        ));
    }
    let needs_default_confirm = read_i32(
        context.reserved_race_info,
        RESERVED_NEEDS_DEFAULT_CONFIRM_OFFSET,
    );
    let race_select_context = read_ptr(idle_tab, IDLE_RACE_SELECT_CONTEXT_OFFSET);
    if race_select_context.is_null() {
        return Err("Independent Training race reservation context is unavailable".to_owned());
    }
    let race_context_class = get_class(
        context.get_api,
        context.image,
        &CString::new("Gallop").unwrap(),
        "IdleSingleModeCharaRaceSelectContext",
    )?;
    let get_all_selected: unsafe extern "C" fn(*mut c_void, bool) -> *mut c_void =
        get_method(race_context_class, "GetAllSelectedRace", 1)
            .ok_or_else(|| "current scheduled race list getter unavailable".to_owned())?;
    let update_current_selection: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
        get_method(
            race_context_class,
            "UpdateCurrentSelectedReservedRaceInfo",
            2,
        )
        .ok_or_else(|| "game race schedule update method unavailable".to_owned())?;
    let get_context_reserved: GetObjectFn =
        get_method(race_context_class, "get_ReservedRaceInfo", 0)
            .ok_or_else(|| "race reservation context data getter unavailable".to_owned())?;
    let idle_tab_class = get_class(
        context.get_api,
        context.image,
        &CString::new("Gallop").unwrap(),
        "PartsSingleModeStartConfirmEntryIdleTabItem",
    )?;
    let update_race_reserve_preset: unsafe extern "C" fn(*mut c_void, *mut c_void) =
        get_method(idle_tab_class, "UpdateRaceReservePreset", 1)
            .ok_or_else(|| "game agenda display refresh method unavailable".to_owned())?;
    let current_races_before = get_all_selected(race_select_context, false);
    let current_count_before = read_object_array(current_races_before)?.len();
    let vm_class = context_class(&context)?;
    let on_change: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
        get_method(vm_class, "OnChangeReservedRaceInfo", 2)
            .ok_or_else(|| "agenda selection change handler unavailable".to_owned())?;
    let set_reserved: unsafe extern "C" fn(*mut c_void, *mut c_void) = get_method(
        context.single_mode_temp_class,
        "set_IdleSingleModeReservedRaceInfoEditing",
        1,
    )
    .ok_or_else(|| "agenda reservation data setter unavailable".to_owned())?;
    crate::telemetry::debug_log(&format!(
        "[screen][final][agenda] loading saved races into active schedule: deck_num={deck_num}, race_array={:#x}, race_count={race_count}, current_count_before={current_count_before}, needs_default_confirm={needs_default_confirm}, race_context={:#x}",
        agenda_races as usize, race_select_context as usize
    ));
    write_i32(
        context.reserved_race_info,
        RESERVED_DEFAULT_DECK_OFFSET,
        deck_num,
    );
    crate::telemetry::debug_log(&format!(
        "[screen][final][agenda] default deck field set to {}; invoking game change handler",
        read_i32(context.reserved_race_info, RESERVED_DEFAULT_DECK_OFFSET)
    ));

    update_current_selection(race_select_context, agenda_races, current_races_before);
    crate::telemetry::debug_log("[screen][final][agenda] active schedule update returned");
    let active_reserved_info = get_context_reserved(race_select_context);
    if active_reserved_info.is_null() {
        return Err("race reservation context returned null after loading agenda".to_owned());
    }
    let current_races_after = get_all_selected(race_select_context, false);
    let current_count_after = read_object_array(current_races_after)?.len();
    crate::telemetry::debug_log(&format!(
        "[screen][final][agenda] active schedule counts: before={current_count_before}, requested={race_count}, after={current_count_after}, reserved_info={:#x}",
        active_reserved_info as usize
    ));
    write_i32(active_reserved_info, RESERVED_DEFAULT_DECK_OFFSET, deck_num);
    on_change(view_model, active_reserved_info, current_races_after);
    crate::telemetry::debug_log(
        "[screen][final][agenda] ViewModel.OnChangeReservedRaceInfo returned",
    );
    set_reserved(context.single_mode_temp, active_reserved_info);
    crate::telemetry::debug_log(
        "[screen][final][agenda] reserved agenda info written back to SingleModeTempData",
    );
    crate::telemetry::debug_log(
        "[screen][final][agenda] updating the game's Scheduled agenda display",
    );
    update_race_reserve_preset(idle_tab, race_select_context);
    crate::telemetry::debug_log(
        "[screen][final][agenda] game Scheduled agenda display refresh returned",
    );
    refresh_idle_tab(&context)?;
    let selected_after = read_i32(active_reserved_info, RESERVED_DEFAULT_DECK_OFFSET);
    crate::telemetry::debug_log(&format!(
        "[screen][final][agenda] load finished: requested={deck_num}, stored={selected_after}, requested_races={race_count}, active_races={current_count_after}, needs_default_confirm={}",
        read_i32(active_reserved_info, RESERVED_NEEDS_DEFAULT_CONFIRM_OFFSET)
    ));
    if selected_after != deck_num {
        return Err(format!(
            "agenda selection did not persist: requested deck {deck_num}, game reports deck {selected_after}"
        ));
    }
    Ok(())
}

pub(super) unsafe fn race_pairs(array: *mut c_void) -> Result<Vec<(i32, i32)>, String> {
    Ok(read_object_array(array)?
        .into_iter()
        .filter(|race| !race.is_null())
        .map(|race| {
            (
                read_i32(race, RACE_YEAR_OFFSET),
                read_i32(race, RACE_PROGRAM_OFFSET),
            )
        })
        .collect())
}

pub(super) unsafe fn active_race_pairs(context: &RuntimeContext) -> Result<Vec<(i32, i32)>, String> {
    if let Some((_, view_model)) = active_select_mode_dialog(context)? {
        let get_start: Option<GetObjectFn> =
            get_method(context_class(context)?, "get_IdleSingleModeStartInfo", 0);
        if let Some(get_start) = get_start {
            let start = get_start(view_model);
            if !start.is_null() {
                return race_pairs(read_ptr(start, START_RACE_ARRAY_OFFSET));
            }
        }
    }
    if context.idle_start_info.is_null() {
        return Ok(Vec::new());
    }
    race_pairs(read_ptr(context.idle_start_info, START_RACE_ARRAY_OFFSET))
}

pub(super) unsafe fn reserved_race_class(context: &RuntimeContext) -> Result<*mut c_void, String> {
    let namespace = CString::new("Gallop").unwrap();
    for image_name in ["umamusume.Http", "umamusume.Http.dll"] {
        if let Ok(image) = get_assembly_image(context.get_api, image_name) {
            if let Ok(class) =
                get_class(context.get_api, image, &namespace, "SingleModeReservedRace")
            {
                return Ok(class);
            }
        }
    }
    if let Ok(class) = get_class(
        context.get_api,
        context.image,
        &namespace,
        "SingleModeReservedRace",
    ) {
        return Ok(class);
    }
    let object_get_class: GetObjectClassFn =
        load_api_with_symbol(context.get_api, "il2cpp_object_get_class")
            .ok_or_else(|| "IL2CPP object class API unavailable".to_owned())?;
    for deck in read_object_array(read_ptr(
        context.reserved_race_info,
        RESERVED_DECK_ARRAY_OFFSET,
    ))? {
        if deck.is_null() {
            continue;
        }
        if let Some(race) = read_object_array(read_ptr(deck, DECK_RACE_ARRAY_OFFSET))?
            .into_iter()
            .find(|race| !race.is_null())
        {
            return Ok(object_get_class(race));
        }
    }
    Err("game race reservation class is unavailable".to_owned())
}

pub(super) unsafe fn new_race_array(
    context: &RuntimeContext,
    races: &[(i32, i32)],
) -> Result<*mut c_void, String> {
    let race_class = reserved_race_class(context)?;
    let object_new: ObjectNewFn = load_api(context.get_api, "il2cpp_object_new")
        .ok_or_else(|| "IL2CPP object API unavailable".to_owned())?;
    let object_init: ObjectInitFn = load_api(context.get_api, "il2cpp_runtime_object_init")
        .ok_or_else(|| "IL2CPP object initializer unavailable".to_owned())?;
    let array_new: ArrayNewFn = load_api_with_symbol(context.get_api, "il2cpp_array_new")
        .ok_or_else(|| "IL2CPP array allocator unavailable".to_owned())?;
    let set_field: GcWriteBarrierSetFieldFn =
        load_api_with_symbol(context.get_api, "il2cpp_gc_wbarrier_set_field")
            .ok_or_else(|| "IL2CPP GC write barrier unavailable".to_owned())?;
    let array = array_new(race_class, races.len());
    if array.is_null() {
        return Err("could not allocate the agenda race list".to_owned());
    }
    for (index, &(year, program_id)) in races.iter().enumerate() {
        let race = object_new(race_class);
        if race.is_null() {
            return Err("could not allocate an agenda race".to_owned());
        }
        object_init(race);
        write_i32(race, RACE_YEAR_OFFSET, year);
        write_i32(race, RACE_PROGRAM_OFFSET, program_id);
        let slot = (array as *mut u8)
            .add(0x20 + index * std::mem::size_of::<*mut c_void>())
            .cast::<*mut c_void>();
        set_field(array, slot, race);
    }
    Ok(array)
}

pub(super) unsafe fn set_agenda_races_live() -> Result<(), String> {
    let races = std::mem::take(
        &mut *PENDING_AGENDA_RACES
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .map_err(|_| "agenda race queue lock failed".to_owned())?,
    );
    if races.is_empty() {
        return Err("queued agenda races were missing".to_owned());
    }
    let context = current_context()?;
    if context.reserved_race_info.is_null() {
        return Err("Independent Training agenda data is not initialized".to_owned());
    }
    let (dialog, view_model) = active_select_mode_dialog(&context)?.ok_or_else(|| {
        "open the game's Independent Training confirmation dialog before setting an agenda"
            .to_owned()
    })?;
    let idle_tab = read_ptr(dialog, IDLE_TAB_OFFSET);
    if idle_tab.is_null() {
        return Err("Independent Training confirmation tab is unavailable".to_owned());
    }
    let race_select_context = read_ptr(idle_tab, IDLE_RACE_SELECT_CONTEXT_OFFSET);
    if race_select_context.is_null() {
        return Err("Independent Training race reservation context is unavailable".to_owned());
    }
    let race_context_class = get_class(
        context.get_api,
        context.image,
        &CString::new("Gallop").unwrap(),
        "IdleSingleModeCharaRaceSelectContext",
    )?;
    let get_all_selected: unsafe extern "C" fn(*mut c_void, bool) -> *mut c_void =
        get_method(race_context_class, "GetAllSelectedRace", 1)
            .ok_or_else(|| "current scheduled race list getter unavailable".to_owned())?;
    let update_current_selection: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
        get_method(
            race_context_class,
            "UpdateCurrentSelectedReservedRaceInfo",
            2,
        )
        .ok_or_else(|| "game race schedule update method unavailable".to_owned())?;
    let get_context_reserved: GetObjectFn =
        get_method(race_context_class, "get_ReservedRaceInfo", 0)
            .ok_or_else(|| "race reservation context data getter unavailable".to_owned())?;
    let idle_tab_class = get_class(
        context.get_api,
        context.image,
        &CString::new("Gallop").unwrap(),
        "PartsSingleModeStartConfirmEntryIdleTabItem",
    )?;
    let update_race_reserve_preset: unsafe extern "C" fn(*mut c_void, *mut c_void) =
        get_method(idle_tab_class, "UpdateRaceReservePreset", 1)
            .ok_or_else(|| "game agenda display refresh method unavailable".to_owned())?;
    let on_change: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
        get_method(context_class(&context)?, "OnChangeReservedRaceInfo", 2)
            .ok_or_else(|| "agenda selection change handler unavailable".to_owned())?;
    let set_reserved: unsafe extern "C" fn(*mut c_void, *mut c_void) = get_method(
        context.single_mode_temp_class,
        "set_IdleSingleModeReservedRaceInfoEditing",
        1,
    )
    .ok_or_else(|| "agenda reservation data setter unavailable".to_owned())?;

    let add = new_race_array(&context, &races)?;
    let current_before = get_all_selected(race_select_context, false);
    crate::telemetry::debug_log(&format!(
        "[screen][final][agenda] control agenda: requested={}, current_before={}",
        races.len(),
        read_object_array(current_before)?.len()
    ));

    update_current_selection(race_select_context, add, current_before);
    let active_reserved_info = get_context_reserved(race_select_context);
    if active_reserved_info.is_null() {
        return Err("race reservation context returned null after setting the agenda".to_owned());
    }
    let current_after = get_all_selected(race_select_context, false);
    on_change(view_model, active_reserved_info, current_after);
    set_reserved(context.single_mode_temp, active_reserved_info);
    update_race_reserve_preset(idle_tab, race_select_context);
    refresh_idle_tab(&context)?;

    let after: std::collections::HashSet<(i32, i32)> =
        race_pairs(current_after)?.into_iter().collect();
    let missing: Vec<String> = races
        .iter()
        .filter(|race| !after.contains(race))
        .map(|(year, program_id)| format!("{year}:{program_id}"))
        .collect();
    crate::telemetry::debug_log(&format!(
        "[screen][final][agenda] control agenda set: requested={}, active={}, missing={missing:?}",
        races.len(),
        after.len()
    ));
    if !missing.is_empty() {
        return Err(format!(
            "the game did not keep {} agenda race(s) (year:program): {}",
            missing.len(),
            missing.join(", ")
        ));
    }
    Ok(())
}
