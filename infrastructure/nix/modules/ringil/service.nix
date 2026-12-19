{
  pkgs,
  lib,
  config,
  ...
}: let
  ringilPkg = pkgs.callPackage ./package.nix {};
  doraCli = pkgs.callPackage ./dora-cli.nix {};
  dataflow = pkgs.writeText "ringil-dataflow.yml" ''
    nodes:
      - id: ringil_bridge
        path: ${ringilPkg}/bin/ringil-bridge
        inputs:
          tick: dora/timer/millis/50
        outputs:
          - thermal_state
  '';
in {
  systemd.services.ringil = {
    description = "Ringil local telemetry analysis";
    wantedBy = lib.optionals (config.ringil.env.mode == "dev") ["multi-user.target"];
    after = ["ringil-zenoh.service"];
    wants = ["ringil-zenoh.service"];

    environment = {
      ROS_DOMAIN_ID = "42";
      AMENT_PREFIX_PATH = "${pkgs.rosPackages.lyrical.std-msgs}";
      ZENOH_SESSION_CONFIG_URI = config.environment.variables.ZENOH_SESSION_CONFIG_URI;
      HOME = "/run/ringil";
    };

    serviceConfig = {
      ExecStart = "${doraCli}/bin/dora run ${dataflow} --log-format json";
      Restart = "on-failure";
      RestartSec = "3s";
      RuntimeDirectory = "ringil";
      WorkingDirectory = "/run/ringil";
      DynamicUser = true;
      NoNewPrivileges = true;
      ProtectSystem = "strict";
      ProtectHome = true;
      PrivateTmp = true;
      PrivateDevices = true;
      DevicePolicy = "closed";
      RestrictRealtime = true;
      CapabilityBoundingSet = "";
      IPAddressDeny = "any";
      IPAddressAllow = "localhost";
      MemoryMax = "256M";
      CPUQuota = "50%";
      TasksMax = 96;
    };
  };
}
