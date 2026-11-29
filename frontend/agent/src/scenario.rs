//! Reinforcement-learning scenarios: named RAM variables, rewards, done conditions, start states
//! and a discrete action set, evaluated inside the session after every step.
//!
//! Two JSON files describe a scenario, in the spirit of gym-retro's:
//!
//! `games/<id>/data.json` names RAM variables:
//!
//! ```json
//! { "info": {
//!     "score": { "address": 33558528, "type": "<u4" },
//!     "lives": { "address": "0x02001010", "type": "|u1", "cpu": "arm9" }
//! } }
//! ```
//!
//! `address` is a number or a `"0x…"` string, read through `cpu`'s bus (default ARM9). `type` is
//! an optional byte order (`<` little, `>` big, `|` or `=` little) then `u` (unsigned), `i`
//! (signed) or `d` (packed BCD, little-endian digits pairs unless `>`), then the size in bytes (1,
//! 2 or 4). `u8`, `u16`, `u32`, `i8`, `i16` and `i32` are accepted too.
//!
//! `scenario.json`:
//!
//! ```json
//! {
//!   "reward": { "variables": { "score": { "reward": 1.0 }, "lives": 10.0 } },
//!   "done": { "condition": "any", "variables": { "lives": { "op": "equal", "reference": 0 } } },
//!   "start_states": ["level1.state"],
//!   "actions": [[], ["A"], ["LEFT"], ["RIGHT", "A"]],
//!   "frame_skip": 4,
//!   "max_episode_frames": 18000
//! }
//! ```
//!
//! - Reward per step = Σ weight × (value now − value at the previous observation). Changes made
//!   between observations (agent writes included) count towards the next one.
//! - Done ops: `equal`, `not-equal`, `less-than`, `greater-than`, `less-or-equal`,
//!   `greater-or-equal` (against `reference`, default 0), and `zero`, `nonzero`, `negative`,
//!   `positive`. `condition` is `any` (default) or `all`; no done variables = never terminates.
//! - `start_states` are dust state files (relative to `scenario.json`); one is picked at random
//!   per episode reset. Without any, a reset rebuilds the emulator from the ROM.
//! - `actions` are the discrete actions: each an array of held buttons (`A`, `B`, `X`, `Y`, `L`,
//!   `R`, `START`, `SELECT`, `UP`, `DOWN`, `LEFT`, `RIGHT`, `DEBUG`, `LID`). Without it the
//!   actions are "nothing" followed by each single button.
//! - `frame_skip` (default 1) is how many frames each discrete step holds its action.
//! - `max_episode_frames` (default none) truncates episodes after that many frames.
//!
//! The agent only learns what the reward says: a careless scenario gives an agent that games it.

use crate::{memory, Cpu, Error, Keys, Session, LID_CLOSED};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VarKind {
    Unsigned,
    Signed,
    /// Packed BCD, two decimal digits per byte.
    Bcd,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub cpu: Cpu,
    pub addr: u32,
    pub kind: VarKind,
    /// 1, 2 or 4.
    pub size: u32,
    pub big_endian: bool,
}

impl Variable {
    /// Decodes the variable from its `size` bytes.
    pub fn decode(&self, bytes: &[u8]) -> f64 {
        let mut ordered = bytes.to_vec();
        if self.big_endian {
            ordered.reverse();
        }
        // `ordered` is now little-endian.
        match self.kind {
            VarKind::Unsigned => ordered
                .iter()
                .rev()
                .fold(0u64, |acc, &b| acc << 8 | b as u64) as f64,
            VarKind::Signed => {
                let raw = ordered
                    .iter()
                    .rev()
                    .fold(0u64, |acc, &b| acc << 8 | b as u64);
                let shift = 64 - 8 * self.size;
                ((raw << shift) as i64 >> shift) as f64
            }
            VarKind::Bcd => ordered.iter().rev().fold(0f64, |acc, &b| {
                acc * 100.0 + (b >> 4) as f64 * 10.0 + (b & 0xF) as f64
            }),
        }
    }

    fn parse_type(name: &str, ty: &str) -> Result<(VarKind, u32, bool), Error> {
        let bad = || invalid(format!("variable {name:?}: unknown type {ty:?}"));
        let (big_endian, rest) = match ty.as_bytes().first() {
            Some(b'<' | b'|' | b'=') => (false, &ty[1..]),
            Some(b'>') => (true, &ty[1..]),
            _ => (false, ty),
        };
        let mut chars = rest.chars();
        let kind = match chars.next() {
            Some('u') => VarKind::Unsigned,
            Some('i') => VarKind::Signed,
            Some('d') => VarKind::Bcd,
            _ => return Err(bad()),
        };
        let size = match chars.as_str() {
            "1" | "8" => 1,
            "2" | "16" => 2,
            "4" | "32" => 4,
            _ => return Err(bad()),
        };
        Ok((kind, size, big_endian))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DoneOp {
    Equal(f64),
    NotEqual(f64),
    LessThan(f64),
    GreaterThan(f64),
    LessOrEqual(f64),
    GreaterOrEqual(f64),
}

impl DoneOp {
    pub fn holds(self, value: f64) -> bool {
        match self {
            DoneOp::Equal(r) => value == r,
            DoneOp::NotEqual(r) => value != r,
            DoneOp::LessThan(r) => value < r,
            DoneOp::GreaterThan(r) => value > r,
            DoneOp::LessOrEqual(r) => value <= r,
            DoneOp::GreaterOrEqual(r) => value >= r,
        }
    }
}

/// A loaded scenario; shared between the server (which validates actions) and the session.
#[derive(Clone, Debug)]
pub struct Scenario {
    /// Every variable of `data.json`, sorted by name; observations list values in this order.
    pub variables: Vec<Variable>,
    /// `(variable index, weight)`.
    pub rewards: Vec<(usize, f64)>,
    /// `(variable index, op)`.
    pub done: Vec<(usize, DoneOp)>,
    /// `true`: all done conditions must hold; `false`: any.
    pub done_all: bool,
    /// Uncompressed state bytes, one per start state.
    pub start_states: Vec<Vec<u8>>,
    pub actions: Vec<Keys>,
    pub frame_skip: u32,
    pub max_episode_frames: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DataFile {
    info: BTreeMap<String, VariableSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VariableSpec {
    address: Value,
    #[serde(rename = "type")]
    ty: String,
    #[serde(default)]
    cpu: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ScenarioFile {
    #[serde(default)]
    reward: Option<RewardSpec>,
    #[serde(default)]
    done: Option<DoneSpec>,
    #[serde(default)]
    start_states: Vec<PathBuf>,
    #[serde(default)]
    actions: Option<Vec<Vec<String>>>,
    #[serde(default)]
    frame_skip: Option<u32>,
    #[serde(default)]
    max_episode_frames: Option<u64>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RewardSpec {
    #[serde(default)]
    variables: BTreeMap<String, Value>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct DoneSpec {
    #[serde(default)]
    condition: Option<String>,
    #[serde(default)]
    variables: BTreeMap<String, DoneVarSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DoneVarSpec {
    op: String,
    #[serde(default)]
    reference: f64,
}

fn invalid(msg: impl Into<String>) -> Error {
    Error::InvalidScenario(msg.into())
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, Error> {
    let text = fs::read_to_string(path).map_err(|err| Error::Io {
        path: path.to_owned(),
        err,
    })?;
    serde_json::from_str(&text).map_err(|err| invalid(format!("{}: {err}", path.display())))
}

fn parse_address(name: &str, value: &Value) -> Result<u32, Error> {
    let bad = || invalid(format!("variable {name:?}: bad address {value}"));
    match value {
        Value::Number(n) => n
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(bad),
        Value::String(s) => {
            let s = s.trim();
            match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => s.parse(),
            }
            .map_err(|_| bad())
        }
        _ => Err(bad()),
    }
}

/// Parses a button name as used in `actions`.
pub fn parse_button(name: &str) -> Option<Keys> {
    Some(match name.to_ascii_uppercase().as_str() {
        "A" => Keys::A,
        "B" => Keys::B,
        "X" => Keys::X,
        "Y" => Keys::Y,
        "L" => Keys::L,
        "R" => Keys::R,
        "START" => Keys::START,
        "SELECT" => Keys::SELECT,
        "UP" => Keys::UP,
        "DOWN" => Keys::DOWN,
        "LEFT" => Keys::LEFT,
        "RIGHT" => Keys::RIGHT,
        "DEBUG" => Keys::DEBUG,
        "LID" | "LID_CLOSED" => LID_CLOSED,
        _ => return None,
    })
}

/// "Nothing", then each button on its own.
pub fn default_actions() -> Vec<Keys> {
    [
        Keys::empty(),
        Keys::A,
        Keys::B,
        Keys::X,
        Keys::Y,
        Keys::L,
        Keys::R,
        Keys::START,
        Keys::SELECT,
        Keys::UP,
        Keys::DOWN,
        Keys::LEFT,
        Keys::RIGHT,
    ]
    .to_vec()
}

impl Scenario {
    /// Loads `data.json` and `scenario.json` (see the module docs).
    pub fn load(data_path: &Path, scenario_path: &Path) -> Result<Self, Error> {
        let data: DataFile = read_json(data_path)?;
        let file: ScenarioFile = read_json(scenario_path)?;
        let base = scenario_path.parent().unwrap_or(Path::new("."));
        let start_states = file
            .start_states
            .iter()
            .map(|path| read_state(&base.join(path)))
            .collect::<Result<_, _>>()?;
        Scenario::from_parts(data, file, start_states)
    }

    /// Like [`Scenario::load`], from the files' contents; `start_states` replaces the scenario's
    /// `start_states` paths (uncompressed or compressed state bytes).
    pub fn from_json(
        data_json: &str,
        scenario_json: &str,
        start_states: Vec<Vec<u8>>,
    ) -> Result<Self, Error> {
        let data: DataFile =
            serde_json::from_str(data_json).map_err(|err| invalid(format!("data.json: {err}")))?;
        let file: ScenarioFile = serde_json::from_str(scenario_json)
            .map_err(|err| invalid(format!("scenario.json: {err}")))?;
        let start_states = start_states.into_iter().map(decompress_state).collect();
        Scenario::from_parts(data, file, start_states)
    }

    fn from_parts(
        data: DataFile,
        file: ScenarioFile,
        start_states: Vec<Vec<u8>>,
    ) -> Result<Self, Error> {
        let variables = data
            .info
            .iter()
            .map(|(name, spec)| {
                let (kind, size, big_endian) = Variable::parse_type(name, &spec.ty)?;
                let cpu = match spec.cpu.as_deref().map(str::to_ascii_lowercase).as_deref() {
                    None | Some("arm9") => Cpu::Arm9,
                    Some("arm7") => Cpu::Arm7,
                    Some(other) => {
                        return Err(invalid(format!("variable {name:?}: unknown cpu {other:?}")))
                    }
                };
                Ok(Variable {
                    name: name.clone(),
                    cpu,
                    addr: parse_address(name, &spec.address)?,
                    kind,
                    size,
                    big_endian,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let index = |name: &str| {
            variables
                .iter()
                .position(|var| var.name == name)
                .ok_or_else(|| invalid(format!("unknown variable {name:?} (not in data.json)")))
        };

        let rewards = file
            .reward
            .unwrap_or_default()
            .variables
            .iter()
            .map(|(name, spec)| {
                let weight = match spec {
                    Value::Number(n) => n.as_f64(),
                    Value::Object(obj) => obj.get("reward").and_then(Value::as_f64),
                    _ => None,
                }
                .ok_or_else(|| {
                    invalid(format!(
                        "reward of {name:?}: expected a number or {{\"reward\": number}}"
                    ))
                })?;
                Ok((index(name)?, weight))
            })
            .collect::<Result<_, Error>>()?;

        let done_spec = file.done.unwrap_or_default();
        let done_all = match done_spec.condition.as_deref() {
            None | Some("any") => false,
            Some("all") => true,
            Some(other) => return Err(invalid(format!("unknown done condition {other:?}"))),
        };
        let done = done_spec
            .variables
            .iter()
            .map(|(name, spec)| {
                let r = spec.reference;
                let op = match spec.op.as_str() {
                    "equal" | "eq" => DoneOp::Equal(r),
                    "not-equal" | "ne" => DoneOp::NotEqual(r),
                    "less-than" | "lt" => DoneOp::LessThan(r),
                    "greater-than" | "gt" => DoneOp::GreaterThan(r),
                    "less-or-equal" | "le" => DoneOp::LessOrEqual(r),
                    "greater-or-equal" | "ge" => DoneOp::GreaterOrEqual(r),
                    "zero" => DoneOp::Equal(0.0),
                    "nonzero" => DoneOp::NotEqual(0.0),
                    "negative" => DoneOp::LessThan(0.0),
                    "positive" => DoneOp::GreaterThan(0.0),
                    other => return Err(invalid(format!("done {name:?}: unknown op {other:?}"))),
                };
                Ok((index(name)?, op))
            })
            .collect::<Result<_, Error>>()?;

        let actions = match file.actions {
            None => default_actions(),
            Some(actions) => {
                if actions.is_empty() {
                    return Err(invalid("actions is empty"));
                }
                actions
                    .iter()
                    .map(|combo| {
                        combo.iter().try_fold(Keys::empty(), |keys, name| {
                            parse_button(name)
                                .map(|key| keys | key)
                                .ok_or_else(|| invalid(format!("unknown button {name:?}")))
                        })
                    })
                    .collect::<Result<_, _>>()?
            }
        };

        let frame_skip = file.frame_skip.unwrap_or(1);
        if frame_skip == 0 {
            return Err(invalid("frame_skip must be at least 1"));
        }
        Ok(Scenario {
            variables,
            rewards,
            done,
            done_all,
            start_states,
            actions,
            frame_skip,
            max_episode_frames: file.max_episode_frames.filter(|&frames| frames > 0),
        })
    }

    pub fn variable_names(&self) -> Vec<String> {
        self.variables.iter().map(|var| var.name.clone()).collect()
    }

    /// Weighted change from `prev` to `now`.
    pub fn reward(&self, prev: &[f64], now: &[f64]) -> f64 {
        self.rewards
            .iter()
            .map(|&(i, weight)| weight * (now[i] - prev[i]))
            .sum()
    }

    /// Whether the done conditions hold for `values`.
    pub fn terminated(&self, values: &[f64]) -> bool {
        if self.done.is_empty() {
            return false;
        }
        let mut hits = self.done.iter().map(|&(i, op)| op.holds(values[i]));
        if self.done_all {
            hits.all(|hit| hit)
        } else {
            hits.any(|hit| hit)
        }
    }
}

fn read_state(path: &Path) -> Result<Vec<u8>, Error> {
    let bytes = fs::read(path).map_err(|err| Error::Io {
        path: path.to_owned(),
        err,
    })?;
    Ok(decompress_state(bytes))
}

/// State files are compressed; [`Session::save_state_bytes`] output isn't. Bytes that don't
/// inflate are taken as they are (and rejected on load if they aren't a state either).
fn decompress_state(bytes: Vec<u8>) -> Vec<u8> {
    miniz_oxide::inflate::decompress_to_vec(&bytes).unwrap_or(bytes)
}

/// The result of one scenario step.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub variables: Vec<f64>,
    pub reward: f64,
    pub terminated: bool,
    pub truncated: bool,
}

pub(crate) struct ScenarioState {
    pub scenario: Arc<Scenario>,
    prev: Vec<f64>,
    episode_start: u64,
    rng: u64,
}

/// SplitMix64.
fn next_random(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Session {
    /// Loads a scenario; its variables' current values become the baseline of the first reward,
    /// and the current frame starts the first episode (until [`Session::reset_episode`]).
    pub fn load_scenario(&mut self, scenario: Arc<Scenario>) -> Result<(), Error> {
        let prev = self.read_variables(&scenario)?;
        self.scenario = Some(ScenarioState {
            scenario,
            prev,
            episode_start: self.frame,
            rng: 0x5EED,
        });
        Ok(())
    }

    pub fn scenario(&self) -> Option<&Arc<Scenario>> {
        self.scenario.as_ref().map(|state| &state.scenario)
    }

    /// Starts an episode from one of the scenario's start states, picked at random (`seed`
    /// reseeds the choice), or from a fresh emulator without start states. Agent input is
    /// released.
    pub fn reset_episode(&mut self, seed: Option<u64>) -> Result<Transition, Error> {
        let Some(state) = &mut self.scenario else {
            return Err(Error::NoScenario);
        };
        if let Some(seed) = seed {
            state.rng = seed;
        }
        let scenario = state.scenario.clone();
        if scenario.start_states.is_empty() {
            self.reset()?;
        } else {
            let pick = next_random(&mut state.rng) % scenario.start_states.len() as u64;
            self.load_state_bytes(&scenario.start_states[pick as usize], None)?;
            self.keys = Keys::empty();
            self.touch = None;
        }
        let variables = self.read_variables(&scenario)?;
        let state = self.scenario.as_mut().expect("checked above");
        state.prev = variables.clone();
        state.episode_start = self.frame;
        Ok(Transition {
            terminated: scenario.terminated(&variables),
            variables,
            reward: 0.0,
            truncated: false,
        })
    }

    /// Rereads the variables, and returns the reward since the last call (or episode reset) and
    /// whether the episode is over.
    pub fn scenario_step(&mut self) -> Result<Transition, Error> {
        let Some(state) = &self.scenario else {
            return Err(Error::NoScenario);
        };
        let scenario = state.scenario.clone();
        let variables = self.read_variables(&scenario)?;
        let state = self.scenario.as_mut().expect("checked above");
        let reward = scenario.reward(&state.prev, &variables);
        state.prev.clone_from(&variables);
        let truncated = scenario
            .max_episode_frames
            .is_some_and(|max| self.frame.saturating_sub(state.episode_start) >= max);
        Ok(Transition {
            terminated: scenario.terminated(&variables),
            variables,
            reward,
            truncated,
        })
    }

    fn read_variables(&mut self, scenario: &Scenario) -> Result<Vec<f64>, Error> {
        scenario
            .variables
            .iter()
            .map(|var| {
                memory::read(&mut self.emu, var.cpu, var.addr, var.size)
                    .map(|bytes| var.decode(&bytes))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn var(ty: &str) -> Variable {
        let (kind, size, big_endian) = Variable::parse_type("v", ty).unwrap();
        Variable {
            name: "v".into(),
            cpu: Cpu::Arm9,
            addr: 0,
            kind,
            size,
            big_endian,
        }
    }

    #[test]
    fn decodes_types() {
        assert_eq!(var("<u2").decode(&[0x34, 0x12]), 0x1234 as f64);
        assert_eq!(var(">u2").decode(&[0x12, 0x34]), 0x1234 as f64);
        assert_eq!(var("|i1").decode(&[0xFF]), -1.0);
        assert_eq!(var("i32").decode(&[0xFE, 0xFF, 0xFF, 0xFF]), -2.0);
        assert_eq!(var("<u4").decode(&[0xFF; 4]), u32::MAX as f64);
        assert_eq!(var("<d2").decode(&[0x34, 0x12]), 1234.0);
        assert_eq!(var(">d2").decode(&[0x12, 0x34]), 1234.0);
        assert!(Variable::parse_type("v", "<f4").is_err());
        assert!(Variable::parse_type("v", "u3").is_err());
    }

    #[test]
    fn parses_scenario() {
        let data = r#"{"info": {
            "score": {"address": "0x02002000", "type": "<u4"},
            "lives": {"address": 33562628, "type": "|u1"}
        }}"#;
        let scenario = r#"{
            "reward": {"variables": {"score": {"reward": 0.5}, "lives": 10}},
            "done": {"variables": {"lives": {"op": "zero"}}},
            "actions": [[], ["A", "right"]],
            "frame_skip": 4,
            "max_episode_frames": 100
        }"#;
        let s = Scenario::from_json(data, scenario, Vec::new()).unwrap();
        assert_eq!(s.variable_names(), ["lives", "score"]);
        assert_eq!(s.variables[1].addr, 0x0200_2000);
        assert_eq!(s.variables[0].addr, 0x0200_2004);
        assert_eq!(s.actions, [Keys::empty(), Keys::A | Keys::RIGHT]);
        assert_eq!(s.frame_skip, 4);
        assert_eq!(s.max_episode_frames, Some(100));
        // lives 3 -> 2 (10 each), score 0 -> 100 (0.5 each).
        assert_eq!(s.reward(&[3.0, 0.0], &[2.0, 100.0]), 40.0);
        assert!(!s.terminated(&[1.0, 0.0]));
        assert!(s.terminated(&[0.0, 0.0]));
    }

    #[test]
    fn rejects_bad_scenarios() {
        let data = r#"{"info": {"x": {"address": 0, "type": "u8"}}}"#;
        for scenario in [
            r#"{"reward": {"variables": {"y": 1}}}"#,
            r#"{"done": {"variables": {"x": {"op": "huh"}}}}"#,
            r#"{"actions": [["Z"]]}"#,
            r#"{"actions": []}"#,
            r#"{"frame_skip": 0}"#,
            r#"{"unknown": 1}"#,
        ] {
            assert!(
                Scenario::from_json(data, scenario, Vec::new()).is_err(),
                "{scenario}"
            );
        }
        let s = Scenario::from_json(data, "{}", Vec::new()).unwrap();
        assert_eq!(s.actions, default_actions());
        assert!(!s.terminated(&[0.0]));
    }
}
