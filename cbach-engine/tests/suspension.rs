/// Module that test the suspended & resume machanism.

use std::time::Duration;
use tokio::time::{sleep, timeout};
use tokio::task;

use cbach_core::Coordination;
use cbach_engine::engine::{EngineTrait, create_engine};

#[tokio::test]
async fn ask_suspends_when_media_is_absent() {
    let bb = create_engine();
    let result = timeout(Duration::from_millis(100), bb.ask("absent".into())).await;
    assert!(result.is_err(), "ask on absent media should suspend indefinitely");
}

#[tokio::test]
async fn get_suspends_when_media_is_absent() {
    let bb = create_engine();
    let result = timeout(Duration::from_millis(100), bb.get("absent".into())).await;
    assert!(result.is_err(), "get on absent media should suspend indefinitely");
}

#[tokio::test]
async fn nask_suspends_when_media_is_present() {
    let bb = create_engine();
    bb.tell("token".into()).await.unwrap();
    let result = timeout(Duration::from_millis(100), bb.nask("token".into())).await;
    assert!(result.is_err(), "nask on present media should suspend indefinitely");
}

#[tokio::test]
async fn tell_wakes_suspended_ask() {
    let bb = create_engine();
    let bb2 = bb.clone();

    // ask suspends immediately — "token" is not in the store.
    let ask_task = task::spawn(async move { bb2.ask("token".into()).await });

    // Let the spawned ask run handle_task and park itself in the bucket.
    sleep(Duration::from_millis(20)).await;

    // tell makes the media available — all suspended asks are woken.
    bb.tell("token".into()).await.unwrap();

    let result = timeout(Duration::from_secs(1), ask_task)
        .await.expect("ask task timed out").expect("ask task panicked");
    assert_eq!(result, Ok("token".into()));
}

#[tokio::test]
async fn tell_wakes_suspended_get_and_consumes_the_occurrence() {
    let bb = create_engine();
    let bb2 = bb.clone();

    let get_task = task::spawn(async move { bb2.get("token".into()).await });

    sleep(Duration::from_millis(20)).await;

    bb.tell("token".into()).await.unwrap();

    let result = timeout(Duration::from_secs(1), get_task)
        .await.expect("get task timed out").expect("get task panicked");
    assert_eq!(result, Ok("token".into()));

    // The occurrence added by tell was consumed on behalf of the woken get.
    let check = timeout(Duration::from_millis(100), bb.ask("token".into())).await;
    assert!(check.is_err(), "token should have been consumed by the woken get");
}

#[tokio::test]
async fn get_wakes_suspended_nask_when_last_occurrence_is_consumed() {
    let bb = create_engine();
    let bb2 = bb.clone();

    bb.tell("token".into()).await.unwrap(); // count = 1

    // nask suspends — token is present.
    let nask_task = task::spawn(async move { bb2.nask("token".into()).await });

    sleep(Duration::from_millis(20)).await;

    // Consuming the last occurrence drives count to 0 — nask is woken.
    bb.get("token".into()).await.unwrap();

    let result = timeout(Duration::from_secs(1), nask_task)
        .await.expect("nask task timed out").expect("nask task panicked");
    assert_eq!(result, Ok("token".into()));
}