let
  serviceFor = mode:
    import ../infrastructure/nix/modules/ringil/service.nix {
      pkgs = {
        callPackage = path: args: "/ringil";
        writeText = name: text: "/config/${name}";
        rosPackages.lyrical.std-msgs = "/std-msgs";
      };
      config.ringil.env.mode = mode;
      lib.optionals = condition: list:
        if condition
        then list
        else [];
    };
  unit = (serviceFor "prod").systemd.services.ringil;
  execution = unit.serviceConfig;
in
  assert unit.wantedBy == [];
  assert (serviceFor "dev").systemd.services.ringil.wantedBy == ["multi-user.target"];
  assert execution.User == "ringil-analysis";
  assert execution.PrivateDevices;
  assert execution.RestrictRealtime;
  assert execution.IPAddressDeny == "any";
  assert execution.IPAddressAllow == "localhost";
  assert execution.CapabilityBoundingSet == "";
  assert execution.DynamicUser;
  assert execution.NoNewPrivileges;
  assert execution.DevicePolicy == "closed";
  assert !(execution ? CPUSchedulingPriority);
  assert !(execution ? ExecStopPost);
  assert !(builtins.elem "ringil-ros2.service" (unit.requires or []));
  assert unit.after == ["ringil-zenoh.service"];
  assert unit.wants == ["ringil-zenoh.service"];
  assert (unit.requires or []) == [];
  assert builtins.match ".*/bin/dora run .*" execution.ExecStart != null;
  assert unit.environment.DORA_ZENOH_MULTICAST == "off";
  assert builtins.elem "ZENOH_CONFIG" execution.UnsetEnvironment;
  assert builtins.match ".*dora-loopback.json" unit.environment.DORA_ZENOH_CONFIG_OVERLAY != null;
  assert builtins.elem "/config/ringil-dataflow.yml:/run/ringil/dataflow.yml" execution.BindReadOnlyPaths;
  assert builtins.match ".*/bin/dora run /run/ringil/dataflow.yml .*" execution.ExecStart != null;
  assert unit.environment.ROS_DOMAIN_ID == "42"; true
