let
  monitor = import ../infrastructure/nix/modules/security/lockdown.nix {
    lib.mkIf = condition: value:
      if condition
      then value
      else {};
    config.ringil.env.mode = "prod";
    pkgs = {};
  };
in
  assert !(monitor.systemd.services ? emergency-lockdown);
  assert monitor.systemd.services.check-boot.unitConfig.OnFailure == "isolate-analytics.service";
  assert monitor.systemd.services.isolate-analytics.serviceConfig.ExecStart == "/run/current-system/sw/bin/systemctl stop ringil.service";
  assert monitor.systemd.timers.check-boot.timerConfig.OnUnitActiveSec == "30s"; true
