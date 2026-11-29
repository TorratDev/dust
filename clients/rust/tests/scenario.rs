//! RL scenarios (`LoadScenario`, `ResetEpisode`, rewards in `StepBatch`) against a real
//! `dust-headless` (see `common/mod.rs`). The test ROM never touches 0x02002000-0x02002007, so the
//! variables there only change through `write`.

mod common;

use common::launch;
use dust_client::{pb, Action, Batch, Cpu, ObservationSpec};

const SCORE: u32 = 0x0200_2000;
const LIVES: u32 = 0x0200_2004;

#[tokio::test(flavor = "multi_thread")]
async fn rewards_follow_written_variables() {
    let session = launch().await;
    let dir = std::env::temp_dir().join(format!("dust-scenario-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // Start state at frame 5 with 3 lives and no score.
    session.write_u32(Cpu::Arm9, SCORE, 0).await.unwrap();
    session.write_u8(Cpu::Arm9, LIVES, 3).await.unwrap();
    session.cycle(5).await.unwrap();
    session
        .save_state(dir.join("start.state"), false)
        .await
        .unwrap();

    std::fs::write(
        dir.join("data.json"),
        format!(
            r#"{{"info": {{
                "score": {{"address": {SCORE}, "type": "<u4"}},
                "lives": {{"address": "0x{LIVES:08X}", "type": "|u1"}}
            }}}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("scenario.json"),
        r#"{
            "reward": {"variables": {"score": {"reward": 1.0}, "lives": 10.0}},
            "done": {"variables": {"lives": {"op": "zero"}}},
            "start_states": ["start.state"],
            "actions": [[], ["A"], ["B", "RIGHT"]],
            "frame_skip": 2,
            "max_episode_frames": 10
        }"#,
    )
    .unwrap();

    let info = session
        .load_scenario(dir.join("data.json"), dir.join("scenario.json"))
        .await
        .unwrap();
    assert_eq!(info.variables, ["lives", "score"]);
    assert_eq!(
        (info.actions, info.frame_skip, info.start_states),
        (3, 2, 1)
    );
    assert_eq!(info.max_episode_frames, 10);

    // Leave the start state, then reset into it.
    session.write_u8(Cpu::Arm9, LIVES, 9).await.unwrap();
    session.cycle(20).await.unwrap();
    let spec = ObservationSpec {
        variables: true,
        ..Default::default()
    };
    let first = session.reset_episode(&spec, Some(1)).await.unwrap();
    assert_eq!(first.status.frame, 5);
    assert_eq!(first.variables, [3.0, 0.0]);
    assert_eq!(first.reward, 0.0);
    assert!(!first.terminated && !first.truncated);

    let batch =
        Batch::new(session.client().clone(), vec![session.clone()]).with_observation(spec.clone());
    let step = |action| {
        let batch = batch.clone();
        async move {
            batch
                .step(&[Action::discrete(action)], 0)
                .await
                .unwrap()
                .remove(0)
        }
    };

    session.write_u32(Cpu::Arm9, SCORE, 100).await.unwrap();
    let obs = step(1).await;
    assert_eq!(obs.status.frame, 7, "frame_skip applies with frames = 0");
    assert_eq!(obs.reward, 100.0);
    assert!(!obs.terminated && !obs.truncated);

    // No change: no reward.
    assert_eq!(step(0).await.reward, 0.0);

    // Losing a life (weight 10) costs 10; +50 score.
    session.write_u8(Cpu::Arm9, LIVES, 2).await.unwrap();
    session.write_u32(Cpu::Arm9, SCORE, 150).await.unwrap();
    let obs = step(2).await;
    assert_eq!(obs.variables, [2.0, 150.0]);
    assert_eq!(obs.reward, 40.0);
    assert_eq!(obs.status.frame, 11);

    session.write_u8(Cpu::Arm9, LIVES, 0).await.unwrap();
    let obs = step(0).await;
    assert!(obs.terminated);
    assert_eq!(obs.reward, -20.0);

    // Episode started at frame 5; at frame 15 it's truncated.
    let obs = step(0).await;
    assert_eq!(obs.status.frame, 15);
    assert!(obs.truncated);

    let again = session.reset_episode(&spec, None).await.unwrap();
    assert_eq!(again.variables, [3.0, 0.0]);
    assert_eq!(again.status.frame, 5);
    assert_eq!(again.reward, 0.0);
    // The first step after a reset is measured from the start state.
    assert_eq!(step(0).await.reward, 0.0);

    let err = batch.step(&[Action::discrete(3)], 0).await.unwrap_err();
    assert!(
        matches!(&err, dust_client::Error::Rpc(status) if status.code() == tonic::Code::InvalidArgument),
        "{err}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn scenario_rpcs_need_a_scenario_and_valid_files() {
    let session = launch().await;
    let err = session
        .reset_episode(&Default::default(), None)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, dust_client::Error::Rpc(status) if status.code() == tonic::Code::FailedPrecondition),
        "{err}"
    );
    let batch = Batch::new(session.client().clone(), vec![session.clone()]).with_observation(
        ObservationSpec {
            variables: true,
            ..Default::default()
        },
    );
    let err = batch.step(&[Action::default()], 1).await.unwrap_err();
    assert!(
        matches!(&err, dust_client::Error::Rpc(status) if status.code() == tonic::Code::FailedPrecondition),
        "{err}"
    );

    let dir = std::env::temp_dir().join(format!("dust-bad-scenario-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("data.json"), r#"{"info": {}}"#).unwrap();
    std::fs::write(
        dir.join("scenario.json"),
        r#"{"reward": {"variables": {"nope": 1}}}"#,
    )
    .unwrap();
    let err = session
        .load_scenario(dir.join("data.json"), dir.join("scenario.json"))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, dust_client::Error::Rpc(status) if status.code() == tonic::Code::InvalidArgument),
        "{err}"
    );
    let err = session
        .client()
        .grpc()
        .load_scenario(pb::LoadScenarioRequest {
            session_id: session.id().to_owned(),
            data_path: dir.join("missing.json").display().to_string(),
            scenario_path: dir.join("scenario.json").display().to_string(),
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument);
    std::fs::remove_dir_all(&dir).unwrap();
}
