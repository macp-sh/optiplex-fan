//! Quiet, smooth fan control for the Dell OptiPlex 7000 Micro. See README.md.

mod controller;
mod hw;
#[cfg(target_os = "linux")]
mod notify;
#[cfg(not(target_os = "linux"))]
mod notify {
    pub fn notify(_: &str) {}
}

use controller::{Command, Controller, Others, Reading, Settings};
use hw::{Fan, Sensors};
use notify::notify;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// The models this has been measured on. Levels and ramp differ between models, so others need --any-model.
const MODELS: [&str; 1] = ["OptiPlex 7000"];
/// Seconds in a row that readings may fail before we give up.
const MAX_MISSED: u32 = 3;
const TICK: Duration = Duration::from_secs(1);
/// SSD and memory temperatures move slowly and cost more to read.
const OTHERS_EVERY: u64 = 10;
const STATUS_EVERY: u64 = 60;

const USAGE: &str = "usage: optiplex-fan <command> [options]

commands:
  run       control the fan until stopped
  release   give the fan back to Dell's automatic control, and exit
  status    print temperatures and fan speed, changing nothing

options for run:
  --quiet-rpm N    speed while the CPU is cool (1700)
  --quiet-temp C   CPU temperature up to which that speed is held (60)
  --max-rpm N      speed reached 5 C below --hot-temp (3200)
  --hot-temp C     average CPU temperature at which Dell takes over (80)
  --resume-temp C  average CPU temperature below which, for a minute, we take it back (65)
  --any-model      run on a model this has not been tested on

options for every command:
  --sysfs DIR      where sysfs is (/sys)";

struct Options {
    command: String,
    settings: Settings,
    any_model: bool,
    sysfs: PathBuf,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut args = args;
    let command = args.next().ok_or(USAGE)?;
    let mut o = Options { command, settings: Settings::default(), any_model: false, sysfs: "/sys".into() };
    while let Some(flag) = args.next() {
        if flag == "--any-model" {
            o.any_model = true;
            continue;
        }
        let value = args.next().ok_or(format!("{flag} needs a value"))?;
        if flag == "--sysfs" {
            o.sysfs = value.into();
            continue;
        }
        let number = value.parse::<f64>().map_err(|_| format!("{flag}: {value} is not a number"))?;
        match flag.as_str() {
            "--quiet-rpm" => o.settings.quiet_rpm = number,
            "--quiet-temp" => o.settings.quiet_temp = number,
            "--max-rpm" => o.settings.max_rpm = number,
            "--hot-temp" => o.settings.hot_temp = number,
            "--resume-temp" => o.settings.resume_temp = number,
            _ => return Err(format!("unknown option {flag}\n\n{USAGE}")),
        }
    }
    o.settings.validate()?;
    Ok(o)
}

fn run(o: Options) -> Result<(), String> {
    let model = hw::model(&o.sysfs);
    if !o.any_model && !MODELS.contains(&model.as_str()) {
        return Err(format!("not tested on this model ({model}): see the README before using --any-model"));
    }
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT, signal_hook::consts::SIGHUP] {
        signal_hook::flag::register(signal, stop.clone()).map_err(|e| format!("signal handler: {e}"))?;
    }

    let mut fan = Fan::find(&o.sysfs)?;
    // The mode cannot be read, and an earlier run may have failed to give the fan back: make sure Dell has it, so that
    // leaving it with Dell is never only an assumption.
    fan.give_back()?;
    let sensors = Sensors::find(&o.sysfs)?;
    let mut controller = Controller::new(o.settings.clone());
    println!("{model}: watching {}, {:?}", sensors.describe(), o.settings);

    let mut others = Others::Cool;
    let mut had_fan: Option<bool> = None;
    let mut missed = 0;
    let mut tick: u64 = 0;
    let mut next = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let read = || -> Result<Reading, String> {
            let others = if tick.is_multiple_of(OTHERS_EVERY) { sensors.others()? } else { others };
            Ok(Reading { cpu: sensors.cpu()?, rpm: fan.rpm()?, others })
        };
        match read() {
            Ok(r) => {
                missed = 0;
                others = r.others;
                let command = controller.step(r)?;
                fan.set(command)?;

                let ours = command != Command::Dell;
                if had_fan != Some(ours) {
                    let who = if ours { "holding the fan" } else { "Dell has the fan" };
                    println!(
                        "{who}: CPU {} C, average {:.0} C, fan {} RPM, SSD and memory {:?}",
                        r.cpu,
                        controller.average(),
                        r.rpm,
                        r.others
                    );
                    had_fan = Some(ours);
                }
                if tick.is_multiple_of(STATUS_EVERY) {
                    let aim = controller.target().map_or("Dell's control".into(), |t| format!("aiming for {t:.0}"));
                    notify(&format!("STATUS=CPU {:.0} C, fan {} RPM, {aim}", controller.average(), r.rpm));
                }
                if tick == 0 {
                    notify("READY=1");
                }
                tick += 1;
            }
            Err(e) => {
                missed += 1;
                eprintln!("reading {missed} of {MAX_MISSED} missed: {e}");
                if missed >= MAX_MISSED {
                    return Err("sensors cannot be read".into());
                }
            }
        }
        // Only a finished pass counts as alive.
        notify("WATCHDOG=1");
        next += TICK;
        let now = Instant::now();
        if next > now {
            sleep(next - now);
        } else {
            next = now;
        }
    }
    println!("stopping");
    fan.give_back()
}

fn status(o: Options) -> Result<(), String> {
    let sensors = Sensors::find(&o.sysfs)?;
    let fan = Fan::find(&o.sysfs)?;
    println!(
        "{}: CPU {} C, fan {} RPM, SSD and memory {:?}",
        hw::model(&o.sysfs),
        sensors.cpu()?,
        fan.rpm()?,
        sensors.others()?
    );
    Ok(())
}

fn main() -> ExitCode {
    let result = parse(std::env::args().skip(1)).and_then(|o| match o.command.as_str() {
        "run" => run(o),
        "release" => Fan::find(&o.sysfs)?.give_back(),
        "status" => status(o),
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    });
    // run has returned, so its Fan has been dropped and Dell has control.
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
