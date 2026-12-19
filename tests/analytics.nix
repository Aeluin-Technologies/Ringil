let
  service = import ../infrastructure/nix/modules/ringil/service.nix {
    pkgs = {
      callPackage = path: args: "/ringil";
      writeText = name: text: "/config/${name}";
      rosPackages.lyrical.std-msgs = "/std-msgs";
      writeScriptBin = name: text: "/legacy";
      stdenv.shell = "/bin/sh";
    };
    config = {};
    lib = {};
  };
  unit = service.systemd.services.ringil;
  execution = unit.serviceConfig;
in
  assert execution.DynamicUser;
  assert execution.NoNewPrivileges;
  assert execution.DevicePolicy == "closed";
  assert !(execution ? CPUSchedulingPriority);
  assert !(execution ? ExecStopPost);
  assert !(builtins.elem "ringil-ros2.service" (unit.requires or []));
  assert !(builtins.elem "wg-quick-wg-galadril.service" (unit.after or []));
  assert builtins.match ".*/bin/dora run .*" execution.ExecStart != null;
  assert unit.environment.ROS_DOMAIN_ID == "42"; true
