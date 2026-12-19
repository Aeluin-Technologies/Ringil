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
      DORA_ZENOH_MULTICAST = "off";
      DORA_ZENOH_CONFIG_OVERLAY = "${./dora-loopback.json}";
      ROS_DOMAIN_ID = "42";
      AMENT_PREFIX_PATH = "${pkgs.rosPackages.lyrical.std-msgs}";
      ZENOH_SESSION_CONFIG_URI = config.environment.variables.ZENOH_SESSION_CONFIG_URI;
      HOME = "/run/ringil";
    };

    serviceConfig = {
      # Dora writes its runtime state beside the graph. Keep the graph immutable.
      BindReadOnlyPaths = ["${dataflow}:/run/ringil/dataflow.yml"];
      ExecStart = "${doraCli}/bin/dora run /run/ringil/dataflow.yml --log-format json";
      UnsetEnvironment = ["ZENOH_CONFIG" "DORA_ZENOH_LISTEN_EXTRA" "DORA_ZENOH_CONNECT" "DORA_ZENOH_LISTEN"];
      Restart = "on-failure";
      RestartSec = "3s";
      RuntimeDirectory = "ringil";
      WorkingDirectory = "/run/ringil";
      DynamicUser = true;
      # Existing hosts may still have the former hardware account named ringil.
      User = "ringil-analysis";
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
