//! Tear model-test host for Liwan's Rust services.
//!
//! Each test in this binary drives one real Liwan service through a named host.
//! Tear owns the seeds, the action choices and the shrinking.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tear_host::{serve_tests, Choice, ErasedTest, Failure, Host, HostCtx, Hosts, Sent, Test, TestInfo, World};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
enum SmokeAction {
    Noop,
}

struct SmokeApp;

struct SmokeHost;

impl Host for SmokeHost {
    type App = SmokeApp;
    type Action = SmokeAction;
    type Reply = u64;
    type Snap = Value;

    fn open(&self, _ctx: &HostCtx) -> Result<Self::App, Failure> {
        Ok(SmokeApp)
    }

    fn act(&self, _app: &mut Self::App, _action: Self::Action, _ctx: &HostCtx) -> Result<Self::Reply, Failure> {
        Ok(liwan::PASSWORD_MIN_LENGTH as u64)
    }
}

struct SmokeTest;

impl Test for SmokeTest {
    type State = ();
    type Action = SmokeAction;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "smoke".to_owned(),
            description: Some("toolchain check".to_owned()),
            max_steps: Some(4),
            bug: None,
            services: None,
            hosts: vec!["smoke".to_owned()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("smoke", SmokeHost)
    }

    fn state(&self) {}

    fn choices(&self, _w: &World<'_, Self::State>) -> Vec<Choice<Self::Action>> {
        vec![Choice::exact(SmokeAction::Noop)]
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: Self::Action) -> Result<(), Failure> {
        w.send("smoke", action);
        Ok(())
    }
}

fn main() {
    let tests: Vec<Box<dyn ErasedTest>> = vec![Box::new(SmokeTest)];
    if let Err(err) = serve_tests(tests) {
        eprintln!("liwan tear host: {err}");
        std::process::exit(1);
    }
}
