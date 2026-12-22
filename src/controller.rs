//! Decides, once a second, what the fan should do. No I/O, so all of it is tested without hardware.
//!
//! The firmware offers two usable manual levels: low (about 1,000 RPM) and high (about 4,200 RPM). It ramps between
//! them over 15 seconds or so rather than jumping, so switching once a second holds a speed in between. A slow PI loop
//! sets the share of seconds spent on high, and an accumulator spreads those seconds evenly.

/// Seconds the CPU must stay at the hot temperature before Dell takes over: single one-second spikes are common.
const HOT_SECONDS: u32 = 3;
/// This far above the hot temperature, Dell takes over at once.
const VERY_HOT_MARGIN: f64 = 10.0;
/// Seconds everything must stay cool before we take the fan back from Dell.
const COOL_SECONDS: u32 = 60;
/// Time constant of the temperature average, in seconds.
const SMOOTHING: f64 = 30.0;
/// How fast the target speed may move, in RPM per second. The fan itself manages 100 or more.
const TARGET_SLEW: f64 = 40.0;
/// Errors this small are left alone: the firmware moves the fan in steps of about 30 RPM, and chasing them is audible.
const DEADBAND: f64 = 40.0;
/// Loop gains, in share of high per RPM of error. Tuned on an OptiPlex 7000 Micro, whose fan answers about 3 s late.
const KP: f64 = 0.0005;
const KI: f64 = 0.00002;
/// The share of high that roughly holds a steady speed: where the integral starts.
const BALANCE: f64 = 0.35;
/// The fan is not following us when it is this far off target for this long.
const LOST_RPM: f64 = 600.0;
const LOST_SECONDS: u32 = 30;
const STOPPED_SECONDS: u32 = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Speed held while the CPU is at or below quiet_temp.
    pub quiet_rpm: f64,
    pub quiet_temp: f64,
    /// Speed reached at hot_temp, where Dell takes over.
    pub max_rpm: f64,
    pub hot_temp: f64,
    /// Below this, for a minute, we take the fan back.
    pub resume_temp: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { quiet_rpm: 1700.0, quiet_temp: 60.0, max_rpm: 3000.0, hot_temp: 75.0, resume_temp: 65.0 }
    }
}

impl Settings {
    /// Refuse settings that could cook the machine or that the fan cannot follow.
    pub fn validate(&self) -> Result<(), String> {
        let all = [self.quiet_rpm, self.quiet_temp, self.max_rpm, self.hot_temp, self.resume_temp];
        if all.iter().any(|v| !v.is_finite()) {
            return Err("every setting must be a finite number".into());
        }
        if !(1300.0..=3500.0).contains(&self.quiet_rpm) || !(1300.0..=3500.0).contains(&self.max_rpm) {
            return Err("speeds must be between 1300 and 3500 RPM".into());
        }
        if self.max_rpm < self.quiet_rpm {
            return Err("max-rpm must not be below quiet-rpm".into());
        }
        if !(30.0..=85.0).contains(&self.hot_temp) {
            return Err("hot-temp must be between 30 and 85".into());
        }
        if self.quiet_temp >= self.hot_temp || self.resume_temp >= self.hot_temp {
            return Err("quiet-temp and resume-temp must be below hot-temp".into());
        }
        Ok(())
    }

    fn speed_for(&self, temp: f64) -> f64 {
        let x = ((temp - self.quiet_temp) / (self.hot_temp - self.quiet_temp)).clamp(0.0, 1.0);
        self.quiet_rpm + x * (self.max_rpm - self.quiet_rpm)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// Dell's own automatic control.
    Dell,
    Low,
    High,
}

/// How hot the other watched parts (SSD, memory) are, against their own limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Others {
    Cool,
    /// Below the limit, but not by enough to take the fan back.
    Warm,
    Hot,
}

#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub cpu: f64,
    pub rpm: f64,
    pub others: Others,
}

pub struct Controller {
    settings: Settings,
    manual: bool,
    average: Option<f64>,
    hot_for: u32,
    cool_for: u32,
    target: f64,
    integral: f64,
    accumulator: f64,
    lost_for: u32,
    stopped_for: u32,
}

impl Controller {
    pub fn new(settings: Settings) -> Self {
        Controller {
            settings,
            manual: false,
            average: None,
            hot_for: 0,
            // A cool machine is taken over at once at start; only a handover has to be waited out.
            cool_for: COOL_SECONDS,
            target: 0.0,
            integral: BALANCE,
            accumulator: 0.0,
            lost_for: 0,
            stopped_for: 0,
        }
    }

    /// The speed being aimed for, or None while Dell has the fan.
    pub fn target(&self) -> Option<f64> {
        self.manual.then_some(self.target)
    }

    pub fn average(&self) -> f64 {
        self.average.unwrap_or(0.0)
    }

    /// One second's decision. An error means the fan is not doing as it is told: give it back and stop.
    pub fn step(&mut self, r: Reading) -> Result<Command, String> {
        let average = self.average.map_or(r.cpu, |a| a + (r.cpu - a) / SMOOTHING);
        self.average = Some(average);

        self.hot_for = if r.cpu >= self.settings.hot_temp { self.hot_for + 1 } else { 0 };
        // The average too: a load that dips below the limit every other second is still hot.
        let hot = self.hot_for >= HOT_SECONDS
            || average >= self.settings.hot_temp
            || r.cpu >= self.settings.hot_temp + VERY_HOT_MARGIN
            || r.others == Others::Hot;
        if hot {
            self.manual = false;
            self.cool_for = 0;
            return Ok(Command::Dell);
        }

        if !self.manual {
            let cool =
                average < self.settings.resume_temp && r.cpu < self.settings.hot_temp && r.others == Others::Cool;
            self.cool_for = if cool { self.cool_for + 1 } else { 0 };
            if self.cool_for < COOL_SECONDS {
                return Ok(Command::Dell);
            }
            self.manual = true;
            // From wherever Dell left it, so taking over is a glide and not a jump.
            self.target = r.rpm.clamp(self.settings.quiet_rpm, self.settings.max_rpm);
            self.integral = BALANCE;
            self.accumulator = 0.0;
            self.lost_for = 0;
            self.stopped_for = 0;
        }

        let wanted = self.settings.speed_for(average);
        self.target += (wanted - self.target).clamp(-TARGET_SLEW, TARGET_SLEW);
        let error = self.target - r.rpm;

        self.stopped_for = if r.rpm <= 0.0 { self.stopped_for + 1 } else { 0 };
        if self.stopped_for >= STOPPED_SECONDS {
            return Err(format!("the fan has read 0 RPM for {STOPPED_SECONDS} s"));
        }
        self.lost_for = if error.abs() > LOST_RPM { self.lost_for + 1 } else { 0 };
        if self.lost_for >= LOST_SECONDS {
            return Err(format!("the fan is not following: {} RPM, wanted {}", r.rpm.round(), self.target.round()));
        }

        let mut share = self.integral;
        if error.abs() > DEADBAND {
            self.integral = (self.integral + KI * error).clamp(0.2, 0.8);
            share = (self.integral + KP * error).clamp(0.0, 1.0);
        }
        self.accumulator += share;
        if self.accumulator >= 1.0 {
            self.accumulator -= 1.0;
            Ok(Command::High)
        } else {
            Ok(Command::Low)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// A fan that ramps towards low or high at a limited rate, a few seconds late and in 28 RPM steps, as measured.
    struct Plant {
        rpm: f64,
        up: f64,
        down: f64,
        delayed: VecDeque<Command>,
    }

    impl Plant {
        fn new(rpm: f64, up: f64, down: f64) -> Self {
            Plant { rpm, up, down, delayed: VecDeque::from(vec![Command::Low; 3]) }
        }
        fn apply(&mut self, c: Command) {
            self.delayed.push_back(c);
            match self.delayed.pop_front().unwrap() {
                Command::High => self.rpm = (self.rpm + self.up).min(4200.0),
                Command::Low => self.rpm = (self.rpm - self.down).max(990.0),
                Command::Dell => self.rpm += (2600.0 - self.rpm).clamp(-self.down, self.up),
            }
        }
        fn read(&self) -> f64 {
            (self.rpm / 28.0).round() * 28.0
        }
    }

    fn reading(cpu: f64, rpm: f64) -> Reading {
        Reading { cpu, rpm, others: Others::Cool }
    }

    #[test]
    fn holds_a_speed_between_the_levels() {
        for (up, down) in [(190.0, 100.0), (120.0, 120.0), (250.0, 90.0)] {
            for (cpu, want) in [(50.0, 1700.0), (67.5, 2350.0)] {
                let mut c = Controller::new(Settings { resume_temp: 70.0, ..Default::default() });
                let mut p = Plant::new(2600.0, up, down);
                let mut seen = vec![];
                for t in 0..900 {
                    let cmd = c.step(reading(cpu, p.read())).unwrap();
                    assert_ne!(cmd, Command::Dell);
                    p.apply(cmd);
                    if t > 300 {
                        seen.push(p.rpm);
                    }
                }
                let mean = seen.iter().sum::<f64>() / seen.len() as f64;
                assert!((mean - want).abs() < 80.0, "mean {mean} for {want}, up {up} down {down}");
                assert!(
                    seen.iter().all(|r| (r - want).abs() < 350.0),
                    "swings too far for {want}, up {up} down {down}"
                );
            }
        }
    }

    #[test]
    fn a_brief_spike_changes_nothing_and_a_lasting_one_hands_over() {
        let mut c = Controller::new(Settings::default());
        assert_ne!(c.step(reading(50.0, 1700.0)).unwrap(), Command::Dell);
        assert_ne!(c.step(reading(80.0, 1700.0)).unwrap(), Command::Dell);
        assert_ne!(c.step(reading(80.0, 1700.0)).unwrap(), Command::Dell);
        assert_ne!(c.step(reading(50.0, 1700.0)).unwrap(), Command::Dell);
        for _ in 0..2 {
            assert_ne!(c.step(reading(76.0, 1700.0)).unwrap(), Command::Dell);
        }
        assert_eq!(c.step(reading(76.0, 1700.0)).unwrap(), Command::Dell);
    }

    #[test]
    fn a_load_that_keeps_dipping_below_the_limit_still_hands_over() {
        let mut c = Controller::new(Settings::default());
        let temps = [83.0, 84.0, 74.0];
        let handed_over =
            (0..300).any(|i| c.step(reading(temps[i % 3], 1700.0)).unwrap_or(Command::Low) == Command::Dell);
        assert!(handed_over);
    }

    #[test]
    fn very_hot_or_a_hot_ssd_hands_over_at_once() {
        let mut c = Controller::new(Settings::default());
        assert_ne!(c.step(reading(50.0, 1700.0)).unwrap(), Command::Dell);
        assert_eq!(c.step(reading(85.0, 1700.0)).unwrap(), Command::Dell);
        let mut c = Controller::new(Settings::default());
        assert_eq!(c.step(Reading { others: Others::Hot, ..reading(50.0, 1700.0) }).unwrap(), Command::Dell);
    }

    #[test]
    fn takes_the_fan_back_only_after_a_cool_minute() {
        let mut c = Controller::new(Settings::default());
        assert_eq!(c.step(reading(90.0, 2600.0)).unwrap(), Command::Dell);
        let mut waited = 0;
        while c.step(reading(50.0, 2600.0)).unwrap() == Command::Dell {
            waited += 1;
            assert!(waited < 300, "never took the fan back");
        }
        assert!(waited >= 59, "took it back after {waited} s");
        // Warm memory keeps it with Dell.
        let mut c = Controller::new(Settings::default());
        c.step(reading(90.0, 2600.0)).unwrap();
        for _ in 0..300 {
            let r = Reading { others: Others::Warm, ..reading(50.0, 2600.0) };
            assert_eq!(c.step(r).unwrap(), Command::Dell);
        }
    }

    #[test]
    fn starting_hot_leaves_it_with_dell() {
        let mut c = Controller::new(Settings::default());
        assert_eq!(c.step(reading(72.0, 2600.0)).unwrap(), Command::Dell);
    }

    #[test]
    fn a_stopped_or_disobedient_fan_is_an_error() {
        let mut c = Controller::new(Settings::default());
        assert!((0..10).any(|_| c.step(reading(50.0, 0.0)).is_err()));
        let mut c = Controller::new(Settings::default());
        assert!((0..120).any(|_| c.step(reading(50.0, 4000.0)).is_err()));
    }

    #[test]
    fn unsafe_settings_are_refused() {
        assert!(Settings::default().validate().is_ok());
        for bad in [
            Settings { quiet_rpm: 900.0, ..Default::default() },
            Settings { max_rpm: 1500.0, ..Default::default() },
            Settings { hot_temp: 95.0, ..Default::default() },
            Settings { resume_temp: 80.0, ..Default::default() },
            Settings { quiet_temp: f64::NAN, ..Default::default() },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }
}
