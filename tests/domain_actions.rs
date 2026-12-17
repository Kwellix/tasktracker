//! Claims, agent requests and the approval-card actions against the legacy runtime's outcomes
//! (recorded with `TZ=Europe/Kyiv LC_ALL=en_US.UTF-8`; labels are en-US).
mod common;

#[test]
fn claims_proposals_and_actions_match_legacy_outcomes() {
    std::env::set_var("TZ", "Europe/Kyiv");
    let dir = tempfile::tempdir().unwrap();
    let mut conn = tasktracker::db::open(&dir.path().join("a.db")).unwrap();
    common::replay(
        "test/characterization/scenarios/actions.json",
        "test/characterization/golden/actions.json",
        &mut conn,
        common::dispatch_actions,
    );
}
