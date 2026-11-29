//! `Env` and `VecEnv` against a real `dust-headless` (see `common/mod.rs`).

mod common;

use common::{launch_options, scenario_dir, test_rom};
use dust_client::Cpu;
use dust_rl::{Env, EnvConfig, ObsKind, VecEnv};

const SCORE: u32 = 0x0200_2000;

fn data() -> String {
    format!(r#"{{"info": {{"score": {{"address": {SCORE}, "type": "<u4"}}}}}}"#)
}

#[tokio::test(flavor = "multi_thread")]
async fn env_rewards_come_from_ram() {
    let dir = scenario_dir(
        "env",
        &data(),
        r#"{"reward": {"variables": {"score": 0.5}},
            "done": {"variables": {"score": {"op": "greater-or-equal", "reference": 1000}}},
            "actions": [[], ["A"]], "frame_skip": 3}"#,
    );
    let config = EnvConfig::new(dir.join("data.json"), dir.join("scenario.json"));
    let mut env = Env::launch(test_rom(), &launch_options(), &config)
        .await
        .unwrap();
    assert_eq!(env.num_actions(), 2);
    assert_eq!(env.scenario().variables, ["score"]);

    let obs = env.reset().await.unwrap();
    assert_eq!(obs.shape, [1]);
    assert_eq!(obs.data, [0.0]);

    env.session().write_u32(Cpu::Arm9, SCORE, 10).await.unwrap();
    let step = env.step(1).await.unwrap();
    assert_eq!(step.reward, 5.0);
    assert_eq!(step.obs.data, [10.0]);
    assert_eq!(step.info.frame, 3);
    assert!(!step.done());

    env.session()
        .write_u32(Cpu::Arm9, SCORE, 1000)
        .await
        .unwrap();
    let step = env.step(0).await.unwrap();
    assert!(step.terminated && !step.truncated);
    assert_eq!(step.reward, 495.0);

    // Without start states a reset rebuilds the emulator: RAM is cleared and the frame is 0.
    assert_eq!(env.reset().await.unwrap().data, [0.0]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn vec_env_resets_finished_episodes() {
    let dir = scenario_dir(
        "vec",
        &data(),
        r#"{"reward": {"variables": {"score": 1}}, "frame_skip": 4, "max_episode_frames": 8}"#,
    );
    let config = EnvConfig::new(dir.join("data.json"), dir.join("scenario.json"))
        .observation(ObsKind::Screen {
            grayscale: true,
            downscale: 16,
        })
        .seed(7);
    let mut envs = VecEnv::launch(test_rom(), &launch_options(), 3, &config)
        .await
        .unwrap();
    assert_eq!(envs.len(), 3);
    assert_eq!(envs.num_actions(), 13, "default action set");

    let obs = envs.reset().await.unwrap();
    assert_eq!(obs.len(), 3);
    assert!(obs
        .iter()
        .all(|o| o.shape == [24, 16, 1] && o.len() == 24 * 16));

    let steps = envs.step(&[0, 1, 2]).await.unwrap();
    assert!(steps.iter().all(|s| !s.done() && s.info.frame == 4));
    assert!(steps
        .iter()
        .all(|s| s.obs.data.iter().all(|&p| (0.0..=1.0).contains(&p))));

    // The second step reaches max_episode_frames: every episode is truncated and reset.
    let steps = envs.step(&[0, 0, 0]).await.unwrap();
    for step in &steps {
        assert!(step.truncated && !step.terminated);
        let final_obs = step
            .info
            .final_obs
            .as_ref()
            .expect("autoreset keeps the final obs");
        assert_eq!(final_obs.shape, step.obs.shape);
    }
    // Reset sessions start over.
    let steps = envs.step(&[0, 0, 0]).await.unwrap();
    assert!(steps.iter().all(|s| !s.done() && s.info.frame == 4));

    let err = envs.step(&[0, 0, 13]).await.unwrap_err();
    assert!(matches!(err, dust_client::Error::Rpc(_)), "{err}");
    std::fs::remove_dir_all(dir).unwrap();
}
