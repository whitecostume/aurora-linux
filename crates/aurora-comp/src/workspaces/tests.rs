use super::*;

#[test]
fn removing_workspace_remaps_windows_and_outputs_per_b20_rules() {
    // Removing workspace 2 (index 1) moves its windows to 0 and shifts 2,3 -> 1,2.
    assert_eq!(remap_workspace_after_remove(0, 1), 0);
    assert_eq!(remap_workspace_after_remove(1, 1), 0);
    assert_eq!(remap_workspace_after_remove(2, 1), 1);
    assert_eq!(remap_workspace_after_remove(3, 1), 2);
    // Removing workspace 1 (index 0) keeps its windows on new index 0 and shifts 1.. -> 0..
    assert_eq!(remap_workspace_after_remove(0, 0), 0);
    assert_eq!(remap_workspace_after_remove(1, 0), 0);
    assert_eq!(remap_workspace_after_remove(2, 0), 1);
}

#[test]
fn workspace_reference_label_includes_name_only_when_present() {
    assert_eq!(format_ws_ref(0, ""), "01");
    assert_eq!(format_ws_ref(1, "Design"), "02 (Design)");
}
