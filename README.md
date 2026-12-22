# optiplex-fan

[![ci](https://github.com/macp-sh/optiplex-fan/actions/workflows/ci.yml/badge.svg)](https://github.com/macp-sh/optiplex-fan/actions/workflows/ci.yml)
[![MIT licence](https://img.shields.io/badge/licence-MIT-blue)](LICENSE)

optiplex-fan is a Linux service that decreases the fan speed of the Dell OptiPlex 7000 Micro.

When the CPU is cool, the Dell firmware operates the fan at 2,000 RPM or more. optiplex-fan operates it at 1,700 RPM.
When the CPU becomes hot, or if there is a failure, the Dell firmware controls the fan again.

![Fan speed by CPU temperature. Dell firmware: 2,000 RPM at 44 °C, 3,300 RPM at 79 °C. optiplex-fan: 1,700 RPM to 60 °C, then an increase to 3,500 RPM at 75 °C. The Dell firmware controls the fan from 80 °C.](docs/fan-curve.svg)

<sub>Dell: median of one week of data from two computers, and of the tests above 80 °C. optiplex-fan: target speed.</sub>

## Test results

Test computer: OptiPlex 7000 Micro, Intel i5-12500T.

| Condition | Fan control | Fan speed | CPU temperature |
|---|---|---|---|
| Continuous 12 W load | Dell firmware | 2,520 RPM | 51 °C to 54 °C |
| Continuous 12 W load | optiplex-fan | 1,720 RPM | 56 °C to 61 °C |
| Full load for 10 minutes | Dell firmware | 3,260 RPM to 4,470 RPM | 80 °C maximum |
| Full load for 8 minutes, on two computers | optiplex-fan | 3,290 RPM to 3,630 RPM | 86 °C maximum |
| Ten full loads of 45 seconds, on two computers | optiplex-fan | 1,730 RPM to 3,630 RPM | 89 °C maximum |

**The CPU did not decrease its speed because of heat in these tests.** The CPU recorded zero thermal throttle events.
The highest temperature in all tests was 89 °C. Thermal throttle starts at 100 °C.

At continuous full load, the Intel power limit decreases the CPU speed after approximately 30 seconds. optiplex-fan does
not change this limit.

## Operation

| CPU temperature | Control | Fan speed |
|---|---|---|
| 60 °C or less | optiplex-fan | 1,700 RPM |
| 60 °C to 75 °C | optiplex-fan | 1,700 RPM to 3,500 RPM |
| 75 °C to 80 °C | optiplex-fan | 3,500 RPM |
| 80 °C or more | Dell firmware | Set by the Dell firmware |

optiplex-fan uses the average CPU temperature of the last 30 seconds. Thus, the fan speed increases gradually during a
short load. The speed decreases more slowly than it increases.

At more than 70 °C, optiplex-fan usually operates the fan faster than the Dell firmware. This keeps the average
CPU temperature below 80 °C during a long load. If the average becomes higher, the Dell firmware can increase the fan speed to more than 4,000 RPM.

The Dell firmware controls the fan when one of these conditions occurs:

- The average CPU temperature is 80 °C.
- The CPU temperature is 90 °C or more for 3 seconds.
- The SSD temperature is 70 °C.
- The memory temperature is 75 °C.

optiplex-fan controls the fan again when all of these conditions are true for 60 seconds:

- The average CPU temperature is less than 65 °C.
- The SSD temperature is less than 65 °C.
- The memory temperature is less than 70 °C.

optiplex-fan monitors the SSD and the memory only if Linux has sensors for them.

## Failure modes

In each of these failure modes, the Dell firmware controls the fan again:

| Failure mode | Action |
|---|---|
| A sensor gives no data 3 times in sequence | optiplex-fan releases the fan and stops |
| The fan speed is 0 RPM for 5 seconds | optiplex-fan releases the fan and stops |
| The fan speed is incorrect by 600 RPM for 30 seconds | optiplex-fan releases the fan and stops |
| optiplex-fan stops suddenly | systemd releases the fan |
| optiplex-fan does not respond for 15 seconds | systemd stops optiplex-fan and releases the fan |

systemd starts optiplex-fan again after 30 seconds. After 10 failures in one hour, systemd does not start it again.

> [!WARNING]
> optiplex-fan cannot release the fan if Linux stops, or if the Dell firmware does not accept the command. The fan then
> stays at its last setting. If the CPU becomes too hot, it decreases its own speed.

## Installation

You must have:

- systemd
- Git
- Rust
- The Linux drivers `coretemp` and `dell_smm_hwmon`

1. Stop all other fan control software, for example fancontrol or i8kmon.

2. Build and install optiplex-fan:

   ```sh
   git clone https://github.com/macp-sh/optiplex-fan
   cd optiplex-fan
   cargo build --release
   sudo install -m 755 target/release/optiplex-fan /usr/local/bin/
   sudo install -m 644 systemd/optiplex-fan.service /etc/systemd/system/
   ```

3. Load the drivers:

   ```sh
   printf 'coretemp\ndell_smm_hwmon\n' | sudo tee /etc/modules-load.d/optiplex-fan.conf
   sudo modprobe -a coretemp dell_smm_hwmon
   ```

4. Make sure that this command shows the CPU temperature and the fan speed:

   ```sh
   optiplex-fan status
   ```

5. Start the service:

   ```sh
   sudo systemctl daemon-reload
   sudo systemctl enable --now optiplex-fan
   ```

### NixOS

1. Add the flake input, and pass `inputs` to your modules:

   ```nix
   inputs.optiplex-fan.url = "github:macp-sh/optiplex-fan";
   ```

2. Add the module to the configuration of the computer:

   ```nix
   { inputs, ... }:
   {
     imports = [ inputs.optiplex-fan.nixosModules.default ];
     services.optiplex-fan.enable = true;
   }
   ```

To change the settings, use `services.optiplex-fan.extraArgs`.

## Commands

| Command | Result |
|---|---|
| `optiplex-fan status` | Shows the temperatures and the fan speed |
| `systemctl status optiplex-fan` | Shows the status of the service |
| `sudo systemctl disable --now optiplex-fan` | Stops the service and releases the fan |

## Settings

| Option | Default | Function |
|---|---|---|
| `--quiet-rpm` | 1700 | Sets the minimum target speed |
| `--quiet-temp` | 60 | Sets the temperature at which the speed starts to increase |
| `--max-rpm` | 3500 | Sets the maximum target speed, which starts 5 °C below `--hot-temp` |
| `--hot-temp` | 80 | Sets the average temperature at which the Dell firmware controls the fan |
| `--resume-temp` | 65 | Sets the temperature at which optiplex-fan controls the fan again |

1. Open the service settings:

   ```sh
   sudo systemctl edit optiplex-fan
   ```

2. Add the options to the `run` command. This example sets the minimum target speed to 1,800 RPM:

   ```ini
   [Service]
   ExecStart=
   ExecStart=/usr/local/bin/optiplex-fan run --quiet-rpm 1800
   ```

3. Start the service again:

   ```sh
   sudo systemctl restart optiplex-fan
   ```

## Speed control

The Dell firmware gives Linux two fan speeds: low (1,000 RPM) and high (4,200 RPM). The fan changes from one speed to the
other in approximately 15 seconds.

Each second, optiplex-fan selects low or high. The fan does not have time to get to the selected speed. Thus, the fan
speed stays between low and high, near the target speed.

![Fan speed for five minutes. Dell firmware: approximately 2,554 RPM. optiplex-fan: a decrease to 1,700 RPM in less than one minute, then approximately 1,720 RPM.](docs/holding-steady.svg)

<sub>Dell: the five minutes before optiplex-fan started, on the same computer.</sub>

## Other models

optiplex-fan operates only on the OptiPlex 7000. Other models can have different fan speeds.

To do a test on a different model:

1. Start optiplex-fan in a terminal:

   ```sh
   sudo optiplex-fan run --any-model
   ```

2. Apply a load to the CPU.
3. Monitor the CPU temperature and the fan speed.
4. To stop the test, push Ctrl+C.

## Credits

The [dell-mff-fan-controller](https://github.com/despotix/dell-mff-fan-controller) project measured the fan speeds of the
OptiPlex 7080 Micro. optiplex-fan uses ideas from that project.
