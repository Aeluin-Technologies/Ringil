{pkgs, ...}: let
  ros = pkgs.rosPackages.lyrical;
  endpoint = "tcp/127.0.0.1:7447";
  scouting = {
    multicast.enabled = false;
    gossip.enabled = false;
  };
  session = pkgs.writeText "ringil-session.json5" (builtins.toJSON {
    inherit scouting;
    mode = "client";
    connect.endpoints = [endpoint];
    listen.endpoints = [];
  });
  router = pkgs.writeText "ringil-router.json5" (builtins.toJSON {
    inherit scouting;
    mode = "router";
    listen.endpoints = [endpoint];
    connect.endpoints = [];
    plugins_loading.enabled = false;
  });
in {
  environment.variables = {
    ROS_DOMAIN_ID = "42";
    RMW_IMPLEMENTATION = "rmw_zenoh_cpp";
    ZENOH_SESSION_CONFIG_URI = "${session}";
  };

  environment.systemPackages = [ros.ros-core ros.rmw-zenoh-cpp ros.std-msgs];

  systemd.services.ringil-zenoh = {
    description = "Loopback ROS 2 telemetry router";
    serviceConfig = {
      ExecStart = "${pkgs.zenoh}/bin/zenohd --config ${router}";
      Restart = "on-failure";
      DynamicUser = true;
      NoNewPrivileges = true;
      PrivateDevices = true;
      ProtectSystem = "strict";
      ProtectHome = true;
      RestrictRealtime = true;
      IPAddressDeny = "any";
      IPAddressAllow = "localhost";
      MemoryMax = "128M";
    };
  };
}
