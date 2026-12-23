use serde_json::{Value, json};
use tb_client::Client;
use tb_testkit::{DRAFTS, FakeConfig, FakeExtension, INBOX, PERSONAL_INBOX, TRASH, TestDaemon};

#[tokio::test]
async fn headers_default_hides_body_and_send_needs_permission() {
    let daemon = TestDaemon::with_policy(Some(
        r#"
[accounts.account1]
access = "full"
permissions = ["read"]
"#,
    ))
    .await
    .unwrap();
    let extension = FakeExtension::connect(daemon.extension_info(), FakeConfig::default())
        .await
        .unwrap();
    let client = Client::connect(daemon.info(), "policy test").await.unwrap();
    let header = client
        .request(
            "getMessage",
            json!({
                "messageId": "m3@example.com",
                "folderPath": PERSONAL_INBOX,
                "rawSource": true,
                "saveAttachments": true
            }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(header["subject"], "Invoice 2026-11");
    for field in ["body", "attachments", "rawSource", "recipients"] {
        assert!(header.get(field).is_none());
    }
    let calls = extension.calls();
    assert_eq!(calls[0].0, "getMessageHeaders");
    assert!(calls[0].1.get("saveAttachments").is_none());

    let err = client
        .request(
            "sendMail",
            json!({
                "from": "id1", "to": "a@example.com", "subject": "test", "body": "test"
            }),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(err.to_body().code, "permission_denied");
    assert_eq!(extension.calls().len(), 1);

    let full = client
        .request(
            "getMessage",
            json!({
                "messageId": "m1@example.com", "folderPath": INBOX
            }),
            None,
        )
        .await
        .unwrap();
    assert!(full["body"].is_string());
    let _ = client.request("status", Value::Null, None).await.unwrap();
}

#[tokio::test]
async fn off_accounts_cannot_be_queried_or_used_as_destinations() {
    let daemon = TestDaemon::with_policy(Some(
        r#"
[accounts.account1]
access = "full"
permissions = ["read", "move", "send"]
[accounts.account2]
access = "off"
permissions = ["read", "move", "send"]
"#,
    ))
    .await
    .unwrap();
    let extension = FakeExtension::connect(daemon.extension_info(), FakeConfig::default())
        .await
        .unwrap();
    let client = Client::connect(daemon.info(), "policy test").await.unwrap();
    for (op, params) in [
        (
            "getMessage",
            json!({"messageId": "m3@example.com", "folderPath": PERSONAL_INBOX,
            "accountId": "account1", "_scope": {"accounts": ["account2"]}}),
        ),
        (
            "updateMessage",
            json!({"messageId": "m1@example.com", "folderPath": INBOX, "moveTo": PERSONAL_INBOX}),
        ),
        (
            "sendMail",
            json!({"from": "me@home.example.net", "to": "a@example.com", "subject": "test", "body": "test"}),
        ),
    ] {
        let err = client.request(op, params, None).await.unwrap_err();
        assert_eq!(err.to_body().code, "permission_denied");
    }
    assert!(extension.calls().is_empty());
    let result = client
        .request(
            "searchMessages",
            json!({
                "query": "", "countOnly": true, "_scope": {"accounts": ["account2"]}
            }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(result["count"], 3);
    assert_eq!(
        extension.calls()[0].1["_scope"]["accounts"],
        json!(["account1"])
    );
}

#[tokio::test]
async fn streamed_mixed_reads_project_only_restricted_messages() {
    let daemon = TestDaemon::with_policy(Some(
        r#"
[accounts.account1]
access = "full"
permissions = ["read"]
"#,
    ))
    .await
    .unwrap();
    let extension = FakeExtension::connect(
        daemon.extension_info(),
        FakeConfig {
            stream_threshold: 25,
            chunk_size: 20,
            include_sensitive_batch_headers: true,
            ..FakeConfig::default()
        },
    )
    .await
    .unwrap();
    let client = Client::connect(daemon.info(), "policy test").await.unwrap();
    let results = client.request("getMessages", json!({"messages": [
        {"messageId": "m1@example.com", "folderPath": INBOX},
        {"messageId": "m3@example.com", "folderPath": PERSONAL_INBOX, "saveAttachments": true}
    ]}), None).await.unwrap();
    assert!(results[0]["body"].is_string());
    assert_eq!(
        results[1],
        json!({
            "id": "m3@example.com", "author": "Billing <billing@example.org>",
            "subject": "Invoice 2026-11", "folderPath": PERSONAL_INBOX,
            "date": "2026-11-16T08:15:00.000Z", "read": false, "flagged": false, "tags": []
        })
    );
    assert!(
        extension.calls()[0].1["messages"][1]
            .get("saveAttachments")
            .is_none()
    );
}

#[tokio::test]
async fn client_token_cannot_register_an_extension() {
    let daemon = TestDaemon::start().await.unwrap();
    assert!(
        FakeExtension::connect(daemon.info(), FakeConfig::default())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn undo_refuses_to_overwrite_a_later_change() {
    let (daemon, _extension) = TestDaemon::with_extension(FakeConfig::default())
        .await
        .unwrap();
    let client = Client::connect(daemon.info(), "undo test").await.unwrap();
    let id = "m1@example.com";
    let original = client
        .request(
            "updateMessage",
            json!({
                "messageId": id, "folderPath": INBOX, "read": true
            }),
            None,
        )
        .await
        .unwrap();
    client
        .request(
            "updateMessage",
            json!({
                "messageId": id, "folderPath": INBOX, "flagged": true
            }),
            None,
        )
        .await
        .unwrap();
    let err = client
        .request("undo", json!({"auditId": original["auditId"]}), None)
        .await
        .unwrap_err();
    assert_eq!(err.to_body().code, "conflict");
    let current = client
        .request(
            "getMessageHeaders",
            json!({
                "messageId": id, "folderPath": INBOX
            }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(current["read"], true);
    assert_eq!(current["flagged"], true);
    client
        .request(
            "updateMessage",
            json!({
                "messageId": id, "folderPath": INBOX, "flagged": false
            }),
            None,
        )
        .await
        .unwrap();
    client
        .request("undo", json!({"auditId": original["auditId"]}), None)
        .await
        .unwrap();
    let restored = client
        .request(
            "getMessageHeaders",
            json!({
                "messageId": id, "folderPath": INBOX
            }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(restored["read"], false);
}

#[tokio::test]
async fn moving_to_registered_trash_requires_trash_permission() {
    let daemon = TestDaemon::with_policy(Some(
        "[accounts.account1]\naccess = 'full'\npermissions = ['move']",
    ))
    .await
    .unwrap();
    let extension = FakeExtension::connect(daemon.extension_info(), FakeConfig::default())
        .await
        .unwrap();
    let client = Client::connect(daemon.info(), "policy test").await.unwrap();
    let err = client
        .request(
            "updateMessage",
            json!({
                "messageId": "m1@example.com", "folderPath": INBOX, "moveTo": tb_testkit::TRASH
            }),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(err.to_body().code, "permission_denied");
    assert!(extension.calls().is_empty());
}

#[tokio::test]
async fn undo_refuses_a_replacement_copy() {
    let (daemon, _extension) = TestDaemon::with_extension(FakeConfig::default())
        .await
        .unwrap();
    let client = Client::connect(daemon.info(), "undo test").await.unwrap();
    let id = "m1@example.com";
    let original = client
        .request(
            "updateMessage",
            json!({
                "messageId": id, "folderPath": INBOX, "moveTo": tb_testkit::TRASH
            }),
            None,
        )
        .await
        .unwrap();
    client
        .request(
            "updateMessage",
            json!({
                "messageId": id, "folderPath": tb_testkit::TRASH, "moveTo": tb_testkit::DRAFTS
            }),
            None,
        )
        .await
        .unwrap();
    client
        .request(
            "updateMessage",
            json!({
                "messageId": id, "folderPath": tb_testkit::DRAFTS, "copyTo": tb_testkit::TRASH
            }),
            None,
        )
        .await
        .unwrap();
    let err = client
        .request("undo", json!({"auditId": original["auditId"]}), None)
        .await
        .unwrap_err();
    assert_eq!(err.to_body().code, "conflict");
}

#[tokio::test]
async fn restricted_batches_keep_error_rows_in_place() {
    for batch_envelope in [false, true] {
        let daemon = TestDaemon::with_policy(Some(
            "[accounts.account1]\naccess = 'full'\npermissions = ['read']",
        ))
        .await
        .unwrap();
        let _extension = FakeExtension::connect(
            daemon.extension_info(),
            FakeConfig {
                batch_envelope,
                ..FakeConfig::default()
            },
        )
        .await
        .unwrap();
        let client = Client::connect(daemon.info(), "policy test").await.unwrap();
        let batch = client
            .request(
                "getMessages",
                json!({"messages": [
                    {"messageId": "missing@example.com", "folderPath": PERSONAL_INBOX},
                    {"messageId": "m1@example.com", "folderPath": INBOX}
                ]}),
                None,
            )
            .await
            .unwrap();
        let rows = if batch_envelope {
            assert_eq!(batch["requested"], 2);
            assert_eq!(batch["failed"], 1);
            &batch["messages"]
        } else {
            &batch
        };
        assert_eq!(rows.as_array().unwrap().len(), 2);
        assert!(rows[0].get("error").is_some());
        assert_eq!(rows[1]["id"], "m1@example.com");
        assert!(rows[1]["body"].is_string());
    }
}

#[tokio::test]
async fn undo_restores_deleted_drafts_but_not_permanent_deletions() {
    let (daemon, _extension) = TestDaemon::with_extension(FakeConfig::default())
        .await
        .unwrap();
    let client = Client::connect(daemon.info(), "undo test").await.unwrap();
    let id = "m1@example.com";
    client
        .request(
            "updateMessage",
            json!({
                "messageId": id, "folderPath": INBOX, "moveTo": tb_testkit::DRAFTS
            }),
            None,
        )
        .await
        .unwrap();
    let deleted = client
        .request(
            "deleteMessages",
            json!({
                "messageIds": [id], "folderPath": tb_testkit::DRAFTS
            }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(deleted["movedToTrash"], true);
    let trashed = client
        .request(
            "getMessageHeaders",
            json!({
                "messageId": id, "folderPath": tb_testkit::TRASH
            }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(trashed["id"], id);
    client
        .request("undo", json!({"auditId": deleted["auditId"]}), None)
        .await
        .unwrap();
    let restored = client
        .request(
            "getMessageHeaders",
            json!({
                "messageId": id, "folderPath": tb_testkit::DRAFTS
            }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(restored["id"], id);

    client
        .request(
            "deleteMessages",
            json!({
                "messageIds": [id], "folderPath": tb_testkit::DRAFTS
            }),
            None,
        )
        .await
        .unwrap();
    let permanent = client
        .request(
            "deleteMessages",
            json!({
                "messageIds": [id], "folderPath": tb_testkit::TRASH
            }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(permanent["movedToTrash"], false);
    let error = client
        .request("undo", json!({"auditId": permanent["auditId"]}), None)
        .await
        .unwrap_err();
    assert_eq!(error.to_body().code, "undo_unavailable");
}

#[tokio::test]
async fn timed_out_write_can_still_be_confirmed_and_undone() {
    use std::time::Duration;

    let (daemon, _extension) = TestDaemon::with_extension(FakeConfig {
        write_reply_delay: Duration::from_millis(500),
        ..FakeConfig::default()
    })
    .await
    .unwrap();
    let client = Client::connect(daemon.info(), "undo test").await.unwrap();
    let id = "m1@example.com";
    let error = client
        .request(
            "updateMessage",
            json!({
                "messageId": id, "folderPath": INBOX, "trash": true
            }),
            Some(Duration::from_millis(200)),
        )
        .await
        .unwrap_err();
    assert_eq!(error.to_body().code, "timeout");

    // The fake answers this read after sending the delayed write reply.
    let trashed = client
        .request(
            "getMessageHeaders",
            json!({
                "messageId": id, "folderPath": tb_testkit::TRASH
            }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(trashed["id"], id);
    let log = std::fs::read_to_string(daemon.dir.join("audit.jsonl")).unwrap();
    let mut records = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let intent = records.next().unwrap();
    let finished = records.next().unwrap();
    assert_eq!(finished["auditId"], intent["auditId"]);
    assert_eq!(finished["success"], true);
    client
        .request("undo", json!({"auditId": intent["auditId"]}), None)
        .await
        .unwrap();
    let restored = client
        .request(
            "getMessageHeaders",
            json!({
                "messageId": id, "folderPath": INBOX
            }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(restored["id"], id);
}

#[tokio::test]
async fn audited_send_preserves_explicit_extension_error() {
    let (daemon, _extension) = TestDaemon::with_extension(FakeConfig {
        reject_send: true,
        ..FakeConfig::default()
    })
    .await
    .unwrap();
    let client = Client::connect(daemon.info(), "audit test").await.unwrap();
    let error = client
        .request(
            "sendMail",
            json!({
                "from": "id1", "to": "a@example.com", "subject": "test", "body": "test"
            }),
            None,
        )
        .await
        .unwrap_err()
        .to_body();
    assert_eq!(error.code, "send_rejected");
    assert_eq!(error.message, "message rejected before sending");
    let log = std::fs::read_to_string(daemon.dir.join("audit.jsonl")).unwrap();
    let finished: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    assert_eq!(finished["event"], "finished");
    assert_eq!(finished["success"], false);
}

#[tokio::test]
async fn extension_operations_cannot_bypass_account_permissions() {
    let daemon = TestDaemon::with_policy(Some(
        r#"
[accounts.account1]
access = "full"
permissions = ["read"]
"#,
    ))
    .await
    .unwrap();
    let extension = FakeExtension::connect(
        daemon.extension_info(),
        FakeConfig {
            modules: vec![
                "core".into(),
                "experiment.filters".into(),
                "experiment.folders".into(),
                "experiment.account-setup".into(),
                "experiment.advanced-mail".into(),
            ],
            ..FakeConfig::default()
        },
    )
    .await
    .unwrap();
    let client = Client::connect(daemon.info(), "extension policy test")
        .await
        .unwrap();
    let compose =
        json!({"from": "id1", "to": "a@example.invalid", "subject": "test", "body": "test"});
    let message = json!({"messageId": "m1@example.com", "folderPath": INBOX});
    for (op, params) in [
        ("sendMail", compose.clone()),
        ("saveDraft", compose.clone()),
        ("dryRunCompose", compose),
        (
            "replyToMessage",
            json!({"messageId": message["messageId"], "folderPath": INBOX, "body": "reply"}),
        ),
        (
            "forwardMessage",
            json!({"messageId": message["messageId"], "folderPath": INBOX, "to": "a@example.invalid"}),
        ),
        (
            "deleteMessages",
            json!({"messageIds": [message["messageId"]], "folderPath": INBOX}),
        ),
        (
            "updateMessage",
            json!({"messageId": message["messageId"], "folderPath": INBOX, "trash": true}),
        ),
        (
            "updateMessage",
            json!({"messageId": message["messageId"], "folderPath": INBOX, "read": false}),
        ),
        (
            "updateMessage",
            json!({"messageId": message["messageId"], "folderPath": INBOX, "addTags": ["test"]}),
        ),
        (
            "updateMessage",
            json!({"messageId": message["messageId"], "folderPath": INBOX, "moveTo": PERSONAL_INBOX}),
        ),
        (
            "updateMessage",
            json!({"messageId": message["messageId"], "folderPath": INBOX, "copyTo": PERSONAL_INBOX}),
        ),
        ("displayMessage", message),
        ("emptyTrash", json!({})),
        ("openAccountSetup", json!({})),
    ] {
        let denied = client
            .request(op, params, None)
            .await
            .unwrap_err()
            .to_body();
        assert_eq!(denied.code, "permission_denied", "{op}");
    }
    assert!(extension.calls().is_empty());
}

fn calendar_config(calendar_inventory: bool) -> FakeConfig {
    FakeConfig {
        modules: vec!["core".into(), "experiment.calendar".into()],
        calendar_inventory,
        ..FakeConfig::default()
    }
}

fn event_with_attendees(calendar: Option<&str>) -> Value {
    let mut params = json!({"title": "Meeting", "startDate": "2026-12-22T10:00:00Z",
        "attendees": [{"email": "a@example.invalid"}], "skipReview": true});
    if let Some(calendar) = calendar {
        params["calendarId"] = json!(calendar);
    }
    params
}

#[tokio::test]
async fn attendee_writes_require_send_on_the_calendar_account() {
    let daemon = TestDaemon::with_policy(Some(
        r#"
[accounts.account1]
access = "full"
permissions = ["read", "send"]
[accounts.account2]
access = "off"
permissions = ["send"]
"#,
    ))
    .await
    .unwrap();
    let extension = FakeExtension::connect(daemon.extension_info(), calendar_config(true))
        .await
        .unwrap();
    let client = Client::connect(daemon.info(), "calendar policy test")
        .await
        .unwrap();
    // The default calendar belongs to account2.
    for calendar in [
        None,
        Some(""),
        Some("personal-calendar"),
        Some("hidden-calendar"),
        Some("local-calendar"),
        Some("unknown-calendar"),
    ] {
        let mut update = event_with_attendees(calendar);
        update["eventId"] = json!("event-1");
        update["calendarId"] = json!(calendar.unwrap_or("personal-calendar"));
        update["_inviteIdentity"] = json!("id2");
        for (op, params) in [
            ("createEvent", event_with_attendees(calendar)),
            ("updateEvent", update),
        ] {
            let denied = client.request(op, params, None).await.unwrap_err();
            assert_eq!(
                denied.to_body().code,
                "permission_denied",
                "{op} {calendar:?}"
            );
        }
    }
    assert!(extension.calls().is_empty());

    client
        .request(
            "createEvent",
            event_with_attendees(Some("work-calendar")),
            None,
        )
        .await
        .unwrap();
    let calls = extension.calls();
    assert_eq!(calls[0].1["_inviteIdentity"], "id1");
    assert_eq!(calls[0].1["_scope"]["accounts"], json!(["account1"]));
}

#[tokio::test]
async fn event_changes_carry_the_invite_identity_only_with_send() {
    let daemon = TestDaemon::with_policy(Some(
        r#"
[accounts.account1]
access = "full"
permissions = ["send"]
[accounts.account2]
access = "full"
permissions = ["read"]
"#,
    ))
    .await
    .unwrap();
    let extension = FakeExtension::connect(daemon.extension_info(), calendar_config(true))
        .await
        .unwrap();
    let client = Client::connect(daemon.info(), "calendar policy test")
        .await
        .unwrap();
    for (calendar, identity) in [
        ("work-calendar", json!("id1")),
        ("personal-calendar", Value::Null),
        ("local-calendar", Value::Null),
        ("unknown-calendar", Value::Null),
    ] {
        for (op, id) in [
            ("updateEvent", "eventId"),
            ("deleteEvent", "eventId"),
            ("updateTask", "taskId"),
        ] {
            let params = json!({id: "item-1", "calendarId": calendar, "_inviteIdentity": "id2"});
            client.request(op, params, None).await.unwrap();
            let (_, forwarded) = extension.calls().pop().unwrap();
            assert_eq!(forwarded["_inviteIdentity"], identity, "{op} {calendar}");
        }
    }
    // Without attendees, creating an event needs no send permission.
    let event = json!({"title": "Focus", "startDate": "2026-12-22T10:00:00Z", "attendees": []});
    client.request("createEvent", event, None).await.unwrap();
    let (_, forwarded) = extension.calls().pop().unwrap();
    assert!(forwarded.get("calendarId").is_none());
}

#[tokio::test]
async fn attendee_events_without_a_calendar_use_the_checked_default() {
    let daemon = TestDaemon::with_policy(Some(
        "[accounts.account2]\naccess = 'full'\npermissions = ['send']",
    ))
    .await
    .unwrap();
    let extension = FakeExtension::connect(daemon.extension_info(), calendar_config(true))
        .await
        .unwrap();
    let client = Client::connect(daemon.info(), "calendar policy test")
        .await
        .unwrap();
    client
        .request("createEvent", event_with_attendees(None), None)
        .await
        .unwrap();
    let calls = extension.calls();
    assert_eq!(calls[0].1["calendarId"], "personal-calendar");
    assert_eq!(calls[0].1["_inviteIdentity"], "id2");
}

#[tokio::test]
async fn extensions_without_a_calendar_inventory_cannot_change_events() {
    let daemon = TestDaemon::with_policy(Some(
        "[accounts.account1]\naccess = 'full'\npermissions = ['send']",
    ))
    .await
    .unwrap();
    let extension = FakeExtension::connect(daemon.extension_info(), calendar_config(false))
        .await
        .unwrap();
    let client = Client::connect(daemon.info(), "calendar policy test")
        .await
        .unwrap();
    for (op, params) in [
        ("createEvent", event_with_attendees(None)),
        ("createEvent", event_with_attendees(Some("work-calendar"))),
        (
            "updateEvent",
            json!({"eventId": "event-1", "calendarId": "work-calendar"}),
        ),
        (
            "deleteEvent",
            json!({"eventId": "event-1", "calendarId": "work-calendar"}),
        ),
        (
            "updateTask",
            json!({"taskId": "event-1", "calendarId": "work-calendar"}),
        ),
    ] {
        let denied = client.request(op, params, None).await.unwrap_err();
        assert_eq!(denied.to_body().code, "permission_denied", "{op}");
    }
    assert!(extension.calls().is_empty());
}

#[tokio::test]
async fn full_access_reads_do_not_rely_on_the_extension_honouring_scope() {
    let daemon = TestDaemon::with_policy(Some(
        r#"
[accounts.account1]
access = "full"
permissions = ["read"]
[accounts.account2]
access = "off"
permissions = ["read"]
"#,
    ))
    .await
    .unwrap();
    let _extension = FakeExtension::connect(
        daemon.extension_info(),
        FakeConfig {
            modules: vec!["core".into(), "experiment.attachments".into()],
            ignore_scope: true,
            stream_threshold: 300,
            chunk_size: 100,
            ..FakeConfig::default()
        },
    )
    .await
    .unwrap();
    let client = Client::connect(daemon.info(), "policy test").await.unwrap();
    for (op, params, pointer, key) in [
        ("listAccounts", json!({}), "", "id"),
        ("listFolders", json!({}), "", "accountId"),
        ("searchMessages", json!({"query": ""}), "", "folderPath"),
        (
            "searchMessages",
            json!({"query": "", "offset": 0}),
            "/messages",
            "folderPath",
        ),
        ("getRecentMessages", json!({}), "", "folderPath"),
        ("getAccountAccess", json!({}), "/accounts", "id"),
        (
            "searchAttachments",
            json!({"nameContains": "pdf"}),
            "/messages",
            "folderPath",
        ),
    ] {
        let result = client.request(op, params, None).await.unwrap();
        let rows = result.pointer(pointer).unwrap().as_array().unwrap();
        assert!(!rows.is_empty(), "{op}");
        for row in rows {
            let value = row[key].as_str().unwrap();
            assert!(
                value != "account2" && value != PERSONAL_INBOX,
                "{op}: {row}"
            );
        }
    }

    // The extension's own error still reaches a client with full access.
    let error = client
        .request("searchAttachments", json!({}), None)
        .await
        .unwrap_err()
        .to_body();
    assert_eq!(error.code, "invalid_params");
}

#[tokio::test]
async fn one_write_permission_does_not_grant_another() {
    let update = |change: Value| {
        let mut params = json!({"messageId": "m1@example.com", "folderPath": INBOX});
        params
            .as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        ("updateMessage", params)
    };
    let tag = update(json!({"addTags": ["test"]}));
    let mark = update(json!({"read": true}));
    let moved = update(json!({"moveTo": DRAFTS}));
    let copied = update(json!({"copyTo": DRAFTS}));
    let trashed = update(json!({"trash": true}));
    let moved_to_trash = update(json!({"moveTo": TRASH}));
    let deleted = (
        "deleteMessages",
        json!({"messageIds": ["m1@example.com"], "folderPath": INBOX}),
    );
    for (granted, allowed, denied) in [
        (
            "move",
            moved.clone(),
            vec![
                tag.clone(),
                mark.clone(),
                trashed.clone(),
                moved_to_trash.clone(),
                deleted.clone(),
                update(json!({"moveTo": DRAFTS, "read": true})),
            ],
        ),
        (
            "tag",
            tag.clone(),
            vec![
                moved.clone(),
                copied.clone(),
                trashed.clone(),
                moved_to_trash.clone(),
                deleted,
                update(json!({"moveTo": DRAFTS, "addTags": ["test"]})),
            ],
        ),
        (
            "trash",
            trashed,
            vec![tag, mark, moved, copied, moved_to_trash],
        ),
    ] {
        let daemon = TestDaemon::with_policy(Some(&format!(
            "[accounts.account1]\naccess = 'full'\npermissions = ['{granted}']"
        )))
        .await
        .unwrap();
        let extension = FakeExtension::connect(daemon.extension_info(), FakeConfig::default())
            .await
            .unwrap();
        let client = Client::connect(daemon.info(), "policy test").await.unwrap();
        for (op, params) in denied {
            let err = client.request(op, params.clone(), None).await.unwrap_err();
            assert_eq!(
                err.to_body().code,
                "permission_denied",
                "{granted}-only: {op} {params}"
            );
        }
        assert!(extension.calls().is_empty(), "{granted}-only");
        // The granted write succeeds, so the denials above are not a blanket refusal.
        client.request(allowed.0, allowed.1, None).await.unwrap();
    }
}

#[tokio::test]
async fn account_policy_gates_only_calendar_writes_with_attendees() {
    let daemon = TestDaemon::with_policy(Some(
        r#"
[accounts.account1]
access = "off"
permissions = []
[accounts.account2]
access = "off"
permissions = []
"#,
    ))
    .await
    .unwrap();
    let extension = FakeExtension::connect(
        daemon.extension_info(),
        FakeConfig {
            modules: vec![
                "core".into(),
                "experiment.calendar".into(),
                "experiment.contacts".into(),
            ],
            ..FakeConfig::default()
        },
    )
    .await
    .unwrap();
    let client = Client::connect(daemon.info(), "policy test").await.unwrap();
    let ops = [
        ("listCalendars", json!({})),
        (
            "createEvent",
            json!({"title": "test", "startDate": "2026-12-01T10:00:00Z"}),
        ),
        ("searchContacts", json!({"query": "test"})),
        ("deleteContact", json!({"contactId": "contact1"})),
    ];
    for (op, params) in ops.clone() {
        // The fake lacks most of these, so an unsupported_op error comes from the extension.
        if let Err(err) = client.request(op, params, None).await {
            assert_eq!(err.to_body().code, "unsupported_op", "{op}");
        }
    }
    let err = client
        .request(
            "createEvent",
            event_with_attendees(Some("work-calendar")),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(err.to_body().code, "permission_denied");
    let calls = extension.calls();
    assert_eq!(calls.len(), ops.len());
    for ((op, _), (called, params)) in ops.iter().zip(&calls) {
        assert_eq!(called, op);
        assert_eq!(params["_scope"], json!({"accounts": [], "headers": []}));
    }
}

#[tokio::test]
async fn calendar_and_contact_operations_need_their_extension_module() {
    let (daemon, extension) = TestDaemon::with_extension(FakeConfig::default())
        .await
        .unwrap();
    let client = Client::connect(daemon.info(), "policy test").await.unwrap();
    for (op, params) in [
        ("listCalendars", json!({})),
        ("searchContacts", json!({"query": "test"})),
    ] {
        let err = client.request(op, params, None).await.unwrap_err();
        assert_eq!(err.to_body().code, "unsupported_op", "{op}");
    }
    assert!(extension.calls().is_empty());
}
