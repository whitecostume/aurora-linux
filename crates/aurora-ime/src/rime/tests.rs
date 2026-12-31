use super::*;

#[test]
fn renders_sogou_habits_shuangpin_and_octagram_lm_yaml() {
    let habits = SogouHabits {
        schema: RimeSchema::DoublePinyinFlypy,
        page_size: 7,
        ..Default::default()
    };
    let def = habits.render_default_custom_yaml();
    assert!(def.contains("- schema: double_pinyin_flypy"));
    assert!(def.contains("- schema: rime_ice"));
    assert!(def.contains("- schema: double_pinyin\n"));
    assert!(def.contains("- schema: double_pinyin_mspy"));
    assert!(def.contains("- schema: double_pinyin_abc"));
    assert!(def.contains("menu/page_size: 7"));
    assert!(def.contains("Shift_L: commit_code"));
    assert!(def.contains("editor/bindings/Return: commit_raw_input"));
    assert!(def.contains("editor/bindings/KP_Enter: commit_raw_input"));
    assert!(!def.contains("accept: Return, send: Escape"));
    assert!(def.contains("accept: Page_Up, send: Page_Up"));
    assert!(def.contains("accept: Page_Down, send: Page_Down"));
    assert!(def.contains("accept: Up, send: Up"));
    assert!(def.contains("accept: Down, send: Down"));

    let schema_lm = habits.render_schema_custom_yaml(true);
    assert!(schema_lm.contains("grammar/language: wanxiang-lts-zh-hans"));
    assert!(schema_lm.contains("melt_eng/initial_quality"));
    assert!(!schema_lm.contains("speller/algebra/+:"));
    assert!(!schema_lm.contains("punctuator/half_shape"));

    let schema_no_lm = habits.render_schema_custom_yaml(false);
    assert!(!schema_no_lm.contains("grammar/language:"));
}

#[test]
fn default_changes_leave_schema_overlays_untouched_and_revert_to_prebuilt() {
    let base = env::temp_dir().join(format!("aurora-rime-apply-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let user_dir = base.join("user");
    let prebuilt = base.join("prebuilt");
    fs::create_dir_all(&user_dir).unwrap();
    fs::create_dir_all(&prebuilt).unwrap();
    fs::write(prebuilt.join("default.yaml"), "prebuilt").unwrap();
    fs::write(prebuilt.join("rime_ice.table.bin"), "prebuilt").unwrap();

    // Changing Shift_L or schema order writes only default.custom.yaml.
    let mut habits = SogouHabits {
        shift_single_tap_switch: false,
        ..Default::default()
    };
    habits
        .apply_default_to_dir(&user_dir, &prebuilt, true)
        .unwrap();
    assert!(user_dir.join("default.custom.yaml").is_file());
    for schema in RimeSchema::ALL {
        assert!(
            !user_dir
                .join(format!("{}.custom.yaml", schema.schema_id()))
                .exists()
        );
    }

    // Reverting Shift_L removes default.custom.yaml so prebuilt data is reused.
    habits.shift_single_tap_switch = true;
    habits
        .apply_default_to_dir(&user_dir, &prebuilt, true)
        .unwrap();
    assert!(!user_dir.join("default.custom.yaml").exists());

    // Disabling the offline LM writes only the active schema overlay, not all 5.
    habits.offline_lm_enabled = false;
    habits
        .apply_schema_to_dir(&user_dir, &prebuilt, true)
        .unwrap();
    assert!(user_dir.join("rime_ice.custom.yaml").is_file());
    assert!(!user_dir.join("double_pinyin_flypy.custom.yaml").exists());
    assert!(!user_dir.join("default.custom.yaml").exists());

    // Switching active schema while schema habits are customized syncs that schema.
    habits.schema = RimeSchema::DoublePinyinFlypy;
    habits
        .apply_default_to_dir(&user_dir, &prebuilt, true)
        .unwrap();
    assert!(user_dir.join("default.custom.yaml").is_file());
    assert!(user_dir.join("double_pinyin_flypy.custom.yaml").is_file());
    assert!(!user_dir.join("double_pinyin_abc.custom.yaml").exists());

    // Restoring default schema habits cleans up user schema overlays.
    habits.offline_lm_enabled = true;
    habits
        .apply_schema_to_dir(&user_dir, &prebuilt, true)
        .unwrap();
    for schema in RimeSchema::ALL {
        assert!(
            !user_dir
                .join(format!("{}.custom.yaml", schema.schema_id()))
                .exists()
        );
    }

    let _ = fs::remove_dir_all(&base);
}
