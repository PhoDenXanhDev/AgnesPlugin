use super::*;

fn test_map(starts: &[usize]) -> MethodMap {
    let mut by_code = HashMap::new();
    for (i, s) in starts.iter().enumerate() {
        by_code.insert(*s, vec![0x1000 + i]);
    }
    MethodMap {
        starts: starts.to_vec(),
        by_code,
        methods: HashSet::new(),
        classes: HashSet::new(),
        string_class: 0,
        by_handle: HashMap::new(),
        handle_base: 0,
        handle_stride: 0,
        special: HashMap::new(),
    }
}

#[test]
fn method_end_is_next_start() {
    let m = test_map(&[0x100, 0x180, 0x400]);
    assert_eq!(m.end_of(0x100), 0x180);
    assert_eq!(m.end_of(0x180), 0x400);
    assert_eq!(m.end_of(0x400), 0x400 + MAX_METHOD_BYTES);
    assert_eq!(m.method_at(0x180), Some(0x1001));
    assert_eq!(m.method_at(0x181), None);
}

#[test]
fn cold_method_def_slot_decodes_through_handles() {
    let mut m = test_map(&[0x100]);
    m.handle_base = 0x5000_0000;
    m.handle_stride = 36;
    m.by_handle.insert(0x5000_0000 + 7 * 36, 0xABCD);
    let encoded = ((USAGE_METHOD_DEF << 29) | (7 << 1) | 1) as usize;
    assert_eq!(m.decode_method_def(encoded), Some(0xABCD));

    assert_eq!(
        m.decode_method_def(((1u32 << 29) | (7 << 1) | 1) as usize),
        None
    );
    assert_eq!(m.decode_method_def(0x5000_0000), None);
    assert_eq!(gcd(72, 36 * 5), 36);
}

#[test]
fn effects_by_name() {
    assert_eq!(classify_effect("SceneManager", "ChangeView"), Some("view"));
    assert_eq!(classify_effect("UIManager", "GotoHomeHub"), Some("view"));
    assert_eq!(classify_effect("DG.Tweening.TweenExtensions", "Goto"), None);
    assert_eq!(
        classify_effect("TweenAnimationTimelineComponent", "Goto"),
        None
    );
    assert_eq!(
        classify_effect("SingleModeResultSequence", "GotoHomeHub"),
        Some("view")
    );
    assert_eq!(
        classify_effect("DialogSingleModeResultUpdateRankScoreRanking", "Open"),
        Some("dialog_open")
    );
    assert_eq!(
        classify_effect("DialogManager", "PushDialog"),
        Some("dialog_open")
    );
    assert_eq!(
        classify_effect("DialogCommon", "Close"),
        Some("dialog_close")
    );
    assert_eq!(
        classify_effect("SingleModeFinishRequest", "Send"),
        Some("request")
    );
    assert_eq!(
        classify_effect("SingleModeResultSequence", "NextStep"),
        Some("sequence")
    );
    assert_eq!(classify_effect("ButtonCommon", "SetOnClick"), None);
}

fn place(code: &[u8], tail: &[(usize, &[u8])]) -> (Vec<u64>, usize) {
    let mut words = vec![0xCCCC_CCCC_CCCC_CCCCu64; 32];
    let base = words.as_mut_ptr() as *mut u8;
    unsafe {
        std::ptr::copy_nonoverlapping(code.as_ptr(), base, code.len());
        for (off, bytes) in tail {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), base.add(*off), bytes.len());
        }
    }
    let start = base as usize;
    (words, start)
}

#[test]
fn analysis_finds_call_with_field_and_constant_args() {
    let code: [u8; 18] = [
        0x48, 0x89, 0xCB,
        0x48, 0x8B, 0x4B, 0x40,
        0xBA, 0x15, 0x05, 0x00, 0x00,
        0xE8, 0x0F, 0x00, 0x00, 0x00,
        0xC3,
    ];
    let (words, a_start) = place(&code, &[(32, &[0xC3])]);
    let b_start = a_start + 32;
    let map = test_map(&[a_start, b_start]);
    let a = analyze(&map, a_start);
    assert_eq!(a.calls.len(), 1);
    assert_eq!(a.calls[0].callee, b_start);
    assert_eq!(
        a.calls[0].args,
        [
            Origin::Field(0x40),
            Origin::Imm(1301),
            Origin::Param(2),
            Origin::Param(3)
        ]
    );
    assert_eq!((a.indirect, a.unknown_direct), (0, 0));
    drop(words);
}

#[test]
fn delegate_ctor_then_set_on_click_and_store_are_tracked() {
    let mut words = vec![0xCCCC_CCCC_CCCC_CCCCu64; 32];
    let base = words.as_mut_ptr() as *mut u8;
    let a_start = base as usize;
    let ctor = a_start + 128;
    let setter = a_start + 160;
    let alloc = a_start + 192;
    let slot = a_start + 224;
    let handler_mi = 0x7777usize;
    let mut code: Vec<u8> = Vec::new();
    let rel =
        |from_next: usize, to: usize| ((to as i64 - from_next as i64) as i32).to_le_bytes();
    code.extend([0x48, 0x89, 0xCB]);
    let next = a_start + code.len() + 5;
    code.push(0xE8);
    code.extend(rel(next, alloc));
    code.extend([0x48, 0x89, 0xC7]);
    code.extend([0x48, 0x89, 0xC1]);
    code.extend([0x48, 0x89, 0xDA]);
    let next = a_start + code.len() + 7;
    code.extend([0x4C, 0x8B, 0x05]);
    code.extend(rel(next, slot));
    let next = a_start + code.len() + 5;
    code.push(0xE8);
    code.extend(rel(next, ctor));
    code.extend([0x48, 0x8B, 0x4B, 0x40]);
    code.extend([0x48, 0x89, 0xFA]);
    let next = a_start + code.len() + 5;
    code.push(0xE8);
    code.extend(rel(next, setter));
    code.extend([0x48, 0x89, 0x7B, 0x48]);
    code.push(0xC3);
    assert!(code.len() < 128);
    unsafe {
        std::ptr::copy_nonoverlapping(code.as_ptr(), base, code.len());
        *base.add(128) = 0xC3;
        *base.add(160) = 0xC3;
        *base.add(192) = 0xC3;
        std::ptr::write_unaligned(base.add(224) as *mut usize, handler_mi);
    }
    let mut map = test_map(&[a_start, ctor, setter, alloc + 1]);
    map.by_code.remove(&(alloc + 1));
    map.starts = vec![a_start, ctor, setter, alloc];
    map.methods.insert(handler_mi);
    map.special.insert(ctor, KIND_DELEGATE_CTOR);
    map.special.insert(setter, KIND_SETTER);
    let a = unsafe { analyze_uncached(&map, a_start) };
    let set = a
        .calls
        .iter()
        .find(|c| c.callee == setter)
        .expect("calls setter");
    assert_eq!(set.args[0], Origin::Field(0x40));
    assert_eq!(set.args[1], Origin::Delegate(handler_mi));
    assert_eq!(a.stores.len(), 1);
    assert_eq!(
        (a.stores[0].base, a.stores[0].off, a.stores[0].value),
        (Origin::This, 0x48, Origin::Delegate(handler_mi))
    );
    drop(words);
}

#[test]
fn generic_delegate_ctor_and_table_add_are_kept() {
    let mut words = vec![0xCCCC_CCCC_CCCC_CCCCu64; 32];
    let base = words.as_mut_ptr() as *mut u8;
    let a_start = base as usize;
    let ctor = a_start + 128;
    let add = a_start + 160;
    let alloc = a_start + 192;
    let slot = a_start + 224;
    let handler_mi = 0x8888usize;
    let rel =
        |from_next: usize, to: usize| ((to as i64 - from_next as i64) as i32).to_le_bytes();
    let mut code: Vec<u8> = Vec::new();
    code.extend([0x48, 0x89, 0xCB]);
    let next = a_start + code.len() + 5;
    code.push(0xE8);
    code.extend(rel(next, alloc));
    code.extend([0x48, 0x89, 0xC7]);
    code.extend([0x48, 0x89, 0xC1]);
    code.extend([0x48, 0x89, 0xDA]);
    let next = a_start + code.len() + 7;
    code.extend([0x4C, 0x8B, 0x05]);
    code.extend(rel(next, slot));
    let next = a_start + code.len() + 5;
    code.push(0xE8);
    code.extend(rel(next, ctor));
    code.extend([0x48, 0x8B, 0x4B, 0x28]);
    code.extend([0xBA, 0x07, 0x00, 0x00, 0x00]);
    code.extend([0x49, 0x89, 0xF8]);
    let next = a_start + code.len() + 5;
    code.push(0xE8);
    code.extend(rel(next, add));
    code.push(0xC3);
    assert!(code.len() < 128);
    unsafe {
        std::ptr::copy_nonoverlapping(code.as_ptr(), base, code.len());
        *base.add(128) = 0xC3;
        *base.add(160) = 0xC3;
        *base.add(192) = 0xC3;
        std::ptr::write_unaligned(base.add(224) as *mut usize, handler_mi);
    }
    let mut map = test_map(&[a_start]);
    map.starts = vec![a_start, ctor, add, alloc];
    map.methods.insert(handler_mi);
    let a = unsafe { analyze_uncached(&map, a_start) };
    assert!(a
        .other_calls
        .iter()
        .any(|args| args[0] == Origin::Field(0x28)
            && args[1] == Origin::Imm(7)
            && args[2] == Origin::Delegate(handler_mi)));
    drop(words);
}

#[test]
fn register_index_covers_sub_registers() {
    assert_eq!(gpr_index(Register::RCX), Some(RCX));
    assert_eq!(gpr_index(Register::ECX), Some(RCX));
    assert_eq!(gpr_index(Register::R8D), Some(R8));
    assert_eq!(gpr_index(Register::R9), Some(R9));
    assert_eq!(gpr_index(Register::XMM0), None);
    assert_eq!(gpr_index(Register::None), None);
}
