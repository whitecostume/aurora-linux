use super::*;

#[test]
fn maps_every_cursor_hint_to_the_matching_wayland_shape() {
    assert_eq!(to_protocol_shape(CursorHint::Default), Shape::Default);
    assert_eq!(to_protocol_shape(CursorHint::Pointer), Shape::Pointer);
    assert_eq!(to_protocol_shape(CursorHint::Text), Shape::Text);
    assert_eq!(to_protocol_shape(CursorHint::EwResize), Shape::EwResize);
    assert_eq!(to_protocol_shape(CursorHint::NsResize), Shape::NsResize);
    assert_eq!(to_protocol_shape(CursorHint::NwseResize), Shape::NwseResize);
    assert_eq!(to_protocol_shape(CursorHint::NeswResize), Shape::NeswResize);
}

#[test]
fn client_tracks_hint_transitions_and_resets_on_leave() {
    let mut client = CursorShapeClient::default();
    assert_eq!(client.current(), CursorHint::Default);
    client.on_enter(42, CursorHint::Pointer);
    assert_eq!(client.current(), CursorHint::Pointer);
    client.set(CursorHint::Text);
    assert_eq!(client.current(), CursorHint::Text);
    client.on_leave();
    assert_eq!(client.current(), CursorHint::Default);
}
