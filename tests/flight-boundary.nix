let
  interfaces = import ../infrastructure/nix/hardware/px4-interfaces.nix {
    pkgs = {};
    config = {};
    lib = {};
  };
  ros = import ../infrastructure/nix/modules/ringil/ros2.nix {
    pkgs = {
      rosPackages.lyrical = {
        ros-core = "ros";
        rmw-zenoh-cpp = "rmw";
        std-msgs = "std";
      };
      zenoh = "/zenoh";
      writeText = name: text: "/config/${name}";
    };
    lib = {};
    config = {};
  };
in
  assert !(interfaces ? systemd);
  assert !(ros.systemd.services ? ringil-ros2);
  assert ros.systemd.services.ringil-zenoh.serviceConfig.DynamicUser;
  assert ros.environment.variables.RMW_IMPLEMENTATION == "rmw_zenoh_cpp";
  assert ros.environment.variables.ZENOH_SESSION_CONFIG_URI != ""; true
