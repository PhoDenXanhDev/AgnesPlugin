use super::*;

fn material(shader: &str, name: &str, renderer: &str) -> MaterialDump {
    MaterialDump {
        material: name.to_owned(),
        shader: shader.to_owned(),
        render_queue: 2000,
        keywords: vec![],
        renderers: vec![renderer.to_owned()],
        properties: vec![],
        textures: vec![],
    }
}

#[test]
fn texture_properties_are_recognised_by_name() {
    for name in [
        "_MainTex",
        "_TripleMaskMap",
        "_OptionMaskMap",
        "_ToonMap",
        "_ReflectionMask",
        "_EmissiveTex",
        "_ProjectionShadowMap",
        "_Lut2D",
    ] {
        assert!(is_texture_property(name), "{name}");
    }
    for name in [
        "_ToonStep",
        "_RimColor",
        "_UseOptionMaskMap",
        "_MainTex_ST",
        "_OutlineWidth",
        "_CharaColor",
    ] {
        assert!(!is_texture_property(name), "{name}");
    }
}

#[test]
fn query_matches_shader_material_or_renderer_case_insensitively() {
    let m = material("Gallop/Character/ToonFaceTSER", "chr1001_face", "M_Face");
    assert!(matches_query("", &m));
    assert!(matches_query("  ", &m));
    assert!(matches_query("toonface", &m));
    assert!(matches_query("CHR1001", &m));
    assert!(matches_query("m_face", &m));
    assert!(!matches_query("hair", &m));
}

#[test]
fn histogram_counts_and_sorts() {
    let list = vec![
        material("B", "1", "r"),
        material("A", "2", "r"),
        material("B", "3", "r"),
        material("C", "4", "r"),
        material("C", "5", "r"),
    ];
    assert_eq!(
        shader_histogram(&list),
        vec![
            ("B".to_owned(), 2),
            ("C".to_owned(), 2),
            ("A".to_owned(), 1)
        ]
    );
}

#[test]
fn vectors_drop_when_all_zero_or_non_finite() {
    assert_eq!(vector_if_nonzero([0.0, 0.0, 0.0, 0.0]), None);
    assert_eq!(vector_if_nonzero([f32::NAN, 0.0, 0.0, 0.0]), None);
    assert_eq!(
        vector_if_nonzero([0.0, 0.5, 0.0, 0.0]),
        Some([0.0, 0.5, 0.0, 0.0])
    );
    assert_eq!(finite(f32::INFINITY), 0.0);
}

#[test]
fn array_and_vector_reads_follow_il2cpp_layout() {
    let mut buf = vec![0u8; 0x20 + 16];
    buf[0x18..0x20].copy_from_slice(&2usize.to_le_bytes());
    buf[0x20..0x28].copy_from_slice(&0x1111usize.to_le_bytes());
    buf[0x28..0x30].copy_from_slice(&0x2222usize.to_le_bytes());
    unsafe {
        assert_eq!(array_len(buf.as_ptr()), 2);
        assert_eq!(array_item(buf.as_ptr(), 1) as usize, 0x2222);
        assert_eq!(array_len(std::ptr::null()), 0);
    }
    let mut obj = vec![0u8; 0x20];
    for (i, v) in [0.5f32, 1.0, f32::NAN, 2.0].iter().enumerate() {
        obj[0x10 + i * 4..0x14 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    assert_eq!(
        unsafe { read_f32x4(obj.as_ptr(), 0x10) },
        [0.5, 1.0, 0.0, 2.0]
    );
}

#[test]
fn global_values_record_only_while_armed() {
    *GLOBALS.lock().unwrap() = Some(HashMap::new());
    ARMED_UNTIL.store(0, Ordering::Relaxed);
    assert!(!armed());
    ARMED_UNTIL.store(now_millis() + 5_000, Ordering::Relaxed);
    assert!(armed());
    record_global(7, "float", [1.0, 0.0, 0.0, 0.0]);
    record_global(7, "float", [2.0, 0.0, 0.0, 0.0]);
    let map = GLOBALS.lock().unwrap();
    let map = map.as_ref().unwrap();
    assert_eq!(map.len(), 1);
    assert_eq!(map[&7].value[0], 2.0);
    ARMED_UNTIL.store(0, Ordering::Relaxed);
}
