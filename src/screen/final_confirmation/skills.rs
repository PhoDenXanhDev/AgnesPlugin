//! Priority skills on the final confirmation screen: read, add and open the picker.

use super::*;

pub(super) const MAX_PRIORITY_SKILLS: usize = 10;

pub(super) const IDLE_PRIORITY_SKILL_ARRAY_OFFSET: usize = 0x18;

pub(super) const PRIORITY_OFFSET: usize = 0x10;

pub(super) const SKILL_ID_OFFSET: usize = 0x14;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct PrioritizedSkillChoice {
    pub skill_id: i32,
    pub priority: i32,
    pub name: String,
}

pub(crate) fn request_skill_add(skill_id: i32) -> Result<(), String> {
    ensure_ui_and_step()?;
    if skill_id <= 0 {
        return Err("skill ID must be positive".to_owned());
    }
    queue_action(PendingAction::AddSkill(skill_id))
}

pub(crate) fn request_skill_picker() -> Result<(), String> {
    ensure_ui_and_step()?;
    queue_action(PendingAction::OpenSkillPicker)
}

pub(super) unsafe fn read_priority_skills(
    idle_start_info: *mut c_void,
    get_api: GetApiFn,
) -> Result<Vec<PrioritizedSkillChoice>, String> {
    let array = read_ptr(idle_start_info, IDLE_PRIORITY_SKILL_ARRAY_OFFSET);
    let items = read_object_array(array)?;
    Ok(items
        .into_iter()
        .filter(|item| !item.is_null())
        .map(|item| {
            let skill_id = read_i32(item, SKILL_ID_OFFSET);
            let priority = read_i32(item, PRIORITY_OFFSET);
            let name = skill_name(skill_id, get_api)
                .unwrap_or_else(|_| format!("Skill name unavailable ({skill_id})"));
            PrioritizedSkillChoice {
                skill_id,
                priority,
                name,
            }
        })
        .collect())
}

/// Adds a priority skill on the open final confirmation dialog through the game's own UI.
pub(super) unsafe fn add_skill_live(skill_id: i32) -> Result<(), String> {
    let context = current_context()?;
    if context.idle_start_info.is_null() {
        return Err("Independent Training data is not initialized; open its mode in Final Confirmation first".to_owned());
    }
    let name = skill_name(skill_id, context.get_api)?;
    let old_array = read_ptr(context.idle_start_info, IDLE_PRIORITY_SKILL_ARRAY_OFFSET);
    let old_items = read_object_array(old_array)?;
    let active_dialog = active_select_mode_dialog(&context)?;
    let active_idle_tab = active_dialog
        .as_ref()
        .map(|(dialog, _)| read_ptr(*dialog, IDLE_TAB_OFFSET))
        .filter(|tab| !tab.is_null());
    let live_skill_ids = if let Some(idle_tab) = active_idle_tab {
        read_i32_list(read_ptr(idle_tab, 0xa0))?
    } else {
        Vec::new()
    };
    let current_count = if active_idle_tab.is_some() {
        live_skill_ids.len()
    } else {
        old_items.len()
    };
    if current_count >= MAX_PRIORITY_SKILLS {
        return Err(format!(
            "Prioritized skill list is full (maximum {MAX_PRIORITY_SKILLS})"
        ));
    }
    for item in &old_items {
        if !item.is_null() && read_i32(*item, SKILL_ID_OFFSET) == skill_id {
            return Err(format!("skill {name} is already prioritized"));
        }
    }
    if live_skill_ids.contains(&skill_id) {
        return Err(format!("skill {name} is already prioritized"));
    }
    let Some((dialog, _view_model)) = active_dialog else {
        return Err(
            "open the game's Independent Training confirmation dialog before choosing a skill"
                .to_owned(),
        );
    };
    let idle_tab = read_ptr(dialog, IDLE_TAB_OFFSET);
    if idle_tab.is_null() {
        return Err("Independent Training confirmation tab is unavailable".to_owned());
    }
    let idle_tab_class = get_class(
        context.get_api,
        context.image,
        &CString::new("Gallop").unwrap(),
        "PartsSingleModeStartConfirmEntryIdleTabItem",
    )?;
    let change_target_skill: unsafe extern "C" fn(*mut c_void, i32, i32) =
        get_method(idle_tab_class, "ChangeTargetSkillId", 2)
            .ok_or_else(|| "game Prioritized skill list change method unavailable".to_owned())?;
    crate::telemetry::debug_log(&format!(
        "[screen][final][skill] applying game tab change: skill_id={skill_id}, model_count={}, tab_count={}",
        old_items.len(), live_skill_ids.len()
    ));
    change_target_skill(idle_tab, skill_id, 0);
    let rebuild: unsafe extern "C" fn(*mut c_void) =
        get_method(idle_tab_class, "CreateSelectedPreferenceList", 0).ok_or_else(|| {
            "game Prioritized skill display rebuild method unavailable".to_owned()
        })?;
    rebuild(idle_tab);
    let displayed_skill_ids = read_i32_list(read_ptr(idle_tab, 0xa0))?;
    let displayed = displayed_skill_ids.contains(&skill_id);
    crate::telemetry::debug_log(&format!(
        "[screen][final][skill] add result: displayed_count={}, added_skill_present={displayed}",
        displayed_skill_ids.len()
    ));
    if !displayed {
        return Err("game did not add the skill to the active Prioritized skill list".to_owned());
    }

    let int_image = get_assembly_image(context.get_api, "mscorlib")
        .or_else(|_| get_assembly_image(context.get_api, "System.Private.CoreLib"))?;
    let int_class = get_class(
        context.get_api,
        int_image,
        &CString::new("System").unwrap(),
        "Int32",
    )?;
    let array_new: ArrayNewFn = load_api_with_symbol(context.get_api, "il2cpp_array_new")
        .ok_or_else(|| "IL2CPP array allocator unavailable".to_owned())?;
    let id_array = array_new(int_class, displayed_skill_ids.len());
    if id_array.is_null() {
        return Err("could not allocate Prioritized skill ID list".to_owned());
    }
    for (index, id) in displayed_skill_ids.iter().enumerate() {
        ((id_array as *mut u8)
            .add(0x20 + index * std::mem::size_of::<i32>())
            .cast::<i32>())
        .write_unaligned(*id);
    }
    let view_model_class = context_class(&context)?;
    let persist_skill_ids: unsafe extern "C" fn(*mut c_void, *mut c_void) =
        get_method(view_model_class, "OnChangePreferenceSkillIdList", 1)
            .ok_or_else(|| "game Prioritized skill data update method unavailable".to_owned())?;
    crate::telemetry::debug_log(&format!(
        "[screen][final][skill] persisting {} IDs through ViewModel callback",
        displayed_skill_ids.len()
    ));
    persist_skill_ids(_view_model, id_array);

    let get_vm_start_info: GetObjectFn =
        get_method(view_model_class, "get_IdleSingleModeStartInfo", 0).ok_or_else(|| {
            "ViewModel Independent Training start data getter unavailable".to_owned()
        })?;
    let vm_start_info = get_vm_start_info(_view_model);
    if vm_start_info.is_null() {
        return Err("ViewModel returned null Independent Training start data".to_owned());
    }
    let set_temp_start_info: unsafe extern "C" fn(*mut c_void, *mut c_void) = get_method(
        context.single_mode_temp_class,
        "set_IdleSingleModeStartInfoEditing",
        1,
    )
    .ok_or_else(|| "Independent Training start data setter unavailable".to_owned())?;
    set_temp_start_info(context.single_mode_temp, vm_start_info);
    crate::telemetry::debug_log(&format!(
        "[screen][final][skill] ViewModel start info copied to SingleModeTempData: view_model_count={}, temp_count_before_refresh={}",
        read_object_array(read_ptr(vm_start_info, IDLE_PRIORITY_SKILL_ARRAY_OFFSET))?.len(),
        read_object_array(read_ptr(context.idle_start_info, IDLE_PRIORITY_SKILL_ARRAY_OFFSET))?.len()
    ));

    let get_temp_start_info: GetObjectFn = get_method(
        context.single_mode_temp_class,
        "get_IdleSingleModeStartInfoEditing",
        0,
    )
    .ok_or_else(|| {
        "Independent Training start data getter unavailable after skill save".to_owned()
    })?;
    let saved_start_info = get_temp_start_info(context.single_mode_temp);
    if saved_start_info.is_null() {
        return Err("game cleared Independent Training start data after skill save".to_owned());
    }
    let saved_items =
        read_object_array(read_ptr(saved_start_info, IDLE_PRIORITY_SKILL_ARRAY_OFFSET))?;
    let saved = saved_items
        .iter()
        .any(|item| !item.is_null() && read_i32(*item, SKILL_ID_OFFSET) == skill_id);
    crate::telemetry::debug_log(&format!(
        "[screen][final][skill] persisted result: count={}, added_skill_present={saved}",
        saved_items.len()
    ));
    if !saved {
        return Err(
            "game displayed the skill but did not persist it to Independent Training data"
                .to_owned(),
        );
    }
    crate::telemetry::debug_log(&format!(
        "[screen][final][skill] prioritized skill added, displayed, and persisted: skill_id={skill_id}, name={name}"
    ));
    Ok(())
}

pub(super) unsafe fn open_skill_picker_live() -> Result<(), String> {
    let context = current_context()?;
    if context.idle_start_info.is_null() {
        return Err(
            "Independent Training data is not initialized; open its mode in Final Confirmation first"
                .to_owned(),
        );
    }
    let Some((dialog, _)) = active_select_mode_dialog(&context)? else {
        return Err(
            "open the game's Independent Training confirmation dialog before choosing a skill"
                .to_owned(),
        );
    };
    let idle_tab = read_ptr(dialog, 0x48);
    if idle_tab.is_null() {
        return Err("Independent Training confirmation tab is unavailable".to_owned());
    }
    let current_items = read_object_array(read_ptr(
        context.idle_start_info,
        IDLE_PRIORITY_SKILL_ARRAY_OFFSET,
    ))?;
    let mut skill_ids = current_items
        .iter()
        .filter(|item| !item.is_null())
        .map(|item| read_i32(*item, SKILL_ID_OFFSET))
        .collect::<Vec<_>>();
    if skill_ids.len() >= MAX_PRIORITY_SKILLS {
        return Err(format!(
            "Prioritized skill list is full (maximum {MAX_PRIORITY_SKILLS})"
        ));
    }
    let int_image = get_assembly_image(context.get_api, "mscorlib")
        .or_else(|_| get_assembly_image(context.get_api, "System.Private.CoreLib"))?;
    let int_class = get_class(
        context.get_api,
        int_image,
        &CString::new("System").unwrap(),
        "Int32",
    )?;
    let array_new: ArrayNewFn = load_api_with_symbol(context.get_api, "il2cpp_array_new")
        .ok_or_else(|| "IL2CPP array allocator unavailable".to_owned())?;
    let id_array = array_new(int_class, skill_ids.len());
    if id_array.is_null() {
        return Err("could not allocate Prioritized skill ID list".to_owned());
    }
    for (index, id) in skill_ids.drain(..).enumerate() {
        ((id_array as *mut u8)
            .add(0x20 + index * std::mem::size_of::<i32>())
            .cast::<i32>())
        .write_unaligned(id);
    }
    let idle_tab_class = get_class(
        context.get_api,
        context.image,
        &CString::new("Gallop").unwrap(),
        "PartsSingleModeStartConfirmEntryIdleTabItem",
    )?;
    let open_picker: unsafe extern "C" fn(*mut c_void, i32, *mut c_void) =
        get_method(idle_tab_class, "OpenDialogSelectPreferenceSkill", 2)
            .ok_or_else(|| "game Prioritized skill picker is unavailable".to_owned())?;
    open_picker(idle_tab, 0, id_array);
    crate::telemetry::debug_log("[screen][final] opened the game's Prioritized skill picker");
    Ok(())
}

/// Finds the open select-mode dialog of the final confirmation screen.
pub(super) unsafe fn active_select_mode_dialog(
    context: &RuntimeContext,
) -> Result<Option<(*mut c_void, *mut c_void)>, String> {
    let namespace = CString::new("Gallop").unwrap();
    let manager_class = get_class(context.get_api, context.image, &namespace, "DialogManager")?;
    let get_front: GetFrontDialogFn = get_method(manager_class, "GetForeFrontDialog", 0)
        .ok_or_else(|| "front dialog getter unavailable".to_owned())?;
    let front_dialog = get_front();
    if front_dialog.is_null() {
        crate::telemetry::debug_log("[screen][final] no foreground game dialog");
        return Ok(None);
    }
    let object_get_class: GetObjectClassFn =
        load_api_with_symbol(context.get_api, "il2cpp_object_get_class")
            .ok_or_else(|| "IL2CPP object class API unavailable".to_owned())?;
    let select_mode_class = get_class(
        context.get_api,
        context.image,
        &namespace,
        "DialogSingleModeStartConfirmEntrySelectMode",
    )?;
    let front_class = object_get_class(front_dialog);
    let dialog = if front_class == select_mode_class {
        front_dialog
    } else {
        crate::telemetry::debug_log(
            "[screen][final] resolving confirmation content from front DialogCommonBase",
        );
        let dialog_data = read_ptr(front_dialog, 0x38);
        if dialog_data.is_null() {
            return Err("front dialog data is unavailable".to_owned());
        }
        let contents = read_ptr(dialog_data, 0x20);
        if contents.is_null() {
            return Err("front dialog contents are unavailable".to_owned());
        }
        let unity_image = get_assembly_image(context.get_api, "UnityEngine.CoreModule")?;
        let game_object_class = get_class(
            context.get_api,
            unity_image,
            &CString::new("UnityEngine").unwrap(),
            "GameObject",
        )?;
        let get_component: GetComponentInChildrenFn =
            get_method(game_object_class, "GetComponentInChildren", 2)
                .ok_or_else(|| "Unity GameObject component lookup is unavailable".to_owned())?;
        let class_get_type: ClassGetTypeFn =
            load_api_with_symbol(context.get_api, "il2cpp_class_get_type")
                .ok_or_else(|| "IL2CPP class type API unavailable".to_owned())?;
        let type_get_object: TypeGetObjectFn =
            load_api_with_symbol(context.get_api, "il2cpp_type_get_object")
                .ok_or_else(|| "IL2CPP reflection type API unavailable".to_owned())?;
        let select_mode_type = type_get_object(class_get_type(select_mode_class));
        if select_mode_type.is_null() {
            return Err("Final Confirmation component type is unavailable".to_owned());
        }
        let dialog = get_component(contents, select_mode_type, true);
        if dialog.is_null() {
            crate::telemetry::debug_log(
                "[screen][final] front dialog does not contain Final Confirmation",
            );
            return Ok(None);
        }
        if object_get_class(dialog) != select_mode_class {
            return Err("Final Confirmation component type did not match".to_owned());
        }
        crate::telemetry::debug_log("[screen][final] resolved Final Confirmation component");
        dialog
    };
    let view_model = read_ptr(dialog, 0xe0);
    if view_model.is_null() {
        return Err("Final Confirmation mode view model is unavailable".to_owned());
    }
    crate::telemetry::debug_log("[screen][final] resolved Final Confirmation view model");
    Ok(Some((dialog, view_model)))
}

pub(super) unsafe fn skill_name(skill_id: i32, get_api: GetApiFn) -> Result<String, String> {
    let image = trainees::get_game_image(get_api).map_err(str::to_owned)?;
    let namespace = CString::new("Gallop").unwrap();
    let manager_class = get_class(get_api, image, &namespace, "MasterDataManager")?;
    let singleton: SingletonFn = load_api(get_api, "il2cpp_get_singleton_like_instance")
        .ok_or_else(|| "master-data singleton API unavailable".to_owned())?;
    let manager = singleton(manager_class);
    if manager.is_null() {
        return Err("MasterDataManager instance unavailable".to_owned());
    }
    let get_master: GetObjectFn = get_method(manager_class, "get_masterSkillData", 0)
        .ok_or_else(|| "MasterSkillData getter unavailable".to_owned())?;
    let master = get_master(manager);
    if master.is_null() {
        return Err("MasterSkillData is not initialized".to_owned());
    }
    let master_class = get_class(get_api, image, &namespace, "MasterSkillData")?;
    let get_skill: GetSkillFn = get_method(master_class, "Get", 1)
        .ok_or_else(|| "master skill lookup unavailable".to_owned())?;
    let skill = get_skill(master, skill_id);
    if skill.is_null() {
        return Err(format!(
            "skill ID {skill_id} does not exist in MasterSkillData"
        ));
    }
    let skill_class = get_class(get_api, image, &namespace, "MasterSkillData/SkillData")?;
    let get_name: GetObjectFn = get_method(skill_class, "get_Name", 0)
        .ok_or_else(|| "skill name getter unavailable".to_owned())?;
    let name = managed_string(get_name(skill), get_api)?;
    if name.trim().is_empty() {
        return Err(format!("skill ID {skill_id} has no display name"));
    }
    Ok(name)
}
