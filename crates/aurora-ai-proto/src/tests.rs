use super::*;

#[test]
fn request_and_response_wire_tags_round_trip() {
    let requests = [
        AiRequest::Plan {
            prompt: "open editor".into(),
        },
        AiRequest::Execute {
            plan_id: "ai-1".into(),
            nonce: "nonce-1".into(),
        },
        AiRequest::Undo {
            plan_id: "ai-1".into(),
        },
        AiRequest::Cancel {
            plan_id: "ai-1".into(),
        },
        AiRequest::History { limit: 10 },
    ];
    for req in requests {
        let encoded = serde_json::to_string(&req).unwrap();
        let decoded: AiRequest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, req);
    }

    let plan = AiPlan {
        id: "ai-1".into(),
        prompt: "switch to light theme".into(),
        summary: "Turn off dark theme".into(),
        actions: vec![
            AiAction::ToggleSetting {
                key: SettingKey::Dark,
                value: false,
            },
            AiAction::Display {
                action: DisplayAction::EnableSecond,
            },
            AiAction::Screenshot {
                mode: ScreenshotMode::Full,
                annotate: false,
            },
        ],
        steps: vec![AiPlanStep {
            label: "Turn off dark theme".into(),
            scope: "Write settings".into(),
            icon: "sliders".into(),
        }],
        writes: vec![PathBuf::from("/tmp/example")],
        network: false,
        undo: Some("Undo".into()),
        created: 123,
    };
    let responses = [
        AiResponse::Plan {
            plan,
            nonce: "n1".into(),
        },
        AiResponse::Started {
            plan_id: "ai-1".into(),
            total: 3,
        },
        AiResponse::Progress {
            plan_id: "ai-1".into(),
            done: 1,
            total: 3,
            detail: "step 1".into(),
        },
        AiResponse::Done {
            plan_id: "ai-1".into(),
            summary: "Done".into(),
            undo: Some("Undo".into()),
        },
        AiResponse::Cancelled {
            plan_id: "ai-1".into(),
            detail: "Cancelled".into(),
        },
        AiResponse::Undone {
            plan_id: "ai-1".into(),
            detail: "Restored".into(),
        },
        AiResponse::Error {
            plan_id: Some("ai-1".into()),
            message: "denied".into(),
        },
        AiResponse::History {
            entries: vec![AiHistoryEntry {
                plan_id: "ai-1".into(),
                summary: "Done".into(),
                status: "done".into(),
                detail: "ok".into(),
                time: 123,
            }],
        },
    ];
    for resp in responses {
        let encoded = serde_json::to_string(&resp).unwrap();
        let decoded: AiResponse = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, resp);
    }
}
