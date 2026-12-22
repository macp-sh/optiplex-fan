//! The failsafes, on the real binary and a fake sysfs: however it ends, pwm1_enable is left at 2, Dell's control.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_optiplex-fan");

struct Fake(PathBuf);

impl Fake {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("optiplex-fan-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let f = Fake(root);
        f.put("class/dmi/id/product_name", "OptiPlex 7000");
        f.put("class/hwmon/hwmon0/name", "coretemp");
        f.put("class/hwmon/hwmon0/temp1_input", "50000");
        f.put("class/hwmon/hwmon3/name", "dell_smm");
        f.put("class/hwmon/hwmon3/fan1_input", "1700");
        f.put("class/hwmon/hwmon3/pwm1", "0");
        f.put("class/hwmon/hwmon3/pwm1_enable", "2");
        f
    }
    fn put(&self, path: &str, value: &str) {
        let p = self.0.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, format!("{value}\n")).unwrap();
    }
    fn mode(&self) -> String {
        fs::read_to_string(self.0.join("class/hwmon/hwmon3/pwm1_enable")).unwrap().trim().to_string()
    }
    fn command(&self, what: &str) -> Command {
        let mut c = Command::new(BIN);
        c.arg(what).arg("--sysfs").arg(&self.0).stdout(Stdio::null()).stderr(Stdio::null());
        c
    }
    fn running(&self) -> Child {
        let child = self.command("run").spawn().unwrap();
        wait(|| self.mode() == "1");
        child
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wait(done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out");
        sleep(Duration::from_millis(50));
    }
}

fn signal(child: &Child, name: &str) {
    assert!(Command::new("kill").arg(name).arg(child.id().to_string()).status().unwrap().success());
}

#[test]
fn stopping_gives_the_fan_back() {
    let f = Fake::new("term");
    let mut child = f.running();
    signal(&child, "-TERM");
    assert!(child.wait().unwrap().success());
    assert_eq!(f.mode(), "2");
}

#[test]
fn losing_the_cpu_sensor_gives_the_fan_back_and_fails() {
    let f = Fake::new("sensor");
    let mut child = f.running();
    f.put("class/hwmon/hwmon0/temp1_input", "0");
    assert!(!child.wait().unwrap().success());
    assert_eq!(f.mode(), "2");
}

#[test]
fn a_stopped_fan_gives_it_back_and_fails() {
    let f = Fake::new("stopped");
    let mut child = f.running();
    f.put("class/hwmon/hwmon3/fan1_input", "0");
    assert!(!child.wait().unwrap().success());
    assert_eq!(f.mode(), "2");
}

#[test]
fn getting_hot_gives_the_fan_back_and_keeps_running() {
    let f = Fake::new("hot");
    let mut child = f.running();
    f.put("class/hwmon/hwmon0/temp1_input", "90000");
    wait(|| f.mode() == "2");
    assert!(child.try_wait().unwrap().is_none());
    signal(&child, "-TERM");
    child.wait().unwrap();
    assert_eq!(f.mode(), "2");
}

/// Nothing in a killed process can run, so systemd's ExecStopPost runs release.
#[test]
fn release_cleans_up_after_a_kill() {
    let f = Fake::new("kill");
    let mut child = f.running();
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(f.mode(), "1");
    assert!(f.command("release").status().unwrap().success());
    assert_eq!(f.mode(), "2");
}

/// A failed release can leave the fan in manual mode; a start on a warm machine, which leaves it with Dell, must fix that.
#[test]
fn a_warm_start_puts_dell_in_control() {
    let f = Fake::new("warm");
    f.put("class/hwmon/hwmon0/temp1_input", "70000");
    f.put("class/hwmon/hwmon3/pwm1_enable", "1");
    let mut child = f.command("run").spawn().unwrap();
    wait(|| f.mode() == "2");
    sleep(Duration::from_secs(2));
    assert_eq!(f.mode(), "2");
    signal(&child, "-TERM");
    child.wait().unwrap();
}

#[test]
fn an_unknown_model_is_refused() {
    let f = Fake::new("model");
    f.put("class/dmi/id/product_name", "Latitude 5480");
    assert!(!f.command("run").status().unwrap().success());
    assert_eq!(f.mode(), "2");
    assert!(Path::new(BIN).exists());
}
