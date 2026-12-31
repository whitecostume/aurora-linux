use super::*;

#[test]
fn action_atom_mapping_round_trips_copy_move_ask() {
    let atoms = Atoms {
        xdnd_aware: 1,
        xdnd_enter: 2,
        xdnd_position: 3,
        xdnd_status: 4,
        xdnd_leave: 5,
        xdnd_drop: 6,
        xdnd_finished: 7,
        xdnd_type_list: 8,
        xdnd_selection: 9,
        xdnd_action_copy: 10,
        xdnd_action_move: 11,
        xdnd_action_link: 12,
        xdnd_action_ask: 13,
        xdnd_action_private: 14,
        targets: 15,
        uri_list: 16,
        text_plain: 17,
        text_plain_utf8: 18,
        utf8_string: 19,
        string: 20,
        data_prop: 21,
        incr: 22,
    };
    assert_eq!(
        atoms.atom_to_dnd_action(atoms.xdnd_action_copy),
        DndAction::Copy
    );
    assert_eq!(
        atoms.atom_to_dnd_action(atoms.xdnd_action_move),
        DndAction::Move
    );
    assert_eq!(
        atoms.atom_to_dnd_action(atoms.xdnd_action_ask),
        DndAction::Ask
    );
    assert_eq!(atoms.atom_to_dnd_action(0), DndAction::empty());
    assert_eq!(
        atoms.dnd_action_to_atom(DndAction::Move),
        atoms.xdnd_action_move
    );
    assert_eq!(
        atoms.dnd_action_to_atom(DndAction::Copy),
        atoms.xdnd_action_copy
    );
}
