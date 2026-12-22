# The failsafes under a real systemd, with a fake sysfs: a crash, a hang and a stop each end with Dell in control.
{ module }:
{
  name = "optiplex-fan";
  nodes.machine = { config, lib, ... }: {
    imports = [ module ];
    services.optiplex-fan = { enable = true; extraArgs = [ "--sysfs" "/fake" ]; };
    # release takes the same fake; the restart waits longer than the test's checks.
    systemd.services.optiplex-fan = {
      serviceConfig = {
        ExecStopPost = lib.mkForce [ "" "${lib.getExe config.services.optiplex-fan.package} release --sysfs /fake" ];
        ReadWritePaths = [ "/fake" ];
      };
      unitConfig.ConditionPathExists = "/fake";
    };
  };
  testScript = ''
    fan = "/fake/class/hwmon/hwmon1"
    machine.wait_for_unit("multi-user.target")
    machine.succeed(
        "mkdir -p /fake/class/dmi/id /fake/class/hwmon/hwmon0 " + fan,
        "echo OptiPlex 7000 > /fake/class/dmi/id/product_name",
        "echo coretemp > /fake/class/hwmon/hwmon0/name",
        "echo 50000 > /fake/class/hwmon/hwmon0/temp1_input",
        f"echo dell_smm > {fan}/name; echo 1700 > {fan}/fan1_input; echo 0 > {fan}/pwm1; echo 2 > {fan}/pwm1_enable",
    )

    def ours():
        machine.succeed("systemctl reset-failed optiplex-fan; systemctl start optiplex-fan")
        machine.wait_until_succeeds(f"grep -qx 1 {fan}/pwm1_enable", timeout=20)

    def dells(timeout):
        machine.wait_until_succeeds(f"grep -qx 2 {fan}/pwm1_enable", timeout=timeout)

    with subtest("a crash"):
        ours()
        machine.succeed("systemctl kill --signal=SIGKILL optiplex-fan")
        dells(10)

    with subtest("a hang: the watchdog"):
        ours()
        machine.succeed("systemctl kill --signal=SIGSTOP optiplex-fan")
        dells(40)
        machine.succeed("journalctl -u optiplex-fan | grep -i watchdog")

    with subtest("it starts again by itself"):
        machine.wait_until_succeeds(f"grep -qx 1 {fan}/pwm1_enable", timeout=60)

    with subtest("a stop"):
        machine.succeed("systemctl stop optiplex-fan")
        dells(1)
  '';
}
