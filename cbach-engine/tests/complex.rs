/// Module that test complexe scenario
/// Multiple coodination operation in parallel.

use std::time::Duration;
use tokio::time::{sleep, timeout};
use tokio::task;
use cbach_core::Coordination;
use cbach_engine::engine::{EngineTrait, create_engine};

#[tokio::test]
async fn tell_wakes_all_suspended_asks_for_same_media() {
    let bb = create_engine();
    let bb2 = bb.clone();
    let bb3 = bb.clone();
    let bb4 = bb.clone();

    let ask1 = task::spawn(async move { bb2.ask("token".into()).await });
    let ask2 = task::spawn(async move { bb3.ask("token".into()).await });
    let ask3 = task::spawn(async move { bb4.ask("token".into()).await });

    sleep(Duration::from_millis(20)).await;

    // One tell must wake all three asks — ask is non-destructive.
    bb.tell("token".into()).await.unwrap();

    let r1 = timeout(Duration::from_secs(1), ask1).await.unwrap().unwrap();
    let r2 = timeout(Duration::from_secs(1), ask2).await.unwrap().unwrap();
    let r3 = timeout(Duration::from_secs(1), ask3).await.unwrap().unwrap();
    assert_eq!(r1, Ok("token".into()));
    assert_eq!(r2, Ok("token".into()));
    assert_eq!(r3, Ok("token".into()));
}

#[tokio::test]
async fn tell_wakes_exactly_one_suspended_get_per_occurrence() {
    let bb = create_engine();
    let bb2 = bb.clone();
    let bb3 = bb.clone();

    // Two gets — both suspend because no media is available yet.
    let get1 = task::spawn(async move { bb2.get("token".into()).await });
    let get2 = task::spawn(async move { bb3.get("token".into()).await });

    sleep(Duration::from_millis(20)).await;

    // Only one occurrence → only one get can be woken.
    bb.tell("token".into()).await.unwrap();

    let (r1, r2) = tokio::join!(
        timeout(Duration::from_millis(200), get1),
        timeout(Duration::from_millis(200), get2),
    );

    let woken_count = [r1.is_ok(), r2.is_ok()].iter().filter(|&&x| x).count();
    assert_eq!(woken_count, 1, "exactly one get must be woken per occurrence told");
}

#[tokio::test]
async fn two_tells_wake_two_suspended_gets() {
    let bb = create_engine();
    let bb2 = bb.clone();
    let bb3 = bb.clone();

    let get1 = task::spawn(async move { bb2.get("token".into()).await });
    let get2 = task::spawn(async move { bb3.get("token".into()).await });

    sleep(Duration::from_millis(20)).await;

    // Each tell wakes one get (FIFO order).
    bb.tell("token".into()).await.unwrap();
    bb.tell("token".into()).await.unwrap();

    let r1 = timeout(Duration::from_secs(1), get1).await.unwrap().unwrap();
    let r2 = timeout(Duration::from_secs(1), get2).await.unwrap().unwrap();
    assert_eq!(r1, Ok("token".into()));
    assert_eq!(r2, Ok("token".into()));
}

#[tokio::test]
async fn tell_wakes_suspended_ask_and_get_simultaneously() {
    let bb = create_engine();
    let bb2 = bb.clone();
    let bb3 = bb.clone();

    // One ask and one get both suspend on the same absent media.
    let ask_task = task::spawn(async move { bb2.ask("token".into()).await });
    let get_task = task::spawn(async move { bb3.get("token".into()).await });

    sleep(Duration::from_millis(20)).await;

    // One tell: wakes all asks (non-destructive) AND one get (consumes).
    bb.tell("token".into()).await.unwrap();

    let ask_result = timeout(Duration::from_secs(1), ask_task).await.unwrap().unwrap();
    let get_result = timeout(Duration::from_secs(1), get_task).await.unwrap().unwrap();
    assert_eq!(ask_result, Ok("token".into()));
    assert_eq!(get_result, Ok("token".into()));

    // The single occurrence was consumed by the woken get — ask now suspends.
    let check = timeout(Duration::from_millis(100), bb.ask("token".into())).await;
    assert!(check.is_err(), "token should have been consumed by the woken get");
}
