//! The machine: hwmon sensors and the fan, through sysfs. hwmon numbers change from boot to boot, so chips are found by
//! name.

use crate::controller::{Command, Others};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;

/// Limits for the parts cooled by the same airflow, in degrees: Dell takes over at the limit, and we wait for WARM_MARGIN
/// below it before taking the fan back.
const SSD_HOT: f64 = 70.0;
const MEMORY_HOT: f64 = 75.0;
const WARM_MARGIN: f64 = 5.0;

fn chips(sysfs: &Path, name: &str) -> Vec<PathBuf> {
    let Ok(dir) = fs::read_dir(sysfs.join("class/hwmon")) else { return vec![] };
    let mut found: Vec<PathBuf> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| fs::read_to_string(p.join("name")).is_ok_and(|n| n.trim() == name))
        .collect();
    found.sort();
    found
}

fn read_number(path: &Path) -> Result<f64, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    text.trim().parse::<i64>().map(|n| n as f64).map_err(|e| format!("{}: {e}", path.display()))
}

/// A temperature in degrees. Values no working sensor gives are errors, not readings.
fn read_temp(path: &Path) -> Result<f64, String> {
    let t = read_number(path)? / 1000.0;
    if t > 0.0 && t < 125.0 { Ok(t) } else { Err(format!("{}: {t} C is not believable", path.display())) }
}

pub fn model(sysfs: &Path) -> String {
    fs::read_to_string(sysfs.join("class/dmi/id/product_name")).unwrap_or_default().trim().to_string()
}

pub struct Sensors {
    cpu: PathBuf,
    others: Vec<(PathBuf, f64)>,
}

impl Sensors {
    pub fn find(sysfs: &Path) -> Result<Self, String> {
        let cpu = chips(sysfs, "coretemp")
            .into_iter()
            .map(|c| c.join("temp1_input"))
            .find(|p| p.exists())
            .ok_or("no coretemp sensor: is the coretemp module loaded?")?;
        let mut others = vec![];
        for (chip, limit) in [("nvme", SSD_HOT), ("jc42", MEMORY_HOT)] {
            for c in chips(sysfs, chip) {
                let p = c.join("temp1_input");
                if read_temp(&p).is_ok() {
                    others.push((p, limit));
                }
            }
        }
        Ok(Sensors { cpu, others })
    }

    pub fn describe(&self) -> String {
        format!("CPU and {} SSD or memory sensors", self.others.len())
    }

    pub fn cpu(&self) -> Result<f64, String> {
        read_temp(&self.cpu)
    }

    pub fn others(&self) -> Result<Others, String> {
        let mut state = Others::Cool;
        for (path, limit) in &self.others {
            let t = read_temp(path)?;
            if t >= *limit {
                return Ok(Others::Hot);
            }
            if t >= limit - WARM_MARGIN {
                state = Others::Warm;
            }
        }
        Ok(state)
    }
}

/// The fan, through dell_smm_hwmon (https://docs.kernel.org/hwmon/dell-smm-hwmon.html). Dropping it, which includes a
/// panic, gives it back to Dell.
pub struct Fan {
    dir: PathBuf,
    current: Command,
}

impl Fan {
    pub fn find(sysfs: &Path) -> Result<Self, String> {
        let dir = chips(sysfs, "dell_smm")
            .into_iter()
            .find(|c| c.join("pwm1_enable").exists() && c.join("fan1_input").exists())
            .ok_or("no dell_smm fan with pwm1_enable: is dell_smm_hwmon loaded, and does it support this model?")?;
        Ok(Fan { dir, current: Command::Dell })
    }

    pub fn rpm(&self) -> Result<f64, String> {
        read_number(&self.dir.join("fan1_input"))
    }

    fn write(&self, name: &str, value: &str) -> io::Result<()> {
        // Never create: a missing file is a missing driver.
        fs::OpenOptions::new().write(true).truncate(true).open(self.dir.join(name))?.write_all(value.as_bytes())
    }

    /// Writes only on a change: every write is a firmware call, and may kick the fan.
    pub fn set(&mut self, command: Command) -> Result<(), String> {
        if command == self.current {
            return Ok(());
        }
        let level = match command {
            Command::Dell => return self.give_back(),
            Command::Low => "128",
            Command::High => "255",
        };
        let from_dell = self.current == Command::Dell;
        // Before the first write, so that a failure between the two still gives the fan back.
        self.current = command;
        if from_dell {
            self.write("pwm1_enable", "1").map_err(|e| format!("pwm1_enable: {e}"))?;
        }
        self.write("pwm1", level).map_err(|e| format!("pwm1: {e}"))
    }

    /// Hand the fan to Dell's automatic control, trying hard: this is what every failure ends in.
    pub fn give_back(&mut self) -> Result<(), String> {
        let mut last = String::new();
        for attempt in 0..5 {
            if attempt > 0 {
                sleep(Duration::from_millis(200));
            }
            match self.write("pwm1_enable", "2") {
                Ok(()) => {
                    self.current = Command::Dell;
                    return Ok(());
                }
                Err(e) => last = format!("pwm1_enable: {e}"),
            }
        }
        Err(format!("could not give the fan back to Dell: {last}"))
    }
}

impl Drop for Fan {
    fn drop(&mut self) {
        if self.current != Command::Dell
            && let Err(e) = self.give_back()
        {
            eprintln!("{e}");
        }
    }
}
