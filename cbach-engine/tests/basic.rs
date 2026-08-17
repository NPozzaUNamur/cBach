/// Module that test the blackboard behavior on basic operation
/// Non suspensive and valid operation

use cbach_core::Coordination;
use cbach_engine::engine::create_engine;

#[tokio::test]
async fn tell_always_returns_true() {
    let bb = create_engine();
    assert_eq!(bb.tell("token".into()).await, Ok("token".into()));
}

#[tokio::test]
async fn ask_returns_true_when_media_is_present() {
    let bb = create_engine();
    bb.tell("token".into()).await.unwrap();
    assert_eq!(bb.ask("token".into()).await, Ok("token".into()));
}

#[tokio::test]
async fn ask_is_non_destructive() {
    let bb = create_engine();
    bb.tell("token".into()).await.unwrap();
    bb.ask("token".into()).await.unwrap();
    // A second ask must still succeed — the media was not consumed.
    assert_eq!(bb.ask("token".into()).await, Ok("token".into()));
}

#[tokio::test]
async fn get_returns_true_and_consumes_one_occurrence() {
    let bb = create_engine();
    bb.tell("token".into()).await.unwrap();
    bb.tell("token".into()).await.unwrap(); // count = 2
    bb.get("token".into()).await.unwrap();  // count = 1

    // One occurrence remains — ask should still succeed immediately.
    assert_eq!(bb.ask("token".into()).await, Ok("token".into()));
}

#[tokio::test]
async fn nask_returns_true_when_media_is_absent() {
    let bb = create_engine();
    assert_eq!(bb.nask("token".into()).await, Ok("token".into()));
}