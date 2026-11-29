//! Reinforcement-learning environments over dust's gRPC control API.
//!
//! A scenario (`games/<id>/data.json` + `scenario.json`, format in dust's
//! `frontend/agent/src/scenario.rs`) defines rewards from game RAM, done conditions, start states
//! and the discrete action set; dust computes reward and done inside the session after each step.
//! [`Env`] is one session; [`VecEnv`] steps many with one `StepBatch` call and resets finished
//! episodes automatically.
//!
//! ```no_run
//! # async fn run() -> Result<(), dust_client::Error> {
//! use dust_rl::{EnvConfig, ObsKind, VecEnv};
//! let config = EnvConfig::new("games/x/data.json", "games/x/scenario.json")
//!     .observation(ObsKind::Screen { grayscale: true, downscale: 4 });
//! let mut envs = VecEnv::launch("game.nds", &Default::default(), 8, &config).await?;
//! let _obs = envs.reset().await?;
//! let steps = envs.step(&vec![0; envs.len()]).await?;
//! println!("reward of env 0: {}", steps[0].reward);
//! # Ok(())
//! # }
//! ```
//!
//! This crate is environments only, not an RL framework; `examples/ppo.rs` is a minimal PPO with
//! `burn`.

use dust_client::{
    Action, Batch, Client, Error, ImageFormat, LaunchOptions, MemRange, Observation,
    ObservationSpec, ScenarioInfo, Session,
};
use std::path::{Path, PathBuf};

pub use dust_client;

pub type Result<T> = std::result::Result<T, Error>;

/// What [`Obs::data`] holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ObsKind {
    /// Both screens (top above bottom, 256x384 before downscaling), pixels scaled to 0..=1, as
    /// `[height, width, channels]` (1 channel with `grayscale`, else 3). `downscale` is an
    /// integer block-average factor (0 or 1 = full size).
    Screen { grayscale: bool, downscale: u32 },
    /// ARM9 bus ranges, one value per byte scaled to 0..=1, concatenated.
    Ram(Vec<MemRange>),
    /// The scenario's variables as they are (order: [`ScenarioInfo::variables`]).
    #[default]
    Variables,
}

#[derive(Clone, Debug)]
pub struct EnvConfig {
    pub data: PathBuf,
    pub scenario: PathBuf,
    pub observation: ObsKind,
    /// Seeds the choice of start states; env `i` of a [`VecEnv`] uses `seed + i`.
    pub seed: Option<u64>,
}

impl EnvConfig {
    pub fn new(data: impl Into<PathBuf>, scenario: impl Into<PathBuf>) -> Self {
        EnvConfig {
            data: data.into(),
            scenario: scenario.into(),
            observation: ObsKind::default(),
            seed: None,
        }
    }

    pub fn observation(mut self, observation: ObsKind) -> Self {
        self.observation = observation;
        self
    }

    pub fn seed(mut self, seed: u64) -> Self {
        self.seed = Some(seed);
        self
    }

    fn spec(&self) -> ObservationSpec {
        let mut spec = ObservationSpec {
            // Always fetched, for `Info::variables`.
            variables: true,
            ..Default::default()
        };
        match &self.observation {
            ObsKind::Screen {
                grayscale,
                downscale,
            } => {
                spec.screen = true;
                spec.grayscale = *grayscale;
                spec.downscale = *downscale;
            }
            ObsKind::Ram(ranges) => spec.ram = ranges.clone(),
            ObsKind::Variables => {}
        }
        spec
    }
}

/// An observation, flattened.
#[derive(Clone, Debug, PartialEq)]
pub struct Obs {
    pub data: Vec<f32>,
    /// `[height, width, channels]` for screens, `[len]` otherwise.
    pub shape: Vec<usize>,
}

impl Obs {
    fn from_observation(kind: &ObsKind, observation: &Observation) -> Result<Self> {
        Ok(match kind {
            ObsKind::Screen { .. } => {
                let image = observation.screen.as_ref().ok_or_else(|| {
                    Error::Rpc(tonic_status("the server sent no screen in the observation"))
                })?;
                let channels = match image.format() {
                    ImageFormat::RawGray => 1,
                    _ => 3,
                };
                Obs {
                    data: image.data.iter().map(|&b| b as f32 / 255.0).collect(),
                    shape: vec![image.height as usize, image.width as usize, channels],
                }
            }
            ObsKind::Ram(_) => {
                let data: Vec<f32> = observation
                    .ram
                    .iter()
                    .flatten()
                    .map(|&b| b as f32 / 255.0)
                    .collect();
                Obs {
                    shape: vec![data.len()],
                    data,
                }
            }
            ObsKind::Variables => Obs {
                data: observation.variables.iter().map(|&v| v as f32).collect(),
                shape: vec![observation.variables.len()],
            },
        })
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
}

fn tonic_status(msg: &str) -> tonic::Status {
    tonic::Status::internal(msg)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// Emulated frame of the session.
    pub frame: u64,
    /// The scenario's variables (order: [`ScenarioInfo::variables`]).
    pub variables: Vec<f64>,
    /// With [`VecEnv`]'s automatic reset: the episode's last observation (the step's `obs` is
    /// then the next episode's first one).
    pub final_obs: Option<Obs>,
}

/// The result of one step.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub obs: Obs,
    pub reward: f64,
    /// The scenario's done conditions hold.
    pub terminated: bool,
    /// The episode reached the scenario's `max_episode_frames`.
    pub truncated: bool,
    pub info: Info,
}

impl Step {
    pub fn done(&self) -> bool {
        self.terminated || self.truncated
    }
}

fn info(observation: &Observation) -> Info {
    Info {
        frame: observation.status.frame,
        variables: observation.variables.clone(),
        final_obs: None,
    }
}

fn step_from(kind: &ObsKind, observation: &Observation) -> Result<Step> {
    Ok(Step {
        obs: Obs::from_observation(kind, observation)?,
        reward: observation.reward,
        terminated: observation.terminated,
        truncated: observation.truncated,
        info: info(observation),
    })
}

/// One session running a scenario.
pub struct Env {
    inner: VecEnv,
}

impl Env {
    /// Loads `config`'s scenario into `session`.
    pub async fn new(session: Session, config: &EnvConfig) -> Result<Self> {
        let batch = Batch::new(session.client().clone(), vec![session]);
        Ok(Env {
            inner: VecEnv::new(batch, config).await?,
        })
    }

    /// Starts a `dust-headless` with one session (see [`dust_client::launch`]).
    pub async fn launch(
        rom: impl AsRef<Path>,
        opts: &LaunchOptions,
        config: &EnvConfig,
    ) -> Result<Self> {
        Env::new(dust_client::launch(rom, opts).await?, config).await
    }

    pub fn session(&self) -> &Session {
        &self.inner.batch.sessions()[0]
    }

    pub fn scenario(&self) -> &ScenarioInfo {
        &self.inner.scenario
    }

    pub fn num_actions(&self) -> u32 {
        self.inner.num_actions()
    }

    /// Starts an episode from one of the scenario's start states.
    pub async fn reset(&mut self) -> Result<Obs> {
        Ok(self.inner.reset().await?.remove(0))
    }

    /// Holds discrete action `action` for the scenario's `frame_skip` frames. Unlike
    /// [`VecEnv::step`], a finished episode isn't reset: call [`Env::reset`].
    pub async fn step(&mut self, action: u32) -> Result<Step> {
        let observation = self
            .inner
            .batch
            .step(&[Action::discrete(action)], 0)
            .await?
            .remove(0);
        step_from(&self.inner.kind, &observation)
    }
}

/// Many sessions running the same scenario, stepped together with one `StepBatch` call (the
/// server runs them concurrently). Finished episodes are reset automatically.
pub struct VecEnv {
    batch: Batch,
    scenario: ScenarioInfo,
    kind: ObsKind,
    seed: Option<u64>,
    resets: u64,
}

impl VecEnv {
    /// Loads `config`'s scenario into every session of `batch`.
    pub async fn new(batch: Batch, config: &EnvConfig) -> Result<Self> {
        let mut tasks = tokio::task::JoinSet::new();
        for session in batch.sessions() {
            let session = session.clone();
            let (data, scenario) = (config.data.clone(), config.scenario.clone());
            tasks.spawn(async move { session.load_scenario(data, scenario).await });
        }
        let mut scenario = None;
        while let Some(joined) = tasks.join_next().await {
            let info = joined.map_err(|err| Error::Io(std::io::Error::other(err)))??;
            scenario = Some(info);
        }
        let scenario = scenario
            .ok_or_else(|| Error::Rpc(tonic_status("a VecEnv needs at least one session")))?;
        Ok(VecEnv {
            batch: batch.with_observation(config.spec()),
            scenario,
            kind: config.observation.clone(),
            seed: config.seed,
            resets: 0,
        })
    }

    /// Creates `count` sessions with `rom` on `client`'s server.
    pub async fn create(
        client: &Client,
        rom: impl AsRef<Path>,
        opts: &dust_client::SessionOptions,
        count: usize,
        config: &EnvConfig,
    ) -> Result<Self> {
        VecEnv::new(Batch::create(client, rom, opts, count).await?, config).await
    }

    /// Starts a `dust-headless` hosting `count` sessions with `rom`; it's killed when the
    /// environment drops.
    pub async fn launch(
        rom: impl AsRef<Path>,
        opts: &LaunchOptions,
        count: usize,
        config: &EnvConfig,
    ) -> Result<Self> {
        VecEnv::new(Batch::launch(rom, opts, count).await?, config).await
    }

    pub fn len(&self) -> usize {
        self.batch.len()
    }

    pub fn is_empty(&self) -> bool {
        self.batch.is_empty()
    }

    pub fn sessions(&self) -> &[Session] {
        self.batch.sessions()
    }

    pub fn scenario(&self) -> &ScenarioInfo {
        &self.scenario
    }

    pub fn num_actions(&self) -> u32 {
        self.scenario.actions
    }

    fn next_seed(&mut self, env: usize) -> Option<u64> {
        let seed = self.seed.map(|seed| {
            seed.wrapping_add(env as u64)
                .wrapping_add(self.resets.wrapping_mul(0x9E37_79B9))
        });
        self.resets += 1;
        seed
    }

    async fn reset_one(&mut self, env: usize) -> Result<Obs> {
        let seed = self.next_seed(env);
        let observation = self.batch.sessions()[env]
            .reset_episode(self.batch.observation(), seed)
            .await?;
        Obs::from_observation(&self.kind, &observation)
    }

    /// Starts a new episode in every session.
    pub async fn reset(&mut self) -> Result<Vec<Obs>> {
        let mut tasks = tokio::task::JoinSet::new();
        for (env, session) in self.batch.sessions().to_vec().into_iter().enumerate() {
            let seed = self.next_seed(env);
            let spec = self.batch.observation().clone();
            tasks.spawn(async move { (env, session.reset_episode(&spec, seed).await) });
        }
        let mut observations = vec![None; self.len()];
        while let Some(joined) = tasks.join_next().await {
            let (env, observation) = joined.map_err(|err| Error::Io(std::io::Error::other(err)))?;
            observations[env] = Some(Obs::from_observation(&self.kind, &observation?)?);
        }
        Ok(observations.into_iter().map(Option::unwrap).collect())
    }

    /// Steps every session with its discrete action (`actions[i]` for session `i`) for the
    /// scenario's `frame_skip` frames. Sessions whose episode ended are reset: their step's `obs`
    /// is the new episode's first observation and `info.final_obs` the last one.
    pub async fn step(&mut self, actions: &[u32]) -> Result<Vec<Step>> {
        let actions: Vec<Action> = actions.iter().map(|&a| Action::discrete(a)).collect();
        let observations = self.batch.step(&actions, 0).await?;
        let mut steps = Vec::with_capacity(observations.len());
        for (env, observation) in observations.iter().enumerate() {
            let mut step = step_from(&self.kind, observation)?;
            if step.done() {
                let first = self.reset_one(env).await?;
                step.info.final_obs = Some(std::mem::replace(&mut step.obs, first));
            }
            steps.push(step);
        }
        Ok(steps)
    }
}
