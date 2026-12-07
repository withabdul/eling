use super::*;

#[test]
fn session_start_returns_empty_object_without_spawning_when_disabled() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: ScopeUri::default_personal("eling"),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Pending unconsolidated memory event".to_string(),
        occurred_at: None,
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;

    let mut ctx = HookContext::new(PathBuf::from("unused.db"), None);
    ctx.spawn_sleep = false;
    let out = handle_session_start(&store, &CommonHookInput::default(), &ctx)?;
    assert_eq!(out, serde_json::json!({}));
    Ok(())
}

#[test]
fn system_pid_alive_detects_current_and_absent_pids() {
    assert!(!system_pid_alive(0));
    assert!(system_pid_alive(std::process::id()));
    assert!(!system_pid_alive(999_999_999));
}
