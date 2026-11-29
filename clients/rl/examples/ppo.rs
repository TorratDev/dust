//! A minimal PPO (clipped surrogate, GAE, shared MLP actor-critic) with `burn` on the CPU, over a
//! [`VecEnv`]. It's an example of wiring an RL loop to dust, not a tuned implementation, and makes
//! no claim that the agent learns anything useful.
//!
//! ```sh
//! cargo build --release -p dust-headless          # in the repository root
//! cd clients/rl
//! cargo run --release --example ppo --features ppo-example -- \
//!     [--rom game.nds --data data.json --scenario scenario.json] [--steps 10000] [--envs 4]
//! ```
//!
//! Without `--rom`, it runs on the generated test ROM (`tools/fetch_test_rom.sh`) with a scenario
//! that rewards changing the top screen's backdrop color (which the ROM derives from the held
//! buttons). Observations are the screens, grayscale and downscaled 16x. Episode ends (terminated
//! or truncated) are both treated as terminal when bootstrapping.

use burn::{
    module::Module,
    nn::{Linear, LinearConfig},
    optim::{AdamConfig, GradientsParams},
    tensor::{
        activation::{log_softmax, softmax, tanh},
        Device, Int, Tensor, TensorData,
    },
};
use dust_client::LaunchOptions;
use dust_rl::{EnvConfig, ObsKind, VecEnv};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

const ROLLOUT: usize = 64;
const EPOCHS: usize = 4;
const MINIBATCH: usize = 64;
const GAMMA: f32 = 0.99;
const LAMBDA: f32 = 0.95;
const CLIP: f32 = 0.2;
const VALUE_COEF: f32 = 0.5;
const ENTROPY_COEF: f32 = 0.01;
const LEARNING_RATE: f64 = 2.5e-4;
const HIDDEN: usize = 64;

#[derive(Module, Debug)]
struct ActorCritic {
    fc1: Linear,
    fc2: Linear,
    policy: Linear,
    value: Linear,
}

impl ActorCritic {
    fn new(obs_len: usize, actions: usize, device: &Device) -> Self {
        ActorCritic {
            fc1: LinearConfig::new(obs_len, HIDDEN).init(device),
            fc2: LinearConfig::new(HIDDEN, HIDDEN).init(device),
            policy: LinearConfig::new(HIDDEN, actions).init(device),
            value: LinearConfig::new(HIDDEN, 1).init(device),
        }
    }

    /// Action logits `[n, actions]` and values `[n]`.
    fn forward(&self, obs: Tensor<2>) -> (Tensor<2>, Tensor<1>) {
        let x = tanh(self.fc1.forward(obs));
        let x = tanh(self.fc2.forward(x));
        let logits = self.policy.forward(x.clone());
        let values = self.value.forward(x).squeeze_dim(1);
        (logits, values)
    }
}

/// SplitMix64, for sampling actions and shuffling minibatches without extra dependencies.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    fn sample(&mut self, probs: &[f32]) -> usize {
        let mut u = self.unit() * probs.iter().sum::<f32>();
        for (i, &p) in probs.iter().enumerate() {
            if u < p {
                return i;
            }
            u -= p;
        }
        probs.len() - 1
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, (self.next_u64() % (i as u64 + 1)) as usize);
        }
    }
}

fn matrix(rows: &[f32], n: usize, d: usize, device: &Device) -> Tensor<2> {
    Tensor::from_data(TensorData::new(rows.to_vec(), [n, d]), device)
}

fn vector(values: &[f32], device: &Device) -> Tensor<1> {
    Tensor::from_data(TensorData::new(values.to_vec(), [values.len()]), device)
}

fn to_vec<const D: usize>(tensor: Tensor<D>) -> Vec<f32> {
    tensor.into_data().convert::<f32>().try_to_vec().unwrap()
}

struct Args {
    rom: Option<PathBuf>,
    data: Option<PathBuf>,
    scenario: Option<PathBuf>,
    steps: usize,
    envs: usize,
}

fn parse_args() -> Args {
    let mut args = Args {
        rom: None,
        data: None,
        scenario: None,
        steps: 10_000,
        envs: 4,
    };
    let mut iter = std::env::args().skip(1);
    while let Some(flag) = iter.next() {
        let mut value = || {
            iter.next()
                .unwrap_or_else(|| panic!("{flag} needs a value"))
        };
        match flag.as_str() {
            "--rom" => args.rom = Some(value().into()),
            "--data" => args.data = Some(value().into()),
            "--scenario" => args.scenario = Some(value().into()),
            "--steps" => args.steps = value().parse().expect("--steps: a number"),
            "--envs" => args.envs = value().parse().expect("--envs: a number"),
            other => panic!("unknown argument {other:?}"),
        }
    }
    args
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The generated test ROM and a scenario for it, written to a temporary directory.
fn test_setup() -> (PathBuf, PathBuf, PathBuf) {
    let status = Command::new("bash")
        .arg(repo_root().join("tools/fetch_test_rom.sh"))
        .status()
        .expect("couldn't run tools/fetch_test_rom.sh");
    assert!(status.success(), "tools/fetch_test_rom.sh failed");
    let dir = std::env::temp_dir().join(format!("dust-ppo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The ROM writes (pressed buttons & 0x3FF) * 31 as the backdrop color at 0x05000000.
    std::fs::write(
        dir.join("data.json"),
        r#"{"info": {"backdrop": {"address": "0x05000000", "type": "<u2"}}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("scenario.json"),
        r#"{
            "reward": {"variables": {"backdrop": 0.001}},
            "frame_skip": 4,
            "max_episode_frames": 400
        }"#,
    )
    .unwrap();
    (
        repo_root().join("tests/roms/test.nds"),
        dir.join("data.json"),
        dir.join("scenario.json"),
    )
}

fn headless_bin() -> Option<PathBuf> {
    if std::env::var_os(dust_client::HEADLESS_BIN_ENV).is_some() {
        return None;
    }
    ["release", "debug"]
        .iter()
        .map(|profile| {
            repo_root()
                .join("target")
                .join(profile)
                .join("dust-headless")
        })
        .find(|bin| bin.exists())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = parse_args();
    let (rom, data, scenario) = match (args.rom, args.data, args.scenario) {
        (Some(rom), Some(data), Some(scenario)) => (rom, data, scenario),
        (None, None, None) => test_setup(),
        _ => return Err("pass all of --rom, --data and --scenario, or none".into()),
    };
    let config = EnvConfig::new(data, scenario)
        .observation(ObsKind::Screen {
            grayscale: true,
            downscale: 16,
        })
        .seed(1);
    let opts = LaunchOptions {
        headless_bin: headless_bin(),
        ..Default::default()
    };
    let mut envs = VecEnv::launch(&rom, &opts, args.envs, &config).await?;
    let n_envs = envs.len();
    let n_actions = envs.num_actions() as usize;

    // Pure-Rust CPU backend, with gradients.
    let device = Device::flex().autodiff();
    let mut obs: Vec<Vec<f32>> = envs.reset().await?.into_iter().map(|o| o.data).collect();
    let obs_len = obs[0].len();
    let mut model = ActorCritic::new(obs_len, n_actions, &device);
    let mut optim = AdamConfig::new().init();
    let mut rng = Rng(42);
    println!("PPO: {n_envs} envs, {n_actions} actions, {obs_len} observation values");

    let start = Instant::now();
    let (mut total_steps, mut update) = (0, 0);
    let (mut episode_returns, mut running_returns) = (vec![0f32; n_envs], Vec::new());
    while total_steps < args.steps {
        // Rollout: ROLLOUT steps of every env, stored time-major.
        let n = ROLLOUT * n_envs;
        let mut b_obs = Vec::with_capacity(n * obs_len);
        let (mut b_actions, mut b_logp, mut b_values) = (Vec::new(), Vec::new(), Vec::new());
        let (mut b_rewards, mut b_dones) = (Vec::new(), Vec::new());
        for _ in 0..ROLLOUT {
            let flat: Vec<f32> = obs.concat();
            let (logits, values) = model.forward(matrix(&flat, n_envs, obs_len, &device));
            let probs = to_vec(softmax(logits, 1));
            let values = to_vec(values);
            let actions: Vec<usize> = probs.chunks(n_actions).map(|p| rng.sample(p)).collect();
            let steps = envs
                .step(&actions.iter().map(|&a| a as u32).collect::<Vec<_>>())
                .await?;
            for (env, step) in steps.into_iter().enumerate() {
                let action = actions[env];
                b_obs.extend_from_slice(&obs[env]);
                b_actions.push(action as i64);
                b_logp.push(probs[env * n_actions + action].max(1e-8).ln());
                b_values.push(values[env]);
                b_rewards.push(step.reward as f32);
                b_dones.push(step.done());
                episode_returns[env] += step.reward as f32;
                if step.done() {
                    running_returns.push(std::mem::take(&mut episode_returns[env]));
                }
                obs[env] = step.obs.data;
            }
            total_steps += n_envs;
        }

        // Generalized advantage estimation, bootstrapped from the last observations' values.
        let (_, last_values) = model.forward(matrix(&obs.concat(), n_envs, obs_len, &device));
        let last_values = to_vec(last_values);
        let mut advantages = vec![0f32; n];
        for (env, &last_value) in last_values.iter().enumerate() {
            let mut gae = 0.0;
            for t in (0..ROLLOUT).rev() {
                let i = t * n_envs + env;
                let next_value = if t + 1 == ROLLOUT {
                    last_value
                } else {
                    b_values[i + n_envs]
                };
                let not_done = if b_dones[i] { 0.0 } else { 1.0 };
                let delta = b_rewards[i] + GAMMA * next_value * not_done - b_values[i];
                gae = delta + GAMMA * LAMBDA * not_done * gae;
                advantages[i] = gae;
            }
        }
        let returns: Vec<f32> = advantages
            .iter()
            .zip(&b_values)
            .map(|(a, v)| a + v)
            .collect();
        let mean = advantages.iter().sum::<f32>() / n as f32;
        let std = (advantages.iter().map(|a| (a - mean).powi(2)).sum::<f32>() / n as f32).sqrt();
        let advantages: Vec<f32> = advantages
            .iter()
            .map(|a| (a - mean) / (std + 1e-8))
            .collect();

        // Clipped-surrogate updates over shuffled minibatches.
        let mut indices: Vec<usize> = (0..n).collect();
        let mut last_loss = 0.0;
        for _ in 0..EPOCHS {
            rng.shuffle(&mut indices);
            for chunk in indices.chunks(MINIBATCH) {
                let m = chunk.len();
                let pick = |values: &[f32]| chunk.iter().map(|&i| values[i]).collect::<Vec<_>>();
                let mb_obs: Vec<f32> = chunk
                    .iter()
                    .flat_map(|&i| b_obs[i * obs_len..(i + 1) * obs_len].iter().copied())
                    .collect();
                let mb_actions: Vec<i64> = chunk.iter().map(|&i| b_actions[i]).collect();
                let (logits, values) = model.forward(matrix(&mb_obs, m, obs_len, &device));
                let log_probs = log_softmax(logits, 1);
                let actions =
                    Tensor::<2, Int>::from_data(TensorData::new(mb_actions, [m, 1]), &device);
                let new_logp: Tensor<1> = log_probs.clone().gather(1, actions).squeeze_dim(1);
                let entropy = (log_probs.clone().exp() * log_probs)
                    .sum_dim(1)
                    .neg()
                    .mean();

                let ratio = (new_logp - vector(&pick(&b_logp), &device)).exp();
                let adv = vector(&pick(&advantages), &device);
                let surrogate = ratio.clone() * adv.clone();
                let clipped = ratio.clamp(1.0 - CLIP, 1.0 + CLIP) * adv;
                let policy_loss = surrogate.min_pair(clipped).mean().neg();
                let value_loss = (values - vector(&pick(&returns), &device))
                    .powf_scalar(2.0)
                    .mean();
                let loss = policy_loss + value_loss.mul_scalar(VALUE_COEF)
                    - entropy.mul_scalar(ENTROPY_COEF);
                last_loss = to_vec(loss.clone())[0];

                let grads = GradientsParams::from_grads(loss.backward(), &model);
                model = optim.step(LEARNING_RATE, model, grads);
            }
        }

        update += 1;
        let recent = &running_returns[running_returns.len().saturating_sub(10)..];
        let mean_return = if recent.is_empty() {
            f32::NAN
        } else {
            recent.iter().sum::<f32>() / recent.len() as f32
        };
        println!(
            "update {update:3}  steps {total_steps:6}  loss {last_loss:9.4}  \
             mean return (last 10 episodes) {mean_return:8.3}  {:.0} steps/s",
            total_steps as f64 / start.elapsed().as_secs_f64()
        );
    }
    println!(
        "done: {total_steps} steps, {} episodes, {:.1} s",
        running_returns.len(),
        start.elapsed().as_secs_f64()
    );
    Ok(())
}
